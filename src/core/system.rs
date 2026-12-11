use std::ffi::c_void;

use windows::core::{s, w, GUID, HSTRING};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{
    NetworkOperatorTetheringManager, TetheringOperationStatus, TetheringOperationalState,
};
use windows::Win32::Foundation::{FreeLibrary, LocalFree, HLOCAL};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    PowerSetActiveScheme, PowerWriteACValueIndex, PowerWriteDCValueIndex, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Windows 10 (1709+) & Windows 11 Power Overlay Scheme GUIDs (zero-admin user session control)
const OVERLAY_EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const OVERLAY_BALANCED: GUID = GUID::from_u128(0x00000000_0000_0000_0000_000000000000);
const OVERLAY_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

/// Classic Windows Power Plan GUIDs (fallback for pre-1709 Windows 10)
const PLAN_POWER_SAVER: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
const PLAN_BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const PLAN_HIGH_PERF: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

/// Energy Saver / Battery Saver Subgroup & Battery Threshold Setting GUIDs (Windows 10 & 11)
const SUB_ENERGYSAVER: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);
const ESBATTTHRESHOLD: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);

type PowerGetEffectiveOverlaySchemeFn = unsafe extern "system" fn(*mut GUID) -> u32;
type PowerSetActiveOverlaySchemeFn = unsafe extern "system" fn(*const GUID) -> u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalClock {
    pub year: i32,
    pub month: u32,   // 1..=12
    pub day: u32,     // 1..=31
    pub weekday: u16, // 0 = Sunday .. 6 = Saturday
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalClock {
    pub fn now() -> Self {
        let st = unsafe { GetLocalTime() };
        Self {
            year: st.wYear as i32,
            month: (st.wMonth as u32).clamp(1, 12),
            day: (st.wDay as u32).clamp(1, 31),
            weekday: st.wDayOfWeek % 7,
            hour: st.wHour as u32,
            minute: st.wMinute as u32,
            second: st.wSecond as u32,
        }
    }

    pub fn hh_mm(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub fn hh_mm_ss(&self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }

    pub fn weekday_name(&self) -> &'static str {
        match self.weekday {
            0 => "Sunday",
            1 => "Monday",
            2 => "Tuesday",
            3 => "Wednesday",
            4 => "Thursday",
            5 => "Friday",
            _ => "Saturday",
        }
    }

    pub fn short_date(&self) -> String {
        format!("{} {} {}", &self.weekday_name()[..3], self.day, &month_name(self.month)[..3])
    }

    pub fn full_date(&self) -> String {
        format!("{} {} {}", self.day, month_name(self.month), self.year)
    }
}

pub fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "Month",
    }
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 30,
    }
}

/// Sakamoto's algorithm: returns `0` = Sunday .. `6` = Saturday for day 1 of `(year, month)`.
pub fn first_weekday_sun0(mut year: i32, month: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let m = month.clamp(1, 12) as usize;
    if m < 3 {
        year -= 1;
    }
    ((year + year / 4 - year / 100 + year / 400 + T[m - 1] + 1).rem_euclid(7)) as usize
}

pub fn prev_month(year: i32, month: u32) -> (i32, u32) {
    if month <= 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

pub fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month >= 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    Efficiency,
    Balanced,
    Performance,
}

#[derive(Clone, Debug)]
pub struct BatterySnapshot {
    pub has_battery: bool,
    pub percent: u8,
    pub ac_plugged: bool,
    pub charging: bool,
    pub saver_on: bool,
    pub life_seconds: Option<u32>,
    pub power_mode: PowerMode,
}

impl Default for BatterySnapshot {
    fn default() -> Self {
        Self {
            has_battery: false,
            percent: 100,
            ac_plugged: true,
            charging: false,
            saver_on: false,
            life_seconds: None,
            power_mode: PowerMode::Balanced,
        }
    }
}

impl BatterySnapshot {
    pub fn status_line(&self) -> String {
        if !self.has_battery {
            return if self.saver_on {
                String::from("Desktop AC  ·  Energy Saver On")
            } else {
                String::from("Desktop AC Power")
            };
        }
        let mut parts = Vec::new();
        if self.charging {
            parts.push(String::from("Charging"));
        } else if self.ac_plugged {
            parts.push(String::from("Plugged in"));
        } else if let Some(sec) = self.life_seconds {
            let mins = sec / 60;
            let h = mins / 60;
            let m = mins % 60;
            if h > 0 {
                parts.push(format!("{}h {}m left", h, m));
            } else {
                parts.push(format!("{}m left", m.max(1)));
            }
        } else {
            parts.push(String::from("On battery"));
        }
        if self.saver_on {
            parts.push(String::from("Saver On"));
        }
        parts.join("  ·  ")
    }
}

pub fn query_battery_snapshot() -> BatterySnapshot {
    let mut snap = BatterySnapshot::default();
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_ok() {
            snap.has_battery = (sps.BatteryFlag & 128) == 0 && sps.BatteryLifePercent <= 100;
            snap.percent = if snap.has_battery {
                sps.BatteryLifePercent
            } else {
                100
            };
            snap.ac_plugged = sps.ACLineStatus == 1;
            snap.charging = (sps.BatteryFlag & 8) != 0;
            snap.life_seconds = if sps.BatteryLifeTime != u32::MAX && sps.BatteryLifeTime > 0 {
                Some(sps.BatteryLifeTime)
            } else {
                None
            };
            snap.saver_on = sps.SystemStatusFlag != 0;
        }

        // Read Windows 10/11 Power Mode overlay scheme via dynamic GetProcAddress (safe on all Win10/11)
        if let Some(guid) = get_effective_overlay_scheme() {
            snap.power_mode = if guid == OVERLAY_EFFICIENCY {
                PowerMode::Efficiency
            } else if guid == OVERLAY_PERFORMANCE {
                PowerMode::Performance
            } else {
                PowerMode::Balanced
            };
        }

        // Check active scheme Energy Saver threshold as secondary signal (covers Win11 AC Energy Saver)
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active_ptr).0 == 0 && !active_ptr.is_null() {
            let scheme = *active_ptr;
            let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));

            if snap.power_mode == PowerMode::Balanced {
                if scheme == PLAN_POWER_SAVER {
                    snap.power_mode = PowerMode::Efficiency;
                } else if scheme == PLAN_HIGH_PERF {
                    snap.power_mode = PowerMode::Performance;
                }
            }

            let mut thresh = 0u32;
            let ok = if snap.ac_plugged {
                PowerReadACValueIndex(
                    None,
                    Some(&scheme),
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    &mut thresh,
                )
                .0 == 0
            } else {
                PowerReadDCValueIndex(
                    None,
                    Some(&scheme),
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    &mut thresh,
                ) == 0
            };
            if ok && thresh >= 100 {
                snap.saver_on = true;
            }
        }
    }
    snap
}

unsafe fn get_effective_overlay_scheme() -> Option<GUID> {
    let hmod = LoadLibraryW(w!("powrprof.dll")).ok()?;
    let proc = GetProcAddress(hmod, s!("PowerGetEffectiveOverlayScheme"));
    let res = if let Some(p) = proc {
        let f: PowerGetEffectiveOverlaySchemeFn = std::mem::transmute(p);
        let mut guid = GUID::zeroed();
        if f(&mut guid) == 0 {
            Some(guid)
        } else {
            None
        }
    } else {
        None
    };
    let _ = FreeLibrary(hmod);
    res
}

/// Switches Windows 10 (1709+) & Windows 11 Power Mode (`Efficiency` / `Balanced` / `Performance`)
/// without administrator rights, falling back to classic Power Plans on older Windows 10 builds.
pub fn set_power_mode(mode: PowerMode) -> bool {
    let overlay_guid = match mode {
        PowerMode::Efficiency => OVERLAY_EFFICIENCY,
        PowerMode::Balanced => OVERLAY_BALANCED,
        PowerMode::Performance => OVERLAY_PERFORMANCE,
    };
    unsafe {
        if let Ok(hmod) = LoadLibraryW(w!("powrprof.dll")) {
            let ok = if let Some(p) = GetProcAddress(hmod, s!("PowerSetActiveOverlayScheme")) {
                let f: PowerSetActiveOverlaySchemeFn = std::mem::transmute(p);
                f(&overlay_guid) == 0
            } else {
                false
            };
            let _ = FreeLibrary(hmod);
            if ok {
                return true;
            }
        }
        // Fallback for older pre-1709 Windows 10
        let plan_guid = match mode {
            PowerMode::Efficiency => PLAN_POWER_SAVER,
            PowerMode::Balanced => PLAN_BALANCED,
            PowerMode::Performance => PLAN_HIGH_PERF,
        };
        PowerSetActiveScheme(None, Some(&plan_guid)).0 == 0
    }
}

/// Toggles Windows Battery Saver / Energy Saver ON or OFF on both Windows 10 & Windows 11 (zero admin).
pub fn toggle_battery_saver(enable: bool) -> bool {
    let mut any_ok = false;
    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active_ptr).0 == 0 && !active_ptr.is_null() {
            let scheme = *active_ptr;
            let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));

            let dc_val = if enable { 100u32 } else { 20u32 };
            let ac_val = if enable { 100u32 } else { 0u32 };
            let r1 = PowerWriteDCValueIndex(
                None,
                &scheme,
                Some(&SUB_ENERGYSAVER),
                Some(&ESBATTTHRESHOLD),
                dc_val,
            );
            let r2 = PowerWriteACValueIndex(
                None,
                &scheme,
                Some(&SUB_ENERGYSAVER),
                Some(&ESBATTTHRESHOLD),
                ac_val,
            );
            let r3 = PowerSetActiveScheme(None, Some(&scheme));
            if r1 == 0 || r2.0 == 0 || r3.0 == 0 {
                any_ok = true;
            }
        }
    }
    let overlay_ok = set_power_mode(if enable {
        PowerMode::Efficiency
    } else {
        PowerMode::Balanced
    });
    any_ok || overlay_ok
}

#[derive(Clone, Debug)]
pub struct HotspotSnapshot {
    pub available: bool,
    pub is_on: bool,
    pub busy: bool,
    pub client_count: u32,
    pub max_clients: u32,
    pub ssid: String,
    pub passphrase: String,
    pub status_note: Option<String>,
}

impl Default for HotspotSnapshot {
    fn default() -> Self {
        Self {
            available: false,
            is_on: false,
            busy: false,
            client_count: 0,
            max_clients: 8,
            ssid: String::new(),
            passphrase: String::new(),
            status_note: None,
        }
    }
}

fn open_tethering_manager() -> Result<NetworkOperatorTetheringManager, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let profile = NetworkInformation::GetInternetConnectionProfile()
        .map_err(|_| String::from("No active internet connection to share"))?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)
        .map_err(|e| format!("Hotspot unavailable ({})", e.message()))
}

/// Queries live Windows Mobile Hotspot state, connected clients, SSID, and Passphrase (non-admin WinRT).
pub fn query_hotspot_snapshot_worker() -> HotspotSnapshot {
    let Ok(mgr) = open_tethering_manager() else {
        return HotspotSnapshot {
            available: false,
            status_note: Some(String::from("Connect to internet to enable Hotspot")),
            ..Default::default()
        };
    };

    let state = mgr
        .TetheringOperationalState()
        .unwrap_or(TetheringOperationalState::Off);
    let is_on = state == TetheringOperationalState::On;
    let busy = state == TetheringOperationalState::InTransition;
    let client_count = mgr.ClientCount().unwrap_or(0);
    let max_clients = mgr.MaxClientCount().unwrap_or(8).max(1);

    let (ssid, passphrase) = match mgr.GetCurrentAccessPointConfiguration() {
        Ok(cfg) => (
            cfg.Ssid().map(|s| s.to_string()).unwrap_or_default(),
            cfg.Passphrase().map(|s| s.to_string()).unwrap_or_default(),
        ),
        Err(_) => (String::new(), String::new()),
    };

    HotspotSnapshot {
        available: true,
        is_on,
        busy,
        client_count,
        max_clients,
        ssid,
        passphrase,
        status_note: None,
    }
}

/// Turns Windows Mobile Hotspot ON or OFF cleanly via native WinRT `NetworkOperatorTetheringManager`.
pub fn set_hotspot_enabled_worker(enable: bool) -> Result<HotspotSnapshot, String> {
    let mgr = open_tethering_manager()?;
    let res = if enable {
        mgr.StartTetheringAsync()
            .map_err(|e| format!("Start hotspot failed: {}", e.message()))?
            .get()
            .map_err(|e| format!("Start hotspot error: {}", e.message()))?
    } else {
        mgr.StopTetheringAsync()
            .map_err(|e| format!("Stop hotspot failed: {}", e.message()))?
            .get()
            .map_err(|e| format!("Stop hotspot error: {}", e.message()))?
    };

    let status = res.Status().unwrap_or(TetheringOperationStatus::Unknown);
    if status != TetheringOperationStatus::Success
        && status != TetheringOperationStatus::OperationInProgress
    {
        return Err(format!("Windows returned {:?}", status));
    }
    Ok(query_hotspot_snapshot_worker())
}

/// Updates Windows Mobile Hotspot Network Name (SSID) & Password natively (restarting cleanly if active).
pub fn configure_hotspot_credentials_worker(
    ssid: &str,
    passphrase: &str,
) -> Result<HotspotSnapshot, String> {
    let ssid_trim = ssid.trim();
    if ssid_trim.is_empty() {
        return Err(String::from("Network name cannot be empty"));
    }
    if passphrase.len() < 8 {
        return Err(String::from("Password must be at least 8 characters"));
    }

    let mgr = open_tethering_manager()?;
    let was_on = mgr
        .TetheringOperationalState()
        .map(|s| s == TetheringOperationalState::On)
        .unwrap_or(false);

    let cfg = mgr
        .GetCurrentAccessPointConfiguration()
        .map_err(|e| format!("Read hotspot config failed: {}", e.message()))?;
    cfg.SetSsid(&HSTRING::from(ssid_trim))
        .map_err(|e| format!("Invalid network name: {}", e.message()))?;
    cfg.SetPassphrase(&HSTRING::from(passphrase))
        .map_err(|e| format!("Invalid password: {}", e.message()))?;

    mgr.ConfigureAccessPointAsync(&cfg)
        .map_err(|e| format!("Save hotspot config failed: {}", e.message()))?
        .get()
        .map_err(|e| format!("Save hotspot config error: {}", e.message()))?;

    if was_on {
        if let Ok(stop_op) = mgr.StopTetheringAsync() {
            let _ = stop_op.get();
        }
        std::thread::sleep(std::time::Duration::from_millis(350));
        if let Ok(start_op) = mgr.StartTetheringAsync() {
            let _ = start_op.get();
        }
    }

    let mut snap = query_hotspot_snapshot_worker();
    snap.status_note = Some(String::from("Hotspot credentials saved"));
    Ok(snap)
}
