use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::Path;

use windows::core::{Interface, GUID, PROPVARIANT, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_DeviceInterface_FriendlyName, PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName,
};
use windows::Win32::Foundation::{CloseHandle, MAX_PATH};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, AudioSessionStateActive, AudioSessionStateExpired,
    IAudioSessionControl2, IAudioSessionEnumerator, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};

use super::{
    AppAudioSession, AudioInputDevice, AudioOutputDevice, BtConnectionState, DeviceKind,
    SystemAudioSnapshot,
};

/// Helper for background worker threads to initialize COM MTA safely and create `IMMDeviceEnumerator`.
pub fn create_enumerator_for_worker() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
}

/// Safely converts a COM-allocated `PWSTR` to a Rust `String` and frees the underlying `CoTaskMem` buffer.
pub unsafe fn take_pwstr(ptr: PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.0.add(len) != 0 {
        len += 1;
    }
    let slice = std::slice::from_raw_parts(ptr.0, len);
    let s = String::from_utf16_lossy(slice);
    CoTaskMemFree(Some(ptr.0 as *const c_void));
    s
}

/// Reads a string `PROPERTYKEY` (including `VT_LPWSTR` and `VT_CLSID`) from an `IPropertyStore`.
pub fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let prop: PROPVARIANT = store.GetValue(key).ok()?;
        let s = prop.to_string().trim().to_string();
        if !s.is_empty() {
            Some(s)
        } else {
            None
        }
    }
}

/// Reads an integer `u8` (`VT_UI1` / `VT_UI2` / `VT_UI4`) from an `IPropertyStore`.
pub fn read_prop_u8(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u8> {
    unsafe {
        let prop: PROPVARIANT = store.GetValue(key).ok()?;
        let val = u32::try_from(&prop).ok()?;
        u8::try_from(val).ok()
    }
}

/// Splits `"Speakers (Realtek(R) Audio)"` into `("Speakers", "Realtek(R) Audio")` or clean display components.
pub fn parse_endpoint_names(store: &IPropertyStore) -> (String, String) {
    let full = read_prop_string(store, &PKEY_Device_FriendlyName).unwrap_or_default();
    let desc = read_prop_string(store, &PKEY_Device_DeviceDesc).unwrap_or_default();
    let iface = read_prop_string(store, &PKEY_DeviceInterface_FriendlyName).unwrap_or_default();

    if !desc.is_empty() && !iface.is_empty() {
        return (desc, iface);
    }
    if let (Some(open), Some(close)) = (full.find('('), full.rfind(')')) {
        if open > 0 && close > open {
            let left = full[..open].trim().to_string();
            let right = full[open + 1..close].trim().to_string();
            return (left, right);
        }
    }
    if !full.is_empty() {
        (full, iface)
    } else {
        (String::from("Audio Device"), String::new())
    }
}

/// `PKEY_AudioEndpoint_FormFactor` `{1da5d803-d492-4edd-8c23-e0c0ffee7f0e}, 0`
/// Accurately distinguishes Built-in Speakers (`1`), Wired 3.5mm/USB Headphones (`3`/`5`), HDMI/DP (`10`), etc.
const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};

pub fn classify_device_kind(name: &str, adapter: &str, is_bt: bool, form_factor: Option<u8>) -> DeviceKind {
    if is_bt {
        return DeviceKind::Bluetooth;
    }
    let combined = format!("{} {}", name, adapter).to_ascii_lowercase();
    if combined.contains("bluetooth")
        || combined.contains("airpods")
        || combined.contains("buds")
        || combined.contains("hands-free")
        || combined.contains("wh-1000")
        || combined.contains("wf-1000")
    {
        return DeviceKind::Bluetooth;
    }
    match form_factor {
        Some(3) | Some(5) => return DeviceKind::Headphones,
        Some(9) | Some(10) => return DeviceKind::DisplayAudio,
        _ => {}
    }
    if combined.contains("headphone")
        || combined.contains("headset")
        || combined.contains("earphone")
        || combined.contains("usb audio")
    {
        DeviceKind::Headphones
    } else if combined.contains("hdmi")
        || combined.contains("displayport")
        || combined.contains("nvidia")
        || combined.contains("amd high definition")
        || combined.contains("monitor")
        || combined.contains("digital output")
    {
        DeviceKind::DisplayAudio
    } else {
        DeviceKind::Speakers
    }
}

/// Queries master output & microphone volume/mute/peaks, active outputs & inputs, per-app sessions, and Bluetooth state.
pub struct AudioController {
    pid_cache: HashMap<u32, (String, String)>,
}

impl AudioController {
    pub fn new() -> Self {
        Self {
            pid_cache: HashMap::with_capacity(64),
        }
    }

    pub fn create_enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
    }

    /// Ultra-lightweight (<0.1ms) collapsed-mode query: reads ONLY the active default audio output endpoint kind & mute state.
    /// Does NOT enumerate app sessions, Bluetooth containers, or USB devices.
    pub fn query_active_output_kind_only() -> Option<(DeviceKind, String, bool)> {
        let enumerator = Self::create_enumerator().ok()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let store = dev.OpenPropertyStore(STGM_READ).ok()?;
            let (name, adapter) = parse_endpoint_names(&store);
            let ff = read_prop_u8(&store, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR);
            let is_bt = super::bluetooth::is_bluetooth_endpoint(&dev, &enumerator);
            let kind = classify_device_kind(&name, &adapter, is_bt, ff);
            let (_, muted, _) = Self::query_endpoint_level(&dev);
            Some((kind, name, muted))
        }
    }

    /// Captures a complete snapshot of Master Output, Master Mic, Per-App mixer, Outputs, Inputs, and Bluetooth.
    pub fn capture_snapshot(
        &mut self,
        include_devices_and_bt: bool,
        prev: Option<&SystemAudioSnapshot>,
        pending_bt: &HashMap<String, BtConnectionState>,
        bt_radio_busy: bool,
        eq_user_volumes: &HashMap<u32, f32>,
    ) -> SystemAudioSnapshot {
        let Ok(enumerator) = Self::create_enumerator() else {
            return prev.cloned().unwrap_or_default();
        };

        let mut snap = SystemAudioSnapshot {
            bt_radio_busy,
            ..Default::default()
        };
        let mut default_output_id = String::new();
        let mut default_input_id = String::new();

        unsafe {
            if let Ok(default_dev) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) {
                if let Ok(raw_id) = default_dev.GetId() {
                    default_output_id = take_pwstr(raw_id);
                }
                let (vol, muted, peak) = Self::query_endpoint_level(&default_dev);
                snap.master_volume = vol;
                snap.master_muted = muted;
                snap.master_peak = peak;
                snap.apps = self.query_app_sessions(&default_dev, eq_user_volumes);
            }

            if let Ok(default_mic) = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole) {
                if let Ok(raw_id) = default_mic.GetId() {
                    default_input_id = take_pwstr(raw_id);
                }
                let (vol, muted, peak) = Self::query_endpoint_level(&default_mic);
                snap.mic_present = true;
                snap.mic_volume = vol;
                snap.mic_muted = muted;
                snap.mic_peak = peak;
            }
        }

        if include_devices_and_bt || prev.is_none() {
            snap.outputs = Self::query_outputs(&enumerator, &default_output_id);
            snap.inputs = Self::query_inputs(&enumerator, &default_input_id);

            let (radio_present, radio_on) = super::bluetooth::query_bt_radio_state();
            snap.bt_radio_present = radio_present;
            snap.bt_radio_on = radio_on;

            snap.bluetooth_devices =
                super::bluetooth::query_bluetooth_audio_devices(&enumerator, pending_bt);

            let audio_cids: HashSet<String> = snap
                .bluetooth_devices
                .iter()
                .map(|b| b.container_id.to_ascii_lowercase())
                .collect();
            let audio_names: HashSet<String> = snap
                .bluetooth_devices
                .iter()
                .map(|b| b.name.to_ascii_lowercase())
                .collect();

            snap.bluetooth_peripherals =
                super::bluetooth::query_bluetooth_peripherals(&audio_cids, &audio_names);
            snap.wired_peripherals = super::bluetooth::query_wired_usb_peripherals();
        } else if let Some(p) = prev {
            snap.outputs = p.outputs.clone();
            snap.inputs = p.inputs.clone();
            snap.bt_radio_present = p.bt_radio_present;
            snap.bt_radio_on = p.bt_radio_on;
            snap.bluetooth_devices = p.bluetooth_devices.clone();
            snap.bluetooth_peripherals = p.bluetooth_peripherals.clone();
            snap.wired_peripherals = p.wired_peripherals.clone();
        }

        if let Some(def) = snap.outputs.iter().find(|o| o.is_default) {
            snap.active_output_name = def.name.clone();
            snap.active_output_kind = def.kind;
        } else if let Some(first) = snap.outputs.first() {
            snap.active_output_name = first.name.clone();
            snap.active_output_kind = first.kind;
        }

        if let Some(def_in) = snap.inputs.iter().find(|i| i.is_default) {
            snap.active_input_name = def_in.name.clone();
        } else if let Some(first_in) = snap.inputs.first() {
            snap.active_input_name = first_in.name.clone();
        }

        snap
    }

    /// Reads volume (`0.0..=1.0`), mute state, and instantaneous peak meter (`0.0..=1.0`) for any render/capture endpoint.
    pub fn query_endpoint_level(dev: &IMMDevice) -> (f32, bool, f32) {
        unsafe {
            let mut vol = 0.5f32;
            let mut muted = false;
            let mut peak = 0.0f32;

            if let Ok(ep_vol) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                if let Ok(v) = ep_vol.GetMasterVolumeLevelScalar() {
                    vol = v.clamp(0.0, 1.0);
                }
                if let Ok(m) = ep_vol.GetMute() {
                    muted = m.as_bool();
                }
            }
            if let Ok(meter) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                if let Ok(p) = meter.GetPeakValue() {
                    peak = p.clamp(0.0, 1.0);
                }
            }
            (vol, muted, peak)
        }
    }

    pub fn set_master_volume(volume: f32) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let ep_vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            ep_vol.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null())?;
        }
        Ok(())
    }

    pub fn set_master_mute(muted: bool) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let ep_vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            ep_vol.SetMute(muted, std::ptr::null())?;
        }
        Ok(())
    }

    pub fn set_mic_volume(volume: f32) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            let ep_vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            ep_vol.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), std::ptr::null())?;
        }
        Ok(())
    }

    pub fn set_mic_mute(muted: bool) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            let ep_vol: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None)?;
            ep_vol.SetMute(muted, std::ptr::null())?;
        }
        Ok(())
    }

    /// Lists all active playback endpoints (`eRender`, `DEVICE_STATE_ACTIVE`).
    pub fn query_outputs(
        enumerator: &IMMDeviceEnumerator,
        default_id: &str,
    ) -> Vec<AudioOutputDevice> {
        let mut list = Vec::new();
        unsafe {
            let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return list;
            };
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                let Ok(raw_id) = dev.GetId() else {
                    continue;
                };
                let id = take_pwstr(raw_id);
                let (title, adapter, form_factor) = if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
                    let (t, a) = parse_endpoint_names(&store);
                    let ff = read_prop_u8(&store, &PKEY_AUDIO_ENDPOINT_FORM_FACTOR);
                    (t, a, ff)
                } else {
                    (String::from("Audio Output"), String::new(), None)
                };

                let is_bt = super::bluetooth::is_bluetooth_endpoint(&dev, enumerator);
                let kind = classify_device_kind(&title, &adapter, is_bt, form_factor);

                list.push(AudioOutputDevice {
                    is_default: id == default_id,
                    id,
                    name: title,
                    adapter,
                    kind,
                });
            }
        }
        list.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
        list
    }

    /// Lists all active recording / microphone endpoints (`eCapture`, `DEVICE_STATE_ACTIVE`).
    pub fn query_inputs(
        enumerator: &IMMDeviceEnumerator,
        default_id: &str,
    ) -> Vec<AudioInputDevice> {
        let mut list = Vec::new();
        unsafe {
            let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)
            else {
                return list;
            };
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(dev) = collection.Item(i) else {
                    continue;
                };
                let Ok(raw_id) = dev.GetId() else {
                    continue;
                };
                let id = take_pwstr(raw_id);
                let (title, adapter) = if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
                    parse_endpoint_names(&store)
                } else {
                    (String::from("Microphone"), String::new())
                };

                list.push(AudioInputDevice {
                    is_default: id == default_id,
                    id,
                    name: title,
                    adapter,
                });
            }
        }
        list.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
        list
    }

    fn resolve_process_identity(&mut self, pid: u32) -> Option<(String, String)> {
        if pid == 0 {
            return Some((String::from("system"), String::from("System Sounds")));
        }
        if let Some(cached) = self.pid_cache.get(&pid) {
            return Some(cached.clone());
        }
        if self.pid_cache.len() > 256 {
            self.pid_cache.clear();
        }

        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; MAX_PATH as usize * 2];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut size,
            );
            let _ = CloseHandle(handle);
            ok.ok()?;

            let path_str = String::from_utf16_lossy(&buf[..size as usize]);
            let stem = Path::new(&path_str)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("App")
                .trim();

            let key = stem.to_ascii_lowercase();
            let friendly = prettify_app_name(stem);
            let pair = (key, friendly);
            self.pid_cache.insert(pid, pair.clone());
            Some(pair)
        }
    }

    /// Queries per-app audio sessions on the default playback device, grouping duplicate streams per app.
    pub fn query_app_sessions(
        &mut self,
        default_dev: &IMMDevice,
        eq_user_volumes: &HashMap<u32, f32>,
    ) -> Vec<AppAudioSession> {
        let mut grouped: HashMap<String, AppAudioSession> = HashMap::new();

        unsafe {
            let Ok(mgr): windows::core::Result<IAudioSessionManager2> =
                default_dev.Activate(CLSCTX_ALL, None)
            else {
                return Vec::new();
            };
            let Ok(session_enum): windows::core::Result<IAudioSessionEnumerator> =
                mgr.GetSessionEnumerator()
            else {
                return Vec::new();
            };
            let count = session_enum.GetCount().unwrap_or(0);

            for i in 0..count {
                let Ok(ctrl) = session_enum.GetSession(i) else {
                    continue;
                };
                let Ok(state) = ctrl.GetState() else {
                    continue;
                };
                if state == AudioSessionStateExpired {
                    continue;
                }

                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let is_system = ctrl2.IsSystemSoundsSession().0 == 0;
                let pid = ctrl2.GetProcessId().unwrap_or(0);

                let (key, mut display_name) = if is_system || pid == 0 {
                    (String::from("system"), String::from("System Sounds"))
                } else if let Some(pair) = self.resolve_process_identity(pid) {
                    pair
                } else {
                    continue;
                };

                if pid == std::process::id() {
                    continue;
                }

                if let Ok(raw_disp) = ctrl.GetDisplayName() {
                    let custom = take_pwstr(raw_disp);
                    let trimmed = custom.trim();
                    if !trimmed.is_empty() && !trimmed.starts_with('@') {
                        display_name = trimmed.to_string();
                    }
                }

                let mut vol = 1.0f32;
                let mut muted = false;
                if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                    if let Ok(v) = simple.GetMasterVolume() {
                        vol = v.clamp(0.0, 1.0);
                    }
                    if let Ok(m) = simple.GetMute() {
                        muted = m.as_bool();
                    }
                }
                // If session dry volume is attenuated by our Equalizer DSP, show the user's true logical volume
                if let Some(&saved_vol) = eq_user_volumes.get(&pid) {
                    vol = saved_vol;
                }

                let mut peak = 0.0f32;
                if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                    if let Ok(p) = meter.GetPeakValue() {
                        peak = p.clamp(0.0, 1.0);
                    }
                }

                let is_active = state == AudioSessionStateActive;

                grouped
                    .entry(key.clone())
                    .and_modify(|existing| {
                        existing.peak = existing.peak.max(peak);
                        existing.is_active |= is_active;
                        if is_active {
                            existing.volume = vol;
                            existing.muted = muted;
                        }
                    })
                    .or_insert(AppAudioSession {
                        key,
                        display_name,
                        volume: vol,
                        muted,
                        peak,
                        is_active,
                        pid,
                    });
            }
        }

        let mut sessions: Vec<AppAudioSession> = grouped.into_values().collect();
        sessions.sort_by(|a, b| {
            let a_sys = a.key == "system";
            let b_sys = b.key == "system";
            a_sys
                .cmp(&b_sys)
                .then_with(|| b.is_active.cmp(&a.is_active))
                .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
        });
        sessions
    }

    pub fn set_app_volume(&mut self, target_key: &str, volume: f32) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        let clamped = volume.clamp(0.0, 1.0);
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
            let session_enum = mgr.GetSessionEnumerator()?;
            let count = session_enum.GetCount().unwrap_or(0);

            for i in 0..count {
                let Ok(ctrl) = session_enum.GetSession(i) else { continue };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let is_system = ctrl2.IsSystemSoundsSession().0 == 0;
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                let key = if is_system || pid == 0 {
                    String::from("system")
                } else if let Some((k, _)) = self.resolve_process_identity(pid) {
                    k
                } else {
                    continue;
                };

                if key == target_key {
                    if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                        let _ = simple.SetMasterVolume(clamped, std::ptr::null());
                    }
                }
            }
        }
        Ok(())
    }

    pub fn set_app_mute(&mut self, target_key: &str, muted: bool) -> windows::core::Result<()> {
        let enumerator = Self::create_enumerator()?;
        unsafe {
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
            let session_enum = mgr.GetSessionEnumerator()?;
            let count = session_enum.GetCount().unwrap_or(0);

            for i in 0..count {
                let Ok(ctrl) = session_enum.GetSession(i) else { continue };
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let is_system = ctrl2.IsSystemSoundsSession().0 == 0;
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                let key = if is_system || pid == 0 {
                    String::from("system")
                } else if let Some((k, _)) = self.resolve_process_identity(pid) {
                    k
                } else {
                    continue;
                };

                if key == target_key {
                    if let Ok(simple) = ctrl.cast::<ISimpleAudioVolume>() {
                        let _ = simple.SetMute(muted, std::ptr::null());
                    }
                }
            }
        }
        Ok(())
    }
}

fn prettify_app_name(stem: &str) -> String {
    match stem.to_ascii_lowercase().as_str() {
        "chrome" => String::from("Chrome"),
        "msedge" | "msedgewebview2" => String::from("Microsoft Edge"),
        "firefox" => String::from("Firefox"),
        "brave" => String::from("Brave"),
        "spotify" => String::from("Spotify"),
        "discord" => String::from("Discord"),
        "code" => String::from("VS Code"),
        "vlc" => String::from("VLC Media Player"),
        "mpv" => String::from("mpv"),
        "wmplayer" => String::from("Media Player"),
        "music.ui" => String::from("Media Player"),
        "teams" | "ms-teams" => String::from("Teams"),
        "slack" => String::from("Slack"),
        "telegram" => String::from("Telegram"),
        "whatsapp" => String::from("WhatsApp"),
        "steam" | "steamwebhelper" => String::from("Steam"),
        "obs64" | "obs32" => String::from("OBS Studio"),
        "explorer" => String::from("Windows Explorer"),
        _ => {
            let mut chars = stem.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::from("Application"),
            }
        }
    }
}
