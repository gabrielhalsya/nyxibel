use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT, HSTRING, PCWSTR};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationCustomPairing, DeviceInformationKind,
    DeviceInformationUpdate, DevicePairingKinds, DevicePairingRequestedEventArgs,
    DevicePairingResultStatus, DeviceWatcher,
};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindFirstRadio,
    BluetoothFindNextDevice, BluetoothFindRadioClose, BLUETOOTH_DEVICE_INFO,
    BLUETOOTH_DEVICE_SEARCH_PARAMS, BLUETOOTH_FIND_RADIO_PARAMS,
};
use windows::Win32::Devices::FunctionDiscovery::PKEY_DeviceInterface_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    eAll, eRender, IConnector, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart,
    DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATE_NOTPRESENT, DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONQUESTION, MB_YESNO};

use super::audio::{
    create_enumerator_for_worker, parse_endpoint_names, read_prop_string, read_prop_u8, take_pwstr,
};
use super::policy_config::set_default_output_device;
use super::{
    BluetoothAudioDevice, BluetoothPeripheral, BtConnectionState, BtPeripheralKind,
    DiscoveredBtDevice, WiredPeripheral, WiredPeripheralKind,
};

/// `KSPROPSETID_BtAudio` from Windows SDK `ksmedia.h`
const KSPROPSETID_BTAUDIO: GUID = GUID::from_u128(0x7FA06C40_B8F6_4C7E_8556_E8C33A12E54D);
const KSPROPERTY_ONESHOT_RECONNECT: u32 = 0;
const KSPROPERTY_ONESHOT_DISCONNECT: u32 = 1;
const KSPROPERTY_TYPE_GET: u32 = 0x0000_0001;

/// `PKEY_Device_ContainerId` `{8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C}, 2`
const PKEY_DEVICE_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAEFC6C),
    pid: 2,
};

/// `DEVPKEY_Bluetooth_Battery` `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2`
const PKEY_BLUETOOTH_BATTERY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x104EA319_6EE2_4701_BD47_8DDBF425BBE5),
    pid: 2,
};

/// `DEVPKEY_NAME` `{B725F130-47EF-101A-A5F1-02608C9EEBAC}, 10`
const PKEY_DEVPKEY_NAME: DevPropKey = DevPropKey {
    fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
    pid: 10,
};

/// `DEVPKEY_Device_FriendlyName` `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 14`
const PKEY_DEVPKEY_FRIENDLY_NAME: DevPropKey = DevPropKey {
    fmtid: GUID::from_u128(0xA45C254E_DF1C_4EFD_8020_67D146A850E0),
    pid: 14,
};

// CfgMgr32 PnP constants
const CR_SUCCESS: u32 = 0;
const CM_GETIDLIST_FILTER_ENUMERATOR: u32 = 0x0000_0001;
const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
const CM_LOCATE_DEVNODE_NORMAL: u32 = 0x0000_0000;
const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
const DEVPROP_TYPE_GUID: u32 = 0x0000_000D;
const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: GUID,
    pid: u32,
}

#[link(name = "CfgMgr32")]
extern "system" {
    fn CM_Get_Device_ID_List_SizeW(pul_len: *mut u32, psz_filter: PCWSTR, ul_flags: u32) -> u32;
    fn CM_Get_Device_ID_ListW(
        psz_filter: PCWSTR,
        buffer: *mut u16,
        buffer_len: u32,
        ul_flags: u32,
    ) -> u32;
    fn CM_Locate_DevNodeW(pdn_dev_inst: *mut u32, p_device_id: PCWSTR, ul_flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(
        dn_dev_inst: u32,
        property_key: *const DevPropKey,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: *mut u32,
        ul_flags: u32,
    ) -> u32;
}

#[derive(Default, Clone, Debug)]
struct PairedBtContainerInfo {
    name: Option<String>,
    battery: Option<u8>,
    is_ble: bool,
    has_active_hid: bool,
}

fn format_guid_braced(g: &GUID) -> String {
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7]
    )
}

unsafe fn read_devnode_string(devinst: u32, key: &DevPropKey) -> Option<String> {
    let mut prop_type = 0u32;
    let mut size = 0u32;
    let _ = CM_Get_DevNode_PropertyW(devinst, key, &mut prop_type, std::ptr::null_mut(), &mut size, 0);
    if size < 4 || prop_type != DEVPROP_TYPE_STRING {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    if CM_Get_DevNode_PropertyW(devinst, key, &mut prop_type, buf.as_mut_ptr(), &mut size, 0)
        != CR_SUCCESS
    {
        return None;
    }
    let u16s = std::slice::from_raw_parts(buf.as_ptr() as *const u16, (size as usize) / 2);
    let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
    let s = String::from_utf16_lossy(&u16s[..end]).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Fast synchronous check (<0.05ms) of whether the PC's Bluetooth Radio is present and currently ON.
pub fn query_bt_radio_state() -> (bool, bool) {
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS {
            dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
        };
        let mut hradio = HANDLE::default();
        if let Ok(hfind) = BluetoothFindFirstRadio(&params, &mut hradio) {
            if !hradio.is_invalid() {
                let _ = CloseHandle(hradio);
            }
            let _ = BluetoothFindRadioClose(hfind);
            return (true, true);
        }

        // Radio is OFF (or absent): check if any Bluetooth enumerator/adapter exists in PnP
        let mut buf_len = 0u32;
        let flags = CM_GETIDLIST_FILTER_ENUMERATOR;
        if CM_Get_Device_ID_List_SizeW(&mut buf_len, w!("BTH"), flags) == CR_SUCCESS && buf_len > 2 {
            return (true, false);
        }
        (false, false)
    }
}

/// Toggles the PC's Master Bluetooth Radio ON or OFF via native WinRT `Windows::Devices::Radios::Radio`.
/// Must be invoked from a background worker thread (initializes MTA so `.get()` never blocks STA UI).
pub fn set_bt_radio_enabled_worker(enable: bool) -> Result<bool, RadioAccessStatus> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    if let Ok(access_op) = Radio::RequestAccessAsync() {
        if let Ok(status) = access_op.get() {
            if status != RadioAccessStatus::Allowed {
                return Err(status);
            }
        }
    }

    let Ok(radios_op) = Radio::GetRadiosAsync() else {
        return Ok(false);
    };
    let Ok(radios) = radios_op.get() else {
        return Ok(false);
    };

    let target_state = if enable {
        RadioState::On
    } else {
        RadioState::Off
    };

    let mut changed = false;
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        if let Ok(radio) = radios.GetAt(i) {
            if radio.Kind().ok() == Some(RadioKind::Bluetooth) {
                if let Ok(op) = radio.SetStateAsync(target_state) {
                    match op.get() {
                        Ok(RadioAccessStatus::Allowed) => changed = true,
                        Ok(denied) => return Err(denied),
                        Err(_) => {}
                    }
                }
            }
        }
    }
    Ok(changed)
}

/// Scans currently paired Bluetooth (`BTHENUM`, `BTHLE`, `BTHLEDevice`) and active `HID` PnP DevNodes via `CfgMgr32.dll`.
fn query_paired_bt_containers() -> HashMap<String, PairedBtContainerInfo> {
    let mut map: HashMap<String, PairedBtContainerInfo> = HashMap::new();
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;

    let cid_key = DevPropKey {
        fmtid: PKEY_DEVICE_CONTAINER_ID.fmtid,
        pid: PKEY_DEVICE_CONTAINER_ID.pid,
    };
    let bat_key = DevPropKey {
        fmtid: PKEY_BLUETOOTH_BATTERY.fmtid,
        pid: PKEY_BLUETOOTH_BATTERY.pid,
    };

    for (enumerator_filter, is_ble) in [
        (w!("BTHENUM"), false),
        (w!("BTHLE"), true),
        (w!("BTHLEDevice"), true),
    ] {
        unsafe {
            let mut buf_len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut buf_len, enumerator_filter, flags) != CR_SUCCESS
                || buf_len <= 1
            {
                continue;
            }
            let mut buf = vec![0u16; buf_len as usize];
            if CM_Get_Device_ID_ListW(enumerator_filter, buf.as_mut_ptr(), buf_len, flags)
                != CR_SUCCESS
            {
                continue;
            }

            let mut start = 0usize;
            while start < buf.len() && buf[start] != 0 {
                let mut end = start;
                while end < buf.len() && buf[end] != 0 {
                    end += 1;
                }
                let dev_id_ptr = PCWSTR(buf.as_ptr().add(start));
                let dev_id_str = String::from_utf16_lossy(&buf[start..end]);
                let mut devinst = 0u32;
                if CM_Locate_DevNodeW(&mut devinst, dev_id_ptr, CM_LOCATE_DEVNODE_NORMAL)
                    == CR_SUCCESS
                {
                    let mut prop_type = 0u32;
                    let mut guid_val = GUID::zeroed();
                    let mut guid_size = size_of::<GUID>() as u32;
                    if CM_Get_DevNode_PropertyW(
                        devinst,
                        &cid_key,
                        &mut prop_type,
                        &mut guid_val as *mut GUID as *mut u8,
                        &mut guid_size,
                        0,
                    ) == CR_SUCCESS
                        && prop_type == DEVPROP_TYPE_GUID
                    {
                        let cid_str = format_guid_braced(&guid_val);
                        if cid_str == "{00000000-0000-0000-ffff-ffffffffffff}"
                            || cid_str == "{00000000-0000-0000-0000-000000000000}"
                        {
                            start = end + 1;
                            continue;
                        }
                        let entry = map.entry(cid_str).or_default();
                        entry.is_ble |= is_ble;

                        // Prefer main BTHENUM\DEV_ or BTHLE\Dev_ friendly name
                        let upper_id = dev_id_str.to_ascii_uppercase();
                        if entry.name.is_none() || upper_id.contains("\\DEV_") {
                            if let Some(n) = read_devnode_string(devinst, &PKEY_DEVPKEY_FRIENDLY_NAME)
                                .or_else(|| read_devnode_string(devinst, &PKEY_DEVPKEY_NAME))
                            {
                                if !n.to_ascii_lowercase().contains("service")
                                    && !n.to_ascii_lowercase().contains("avrcp")
                                    && !n.to_ascii_lowercase().contains("rfcomm")
                                {
                                    entry.name = Some(n);
                                }
                            }
                        }

                        // Read battery percentage if reported by HFP/GATT profile
                        let mut bat_type = 0u32;
                        let mut bat_val = 0u8;
                        let mut bat_size = 1u32;
                        if CM_Get_DevNode_PropertyW(
                            devinst,
                            &bat_key,
                            &mut bat_type,
                            &mut bat_val,
                            &mut bat_size,
                            0,
                        ) == CR_SUCCESS
                            && bat_type == DEVPROP_TYPE_BYTE
                            && bat_val > 0
                            && bat_val <= 100
                        {
                            entry.battery = Some(bat_val);
                        }
                    }
                }
                start = end + 1;
            }
        }
    }

    // Cross-check active present HID DevNodes to detect actively connected BLE Mice / Keyboards / Gamepads
    unsafe {
        let mut buf_len = 0u32;
        if CM_Get_Device_ID_List_SizeW(&mut buf_len, w!("HID"), flags) == CR_SUCCESS && buf_len > 1
        {
            let mut buf = vec![0u16; buf_len as usize];
            if CM_Get_Device_ID_ListW(w!("HID"), buf.as_mut_ptr(), buf_len, flags) == CR_SUCCESS {
                let mut start = 0usize;
                while start < buf.len() && buf[start] != 0 {
                    let mut end = start;
                    while end < buf.len() && buf[end] != 0 {
                        end += 1;
                    }
                    let dev_id_ptr = PCWSTR(buf.as_ptr().add(start));
                    let mut devinst = 0u32;
                    if CM_Locate_DevNodeW(&mut devinst, dev_id_ptr, CM_LOCATE_DEVNODE_NORMAL)
                        == CR_SUCCESS
                    {
                        let mut prop_type = 0u32;
                        let mut guid_val = GUID::zeroed();
                        let mut guid_size = size_of::<GUID>() as u32;
                        if CM_Get_DevNode_PropertyW(
                            devinst,
                            &cid_key,
                            &mut prop_type,
                            &mut guid_val as *mut GUID as *mut u8,
                            &mut guid_size,
                            0,
                        ) == CR_SUCCESS
                            && prop_type == DEVPROP_TYPE_GUID
                        {
                            let cid_str = format_guid_braced(&guid_val);
                            if let Some(entry) = map.get_mut(&cid_str) {
                                entry.has_active_hid = true;
                            }
                        }
                    }
                    start = end + 1;
                }
            }
        }
    }

    map
}

fn classify_bt_peripheral(cod: u32, name: &str) -> BtPeripheralKind {
    let major = (cod >> 8) & 0x1F;
    let minor = (cod >> 2) & 0x3F;
    if major == 0x05 {
        // Bluetooth Peripheral major class
        if (minor & 0x20) != 0 {
            return BtPeripheralKind::Mouse;
        }
        if (minor & 0x10) != 0 {
            return BtPeripheralKind::Keyboard;
        }
        if (minor & 0x0F) == 1 || (minor & 0x0F) == 2 {
            return BtPeripheralKind::Gamepad;
        }
    } else if major == 0x07 {
        return BtPeripheralKind::Wearable;
    }

    let lower = name.to_ascii_lowercase();
    if lower.contains("mouse") || lower.contains("mx master") || lower.contains("mx anywhere") || lower.contains("trackpad") {
        BtPeripheralKind::Mouse
    } else if lower.contains("keyboard") || lower.contains("keychron") || lower.contains("kbd") {
        BtPeripheralKind::Keyboard
    } else if lower.contains("controller") || lower.contains("gamepad") || lower.contains("xbox") || lower.contains("dualsense") {
        BtPeripheralKind::Gamepad
    } else if lower.contains("watch") || lower.contains("band") || lower.contains("ring") {
        BtPeripheralKind::Wearable
    } else {
        BtPeripheralKind::Other
    }
}

/// Queries paired non-audio Bluetooth peripherals (Bluetooth Mouse, Keyboard, Gamepad, Watch, BLE HID)
/// at standard user level (non-admin) via Win32 `BluetoothFindFirstDevice` + `CfgMgr32`.
pub fn query_bluetooth_peripherals(
    audio_container_ids: &HashSet<String>,
    audio_names: &HashSet<String>,
) -> Vec<BluetoothPeripheral> {
    let paired_containers = query_paired_bt_containers();
    let mut by_name: HashMap<String, BluetoothPeripheral> = HashMap::new();

    // 1. Classic Bluetooth paired devices via Win32 BluetoothAPIs.dll
    unsafe {
        let search = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: true.into(),
            fReturnRemembered: true.into(),
            fReturnUnknown: false.into(),
            fReturnConnected: true.into(),
            fIssueInquiry: false.into(),
            cTimeoutMultiplier: 0,
            hRadio: HANDLE::default(),
        };
        let mut info: BLUETOOTH_DEVICE_INFO = zeroed();
        info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;

        if let Ok(hfind) = BluetoothFindFirstDevice(&search, &mut info) {
            loop {
                let end = info
                    .szName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szName.len());
                let name = String::from_utf16_lossy(&info.szName[..end])
                    .trim()
                    .to_string();
                let lower = name.to_ascii_lowercase();
                let major = (info.ulClassofDevice >> 8) & 0x1F;

                // Skip devices already shown as Paired Audio Devices (major 0x04 = Audio/Video or matching name)
                if !name.is_empty() && !audio_names.contains(&lower) && major != 0x04 {
                    let kind = classify_bt_peripheral(info.ulClassofDevice, &name);
                    let connected = info.fConnected.as_bool();
                    let addr_id = format!("bt-{:012x}", info.Address.Anonymous.ullLong);

                    // Match battery from paired_containers by friendly name if available
                    let battery = paired_containers
                        .values()
                        .find(|c| {
                            c.name
                                .as_ref()
                                .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                        })
                        .and_then(|c| c.battery);

                    by_name.insert(
                        lower,
                        BluetoothPeripheral {
                            id: addr_id,
                            name,
                            kind,
                            connected,
                            battery: if connected { battery } else { None },
                        },
                    );
                }

                info.dwSize = size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                if BluetoothFindNextDevice(hfind, &mut info).is_err() {
                    break;
                }
            }
            let _ = BluetoothFindDeviceClose(hfind);
        }
    }

    // 2. BLE / HID paired peripherals (such as BLE Mice / Keyboards / Watches) via CfgMgr32
    for (cid, info) in &paired_containers {
        if audio_container_ids.contains(cid) {
            continue;
        }
        let Some(name) = info.name.as_ref() else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if audio_names.contains(&lower) || lower.contains("bluetooth peripheral device") {
            continue;
        }
        let kind = classify_bt_peripheral(0, name);
        by_name
            .entry(lower)
            .and_modify(|existing| {
                existing.connected |= info.has_active_hid;
                if existing.battery.is_none() && existing.connected {
                    existing.battery = info.battery;
                }
            })
            .or_insert_with(|| BluetoothPeripheral {
                id: cid.clone(),
                name: name.clone(),
                kind,
                connected: info.has_active_hid,
                battery: if info.has_active_hid {
                    info.battery
                } else {
                    None
                },
            });
    }

    let mut list: Vec<BluetoothPeripheral> = by_name.into_values().collect();
    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

#[repr(C)]
struct KsProperty {
    set: GUID,
    id: u32,
    flags: u32,
}

#[repr(transparent)]
#[derive(Clone, PartialEq, Eq, Debug)]
struct IKsControl(IUnknown);

#[repr(C)]
#[allow(non_snake_case)]
struct IKsControl_Vtbl {
    base__: IUnknown_Vtbl,
    KsProperty: unsafe extern "system" fn(
        *mut c_void,
        *const KsProperty,
        u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> HRESULT,
    KsMethod: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> HRESULT,
    KsEvent: unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        u32,
        *mut c_void,
        u32,
        *mut u32,
    ) -> HRESULT,
}

unsafe impl Interface for IKsControl {
    type Vtable = IKsControl_Vtbl;
    const IID: GUID = GUID::from_u128(0x28F54685_06FD_11D2_B27A_00A0C9223196);
}

impl IKsControl {
    unsafe fn send_bt_command(&self, command_id: u32) -> windows::core::Result<()> {
        let prop = KsProperty {
            set: KSPROPSETID_BTAUDIO,
            id: command_id,
            flags: KSPROPERTY_TYPE_GET,
        };
        let mut bytes_returned = 0u32;
        ((*self.vtable()).KsProperty)(
            self.as_raw(),
            &prop,
            size_of::<KsProperty>() as u32,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
        )
        .ok()
    }
}

/// Resolves the underlying Kernel Streaming filter `IMMDevice` and hardware ID string connected to an audio endpoint.
pub unsafe fn resolve_ks_filter_device(
    endpoint: &IMMDevice,
    enumerator: &IMMDeviceEnumerator,
) -> Option<(IMMDevice, String)> {
    let topology: IDeviceTopology = endpoint.Activate(CLSCTX_ALL, None).ok()?;
    let connector: IConnector = topology.GetConnector(0).ok()?;

    if let Ok(raw_filter_id) = connector.GetDeviceIdConnectedTo() {
        let filter_id = take_pwstr(raw_filter_id);
        if !filter_id.is_empty() {
            let wide: Vec<u16> = filter_id.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(ks_dev) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) {
                return Some((ks_dev, filter_id));
            }
        }
    }

    let connected_to = connector.GetConnectedTo().ok()?;
    let part: IPart = connected_to.cast().ok()?;
    let ks_topology: IDeviceTopology = part.GetTopologyObject().ok()?;
    let raw_filter_id = ks_topology.GetDeviceId().ok()?;
    let filter_id = take_pwstr(raw_filter_id);
    if filter_id.is_empty() {
        return None;
    }
    let wide: Vec<u16> = filter_id.encode_utf16().chain(std::iter::once(0)).collect();
    let ks_dev = enumerator.GetDevice(PCWSTR(wide.as_ptr())).ok()?;
    Some((ks_dev, filter_id))
}

/// Detects whether an `IMMDevice` endpoint belongs to the Windows Bluetooth Audio stack
/// (including standard `BTHENUM#`, `BTHHFENUM#`, BLE Audio, and Intel SST `intcbttopo` offload).
pub fn is_bluetooth_endpoint(endpoint: &IMMDevice, enumerator: &IMMDeviceEnumerator) -> bool {
    unsafe {
        if let Some((_, filter_id)) = resolve_ks_filter_device(endpoint, enumerator) {
            let upper = filter_id.to_ascii_uppercase();
            if upper.contains("BTHENUM")
                || upper.contains("BTHHFENUM")
                || upper.contains("BTHLE")
                || upper.contains("INTCBTTOPO")
                || upper.contains("BLUETOOTH")
                || upper.contains("{0000110B-")
                || upper.contains("{0000111E-")
            {
                return true;
            }
        }
        if let Ok(store) = endpoint.OpenPropertyStore(STGM_READ) {
            if let Some(iface) = read_prop_string(&store, &PKEY_DeviceInterface_FriendlyName) {
                let lower = iface.to_ascii_lowercase();
                if lower.contains("bluetooth") || lower.contains("hands-free") {
                    return true;
                }
            }
        }
        false
    }
}

fn clean_bt_name(adapter: &str, title: &str) -> String {
    let base = if !adapter.is_empty() { adapter } else { title };
    let cleaned = base
        .replace("Hands-Free AG Audio", "")
        .replace("Hands-Free AG", "")
        .replace("Hands-Free", "")
        .replace("Stereo", "")
        .replace("Bluetooth", "")
        .trim()
        .trim_matches(|c| c == '-' || c == '(' || c == ')')
        .trim()
        .to_string();

    if cleaned.is_empty() {
        if !adapter.is_empty() {
            adapter.to_string()
        } else {
            title.to_string()
        }
    } else {
        cleaned
    }
}

/// Queries all currently paired Bluetooth audio devices (connected & disconnected) on Windows 10 and Windows 11.
pub fn query_bluetooth_audio_devices(
    enumerator: &IMMDeviceEnumerator,
    pending_ops: &HashMap<String, BtConnectionState>,
) -> Vec<BluetoothAudioDevice> {
    let paired_containers = query_paired_bt_containers();
    let mut grouped: HashMap<String, BluetoothAudioDevice> = HashMap::new();

    unsafe {
        let mask = DEVICE_STATE(
            DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0 | DEVICE_STATE_NOTPRESENT.0,
        );
        let Ok(collection) = enumerator.EnumAudioEndpoints(eAll, mask) else {
            return Vec::new();
        };
        let Ok(render_collection) = enumerator.EnumAudioEndpoints(eRender, mask) else {
            return Vec::new();
        };

        let mut render_ids = HashSet::new();
        let r_count = render_collection.GetCount().unwrap_or(0);
        for i in 0..r_count {
            if let Ok(r_dev) = render_collection.Item(i) {
                if let Ok(raw) = r_dev.GetId() {
                    render_ids.insert(take_pwstr(raw));
                }
            }
        }

        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(dev) = collection.Item(i) else {
                continue;
            };

            let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
                continue;
            };
            let cid_opt = read_prop_string(&store, &PKEY_DEVICE_CONTAINER_ID)
                .map(|s| s.to_ascii_lowercase());

            let in_paired_bt = cid_opt
                .as_ref()
                .is_some_and(|cid| paired_containers.contains_key(cid));

            let dev_state = dev.GetState().unwrap_or(DEVICE_STATE_UNPLUGGED);
            if !in_paired_bt {
                if dev_state == DEVICE_STATE_NOTPRESENT || !is_bluetooth_endpoint(&dev, enumerator) {
                    continue;
                }
            }

            let Ok(raw_id) = dev.GetId() else {
                continue;
            };
            let ep_id = take_pwstr(raw_id);
            let is_connected = dev_state == DEVICE_STATE_ACTIVE;
            let is_render = render_ids.contains(&ep_id);

            let container_key = cid_opt.unwrap_or_else(|| ep_id.clone());
            let (title, adapter) = parse_endpoint_names(&store);
            let combined_lower = format!("{} {}", title, adapter).to_ascii_lowercase();
            let is_stereo_a2dp =
                !combined_lower.contains("hands-free") && !combined_lower.contains("aux jack");
            let friendly_name = clean_bt_name(&adapter, &title);

            let mut battery = paired_containers
                .get(&container_key)
                .and_then(|info| info.battery);
            if battery.is_none() {
                battery =
                    read_prop_u8(&store, &PKEY_BLUETOOTH_BATTERY).filter(|&b| b > 0 && b <= 100);
            }
            if battery.is_none() {
                if let Some((ks_dev, _)) = resolve_ks_filter_device(&dev, enumerator) {
                    if let Ok(ks_store) = ks_dev.OpenPropertyStore(STGM_READ) {
                        battery = read_prop_u8(&ks_store, &PKEY_BLUETOOTH_BATTERY)
                            .filter(|&b| b > 0 && b <= 100);
                    }
                }
            }

            let effective_state = if let Some(&pending) = pending_ops.get(&container_key) {
                pending
            } else if is_connected {
                BtConnectionState::Connected
            } else {
                BtConnectionState::Disconnected
            };

            grouped
                .entry(container_key.clone())
                .and_modify(|existing| {
                    if is_connected && !pending_ops.contains_key(&container_key) {
                        existing.state = BtConnectionState::Connected;
                    }
                    if existing.battery.is_none() && battery.is_some() {
                        existing.battery = battery;
                    }
                    if is_render
                        && (existing.primary_render_id.is_none()
                            || (is_stereo_a2dp && is_connected)
                            || (is_stereo_a2dp && existing.state != BtConnectionState::Connected))
                    {
                        existing.primary_render_id = Some(ep_id.clone());
                        if is_stereo_a2dp && !friendly_name.is_empty() {
                            existing.name = friendly_name.clone();
                        }
                    }
                    existing.endpoint_ids.push(ep_id.clone());
                })
                .or_insert_with(|| BluetoothAudioDevice {
                    container_id: container_key,
                    name: friendly_name,
                    state: effective_state,
                    battery: if is_connected { battery } else { None },
                    endpoint_ids: vec![ep_id.clone()],
                    primary_render_id: if is_render { Some(ep_id) } else { None },
                });
        }
    }

    for dev in grouped.values_mut() {
        if dev.state != BtConnectionState::Connected {
            dev.battery = None;
        }
    }

    let mut list: Vec<BluetoothAudioDevice> = grouped.into_values().collect();
    list.sort_by(|a, b| {
        let a_conn = matches!(
            a.state,
            BtConnectionState::Connected | BtConnectionState::Connecting
        );
        let b_conn = matches!(
            b.state,
            BtConnectionState::Connected | BtConnectionState::Connecting
        );
        b_conn
            .cmp(&a_conn)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

/// Connects or disconnects a paired Bluetooth audio device via `IKsControl::KsProperty(KSPROPSETID_BtAudio)`.
pub fn set_bluetooth_device_connected(
    endpoint_ids: &[String],
    primary_render_id: Option<&str>,
    connect: bool,
) -> bool {
    let command = if connect {
        KSPROPERTY_ONESHOT_RECONNECT
    } else {
        KSPROPERTY_ONESHOT_DISCONNECT
    };

    let Ok(enumerator) = create_enumerator_for_worker() else {
        return false;
    };

    let mut any_succeeded = false;

    unsafe {
        for ep_id in endpoint_ids {
            let wide: Vec<u16> = ep_id.encode_utf16().chain(std::iter::once(0)).collect();
            let Ok(endpoint) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) else {
                continue;
            };
            if let Some((ks_dev, _)) = resolve_ks_filter_device(&endpoint, &enumerator) {
                if let Ok(ks_ctrl) = ks_dev.Activate::<IKsControl>(CLSCTX_ALL, None) {
                    if ks_ctrl.send_bt_command(command).is_ok() {
                        any_succeeded = true;
                    }
                }
            }
        }
    }

    if connect && any_succeeded {
        for _ in 0..14 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let mut target_render: Option<String> = None;
            unsafe {
                if let Some(render_id) = primary_render_id {
                    let wide: Vec<u16> =
                        render_id.encode_utf16().chain(std::iter::once(0)).collect();
                    if let Ok(ep) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) {
                        if ep.GetState().unwrap_or(DEVICE_STATE_UNPLUGGED) == DEVICE_STATE_ACTIVE {
                            target_render = Some(render_id.to_string());
                        }
                    }
                }
                if target_render.is_none() {
                    for ep_id in endpoint_ids {
                        let wide: Vec<u16> =
                            ep_id.encode_utf16().chain(std::iter::once(0)).collect();
                        if let Ok(ep) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) {
                            if ep.GetState().unwrap_or(DEVICE_STATE_UNPLUGGED) == DEVICE_STATE_ACTIVE
                                && ep_id.starts_with("{0.0.0.")
                            {
                                target_render = Some(ep_id.clone());
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(active_id) = target_render {
                let _ = set_default_output_device(&active_id);
                break;
            }
        }
    }

    any_succeeded
}

/// Scans for nearby unpaired Classic Bluetooth & BLE devices for up to 10s using native WinRT `DeviceWatcher`.
/// Streams live results to `on_update`. Runs on a background MTA worker thread (zero admin required).
pub fn scan_nearby_unpaired_bt_devices<F>(stop: Arc<AtomicBool>, on_update: F)
where
    F: Fn(Vec<DiscoveredBtDevice>) + Send + Sync + 'static,
{
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let aqs = HSTRING::from(
        "System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#False AND \
         (System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR \
          System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\")",
    );

    let Ok(watcher) = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &aqs,
        None,
        DeviceInformationKind::AssociationEndpoint,
    ) else {
        return;
    };

    let found_map: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
    let cb = Arc::new(on_update);

    let emit_snapshot = {
        let found_map = Arc::clone(&found_map);
        let cb = Arc::clone(&cb);
        move || {
            let mut list: Vec<DiscoveredBtDevice> = found_map
                .lock()
                .map(|m| {
                    m.iter()
                        .map(|(id, name)| DiscoveredBtDevice {
                            id: id.clone(),
                            name: name.clone(),
                            pairing: false,
                        })
                        .collect()
                })
                .unwrap_or_default();
            list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            cb(list);
        }
    };

    let added_handler = {
        let found_map = Arc::clone(&found_map);
        let emit = emit_snapshot.clone();
        TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_sender, info| {
            if let Some(dev) = info {
                let name = dev.Name().map(|s| s.to_string()).unwrap_or_default();
                let trimmed = name.trim();
                let can_pair = dev
                    .Pairing()
                    .and_then(|p| p.CanPair())
                    .unwrap_or(true);
                if !trimmed.is_empty() && can_pair {
                    if let Ok(id) = dev.Id() {
                        let id_s = id.to_string();
                        let changed = found_map
                            .lock()
                            .map(|mut m| m.insert(id_s, trimmed.to_string()).is_none())
                            .unwrap_or(false);
                        if changed {
                            emit();
                        }
                    }
                }
            }
            Ok(())
        })
    };

    let _updated_handler =
        TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, _| Ok(()));

    let added_token = watcher.Added(&added_handler).ok();
    let _ = watcher.Updated(&_updated_handler);
    if watcher.Start().is_err() {
        return;
    }

    for _ in 0..100 {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let _ = watcher.Stop();
    if let Some(tok) = added_token {
        let _ = watcher.RemoveAdded(tok);
    }
}

/// Pairs a newly discovered Bluetooth device natively via WinRT `DeviceInformationCustomPairing::PairAsync`
/// and automatically connects audio if the paired device exposes Bluetooth Audio endpoints.
pub fn pair_new_bluetooth_device_worker(aep_id: &str) -> Result<String, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let h_id = HSTRING::from(aep_id);
    let dev_info = DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
        &h_id,
        None,
        DeviceInformationKind::AssociationEndpoint,
    )
    .map_err(|e| format!("Device lookup failed: {}", e))?
    .get()
    .map_err(|e| format!("Device resolution failed: {}", e))?;

    let dev_name = dev_info
        .Name()
        .map(|s| s.to_string())
        .unwrap_or_else(|_| String::from("Bluetooth Device"));
    let pairing = dev_info
        .Pairing()
        .map_err(|e| format!("Pairing interface unavailable: {}", e))?;
    let custom = pairing
        .Custom()
        .map_err(|e| format!("Custom pairing unavailable: {}", e))?;

    let req_handler =
        TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(
            move |_sender, args| {
                if let Some(args) = args {
                    let kind = args.PairingKind().unwrap_or(DevicePairingKinds::ConfirmOnly);
                    if kind == DevicePairingKinds::ConfirmPinMatch {
                        let pin = args.Pin().map(|p| p.to_string()).unwrap_or_default();
                        let prompt = format!(
                            "Confirm this Bluetooth PIN matches your device:\n\n    {}\n\nPair now?",
                            pin
                        );
                        let wide: Vec<u16> =
                            prompt.encode_utf16().chain(std::iter::once(0)).collect();
                        let ans = unsafe {
                            MessageBoxW(
                                None,
                                PCWSTR(wide.as_ptr()),
                                w!("Bluetooth Pairing"),
                                MB_YESNO | MB_ICONQUESTION,
                            )
                        };
                        if ans == IDYES {
                            let _ = args.Accept();
                        }
                    } else if kind == DevicePairingKinds::ProvidePin {
                        let _ = args.AcceptWithPin(&HSTRING::from("0000"));
                    } else {
                        let _ = args.Accept();
                    }
                }
                Ok(())
            },
        );

    let tok = custom.PairingRequested(&req_handler).ok();
    let kinds = DevicePairingKinds::ConfirmOnly
        | DevicePairingKinds::ConfirmPinMatch
        | DevicePairingKinds::ProvidePin;

    let status = custom
        .PairAsync(kinds)
        .and_then(|op| op.get())
        .and_then(|res| res.Status())
        .or_else(|_| {
            pairing
                .PairAsync()
                .and_then(|op| op.get())
                .and_then(|res| res.Status())
        })
        .map_err(|e| format!("Pairing failed: {}", e))?;

    if let Some(t) = tok {
        let _ = custom.RemovePairingRequested(t);
    }

    if status == DevicePairingResultStatus::Paired
        || status == DevicePairingResultStatus::AlreadyPaired
    {
        // Give Windows 700ms to create Bluetooth audio endpoints, then auto-connect audio if present
        std::thread::sleep(std::time::Duration::from_millis(700));
        if let Ok(enumerator) = create_enumerator_for_worker() {
            let bt_devs = query_bluetooth_audio_devices(&enumerator, &HashMap::new());
            if let Some(matched) = bt_devs.iter().find(|b| {
                b.name
                    .to_ascii_lowercase()
                    .contains(&dev_name.to_ascii_lowercase())
                    || dev_name
                        .to_ascii_lowercase()
                        .contains(&b.name.to_ascii_lowercase())
            }) {
                if matched.state != BtConnectionState::Connected {
                    let _ = set_bluetooth_device_connected(
                        &matched.endpoint_ids,
                        matched.primary_render_id.as_deref(),
                        true,
                    );
                }
            }
        }
        Ok(dev_name)
    } else {
        Err(format!("Pairing returned status {:?}", status))
    }
}

/// Lists external user-facing wired USB peripherals (USB mice, keyboards, gamepads, USB audio dongles)
/// via `CfgMgr32.dll`, explicitly excluding internal motherboard/ACPI/PS2/ELAN/virtual hardware noise.
pub fn query_wired_usb_peripherals() -> Vec<WiredPeripheral> {
    let mut results: Vec<WiredPeripheral> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;

    unsafe {
        let mut buf_len = 0u32;
        if CM_Get_Device_ID_List_SizeW(&mut buf_len, w!("HID"), flags) != CR_SUCCESS || buf_len <= 1
        {
            return results;
        }
        let mut buf = vec![0u16; buf_len as usize];
        if CM_Get_Device_ID_ListW(w!("HID"), buf.as_mut_ptr(), buf_len, flags) != CR_SUCCESS {
            return results;
        }

        let mut start = 0usize;
        while start < buf.len() && buf[start] != 0 {
            let mut end = start;
            while end < buf.len() && buf[end] != 0 {
                end += 1;
            }
            let dev_id_str = String::from_utf16_lossy(&buf[start..end]);
            let upper = dev_id_str.to_ascii_uppercase();

            // Strictly external USB HID devices only (exclude Bluetooth HID, internal ACPI/I2C/ELAN/INTC/SYN touchpads, virtual)
            let is_usb_hid = upper.starts_with("HID\\VID_");
            let is_internal_or_bt = upper.contains("BTHENUM")
                || upper.contains("BTHLE")
                || upper.contains("ELAN")
                || upper.contains("SYN")
                || upper.contains("INTC")
                || upper.contains("MSFT")
                || upper.contains("CONVERTEDDEVICE");

            if is_usb_hid && !is_internal_or_bt {
                let mut devinst = 0u32;
                let dev_id_ptr = PCWSTR(buf.as_ptr().add(start));
                if CM_Locate_DevNodeW(&mut devinst, dev_id_ptr, CM_LOCATE_DEVNODE_NORMAL)
                    == CR_SUCCESS
                {
                    if let Some(name) = read_devnode_string(devinst, &PKEY_DEVPKEY_FRIENDLY_NAME)
                        .or_else(|| read_devnode_string(devinst, &PKEY_DEVPKEY_NAME))
                    {
                        let low = name.to_ascii_lowercase();
                        // Skip generic low-level HID consumer/vendor/system collections
                        let is_noise = low.contains("vendor-defined")
                            || low.contains("consumer control")
                            || low.contains("system controller")
                            || low.contains("hid-compliant device")
                            || low.contains("wireless radio controls")
                            || low.contains("touch pad")
                            || low.contains("touchscreen")
                            || low.contains("pen ");

                        if !is_noise {
                            let kind = if low.contains("mouse") {
                                Some(WiredPeripheralKind::Mouse)
                            } else if low.contains("keyboard") {
                                Some(WiredPeripheralKind::Keyboard)
                            } else if low.contains("controller")
                                || low.contains("gamepad")
                                || low.contains("xbox")
                                || low.contains("dualsense")
                                || low.contains("dualshock")
                            {
                                Some(WiredPeripheralKind::Gamepad)
                            } else {
                                None
                            };

                            if let Some(k) = kind {
                                // Extract VID/PID badge for uniqueness and detail
                                let detail = if let Some(vid_pos) = upper.find("VID_") {
                                    let slice = &upper[vid_pos..];
                                    let end_pos = slice.find('\\').unwrap_or(slice.len()).min(17);
                                    format!("USB  ·  {}", &slice[..end_pos])
                                } else {
                                    String::from("USB Wired")
                                };
                                let dedup_key = format!("{}|{}", name.to_ascii_lowercase(), detail);
                                if seen_names.insert(dedup_key) {
                                    results.push(WiredPeripheral {
                                        id: dev_id_str,
                                        name,
                                        kind: k,
                                        detail,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            start = end + 1;
        }
    }

    results.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    results
}
