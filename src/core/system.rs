use std::ffi::c_void;
use std::mem::size_of;
use std::thread;
use std::time::Duration;

use windows::core::{s, w, GUID, HSTRING, PCWSTR};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{
    NetworkOperatorTetheringManager, TetheringOperationStatus, TetheringOperationalState,
};
use windows::Win32::Foundation::{CloseHandle, FreeLibrary, LocalFree, HLOCAL, SYSTEMTIME};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, DATE_LONGDATE, DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS,
    TIME_FORMAT_FLAGS, TIME_NOSECONDS,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    PowerSetActiveScheme, PowerWriteACValueIndex, PowerWriteDCValueIndex, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE,
    REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

/// Official Microsoft `GUID_POWER_SAVING_STATUS` for `RegisterPowerSettingNotification` (`WM_POWERBROADCAST`).
pub const GUID_POWER_SAVING_STATUS: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);
/// Official Microsoft `GUID_ACDC_POWER_SOURCE` for `RegisterPowerSettingNotification`.
pub const GUID_ACDC_POWER_SOURCE: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
/// Official Microsoft `GUID_BATTERY_PERCENTAGE_REMAINING` for `RegisterPowerSettingNotification`.
pub const GUID_BATTERY_PERCENTAGE_REMAINING: GUID =
    GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1);

/// Windows 10 (1709+) & Windows 11 Power Mode Overlay Scheme GUIDs (zero-admin user session control).
/// Explicitly separate from Battery Saver / Energy Saver.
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

/// `GUID_DEVICE_BATTERY` `{72631e54-78a4-11d0-bcf7-00aa00b7b32a}` for hardware capacity/health IOCTL
const GUID_DEVICE_BATTERY: GUID = GUID::from_u128(0x72631e54_78a4_11d0_bcf7_00aa00b7b32a);
const IOCTL_BATTERY_QUERY_TAG: u32 = 0x0029_4040;
const IOCTL_BATTERY_QUERY_INFORMATION: u32 = 0x0029_4044;
const CM_GET_DEVICE_INTERFACE_LIST_PRESENT: u32 = 0x0000_0000;
const CR_SUCCESS: u32 = 0;

#[link(name = "CfgMgr32")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(
        pul_len: *mut u32,
        interface_class_guid: *const GUID,
        device_id: PCWSTR,
        ul_flags: u32,
    ) -> u32;
    fn CM_Get_Device_Interface_ListW(
        interface_class_guid: *const GUID,
        device_id: PCWSTR,
        buffer: *mut u16,
        buffer_len: u32,
        ul_flags: u32,
    ) -> u32;
}

#[repr(C)]
struct BatteryQueryInformation {
    battery_tag: u32,
    information_level: u32, // 0 = BatteryInformation
    at_rate: i32,
}

#[repr(C)]
#[derive(Default)]
struct BatteryInformation {
    capabilities: u32,
    technology: u8,
    reserved: [u8; 3],
    chemistry: [u8; 4],
    designed_capacity: u32,
    full_charged_capacity: u32,
    default_alert1: u32,
    default_alert2: u32,
    critical_bias: u32,
    cycle_count: u32,
}

type PowerGetEffectiveOverlaySchemeFn = unsafe extern "system" fn(*mut GUID) -> u32;
type PowerSetActiveOverlaySchemeFn = unsafe extern "system" fn(*const GUID) -> u32;

/// Detects Windows build number from registry (`26100+` = Windows 11 24H2/25H2 "Energy Saver", else "Battery Saver").
pub fn windows_build_number() -> u32 {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return 0;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut buf = [0u16; 32];
        let mut bytes = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            w!("CurrentBuildNumber"),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut bytes),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok {
            return 0;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
            .trim()
            .parse::<u32>()
            .unwrap_or(0)
    }
}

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

    fn to_systemtime(&self) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: self.year.clamp(1601, 9999) as u16,
            wMonth: self.month as u16,
            wDayOfWeek: self.weekday,
            wDay: self.day as u16,
            wHour: self.hour as u16,
            wMinute: self.minute as u16,
            wSecond: self.second as u16,
            wMilliseconds: 0,
        }
    }

    /// Formats short time respecting Windows user regional settings (12h/24h).
    pub fn regional_time_short(&self) -> String {
        let st = self.to_systemtime();
        let mut buf = [0u16; 48];
        let n = unsafe {
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_NOSECONDS,
                Some(&st),
                PCWSTR::null(),
                Some(&mut buf),
            )
        };
        if n > 1 {
            let s = String::from_utf16_lossy(&buf[..(n as usize - 1)])
                .trim()
                .to_string();
            if !s.is_empty() {
                return s;
            }
        }
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// Formats full time with seconds respecting Windows user regional settings.
    pub fn regional_time_long(&self) -> String {
        let st = self.to_systemtime();
        let mut buf = [0u16; 48];
        let n = unsafe {
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_FORMAT_FLAGS(0),
                Some(&st),
                PCWSTR::null(),
                Some(&mut buf),
            )
        };
        if n > 1 {
            let s = String::from_utf16_lossy(&buf[..(n as usize - 1)])
                .trim()
                .to_string();
            if !s.is_empty() {
                return s;
            }
        }
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }

    /// Compact notch date respecting Windows regional ordering (e.g. `Fri, 11 Dec` / locale short date).
    pub fn regional_notch_date(&self) -> String {
        let st = self.to_systemtime();
        let mut buf = [0u16; 64];
        // Try localized "ddd, d MMM" first; fallback to user short date
        let n = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(&st),
                w!("ddd, d MMM"),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        if n > 1 {
            let s = String::from_utf16_lossy(&buf[..(n as usize - 1)])
                .trim()
                .to_string();
            if !s.is_empty() && s.chars().count() <= 16 {
                return s;
            }
        }
        let n2 = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                DATE_SHORTDATE,
                Some(&st),
                PCWSTR::null(),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        if n2 > 1 {
            let s = String::from_utf16_lossy(&buf[..(n2 as usize - 1)])
                .trim()
                .to_string();
            if !s.is_empty() {
                return s;
            }
        }
        self.short_date()
    }

    /// Full date respecting Windows user regional settings (e.g. `Friday, 11 December 2026`).
    pub fn regional_full_date(&self) -> String {
        let st = self.to_systemtime();
        let mut buf = [0u16; 96];
        let n = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                DATE_LONGDATE,
                Some(&st),
                PCWSTR::null(),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        if n > 1 {
            let s = String::from_utf16_lossy(&buf[..(n as usize - 1)])
                .trim()
                .to_string();
            if !s.is_empty() {
                return s;
            }
        }
        format!("{}, {}", self.weekday_name(), self.full_date())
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
        format!(
            "{} {} {}",
            &self.weekday_name()[..3],
            self.day,
            &month_name(self.month)[..3]
        )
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
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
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
    /// Strictly reflects actual OS `GetSystemPowerStatus().SystemStatusFlag != 0`. Never faked.
    pub saver_on: bool,
    pub is_win11_energy_saver: bool,
    pub life_seconds: Option<u32>,
    pub designed_capacity_mwh: Option<u32>,
    pub full_charged_capacity_mwh: Option<u32>,
    pub cycle_count: Option<u32>,
    pub power_mode: PowerMode,
    pub saver_note: Option<String>,
}

impl Default for BatterySnapshot {
    fn default() -> Self {
        Self {
            has_battery: false,
            percent: 0,
            ac_plugged: true,
            charging: false,
            saver_on: false,
            is_win11_energy_saver: false,
            life_seconds: None,
            designed_capacity_mwh: None,
            full_charged_capacity_mwh: None,
            cycle_count: None,
            power_mode: PowerMode::Balanced,
            saver_note: None,
        }
    }
}

impl BatterySnapshot {
    pub fn saver_label(&self) -> &'static str {
        if self.is_win11_energy_saver {
            "Energy Saver"
        } else {
            "Battery Saver"
        }
    }

    pub fn health_percent(&self) -> Option<u8> {
        let design = self.designed_capacity_mwh?;
        let full = self.full_charged_capacity_mwh?;
        if design == 0 || full == 0 {
            return None;
        }
        let pct = ((full as f64 / design as f64) * 100.0).round();
        if pct < 5.0 || pct > 120.0 {
            return None;
        }
        Some(pct.clamp(1.0, 100.0) as u8)
    }

    pub fn status_line(&self) -> String {
        if !self.has_battery {
            return if self.saver_on {
                format!("AC Power  ·  {} On", self.saver_label())
            } else {
                String::from("AC Power  ·  No battery detected")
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
                parts.push(format!("{}h {}m remaining", h, m));
            } else {
                parts.push(format!("{}m remaining", m.max(1)));
            }
        } else {
            parts.push(String::from("On battery"));
        }
        parts.push(if self.ac_plugged {
            String::from("AC")
        } else {
            String::from("Battery")
        });
        if self.saver_on {
            parts.push(format!("{} On", self.saver_label()));
        }
        parts.join("  ·  ")
    }
}

/// Reads genuine battery hardware capacity (`DesignedCapacity`, `FullChargedCapacity`, `CycleCount`)
/// via Win32 `IOCTL_BATTERY_QUERY_INFORMATION` (zero WMI overhead, zero admin). Returns `None` if not exposed.
fn query_battery_hardware_health() -> Option<(u32, u32, Option<u32>)> {
    unsafe {
        let mut len = 0u32;
        if CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &GUID_DEVICE_BATTERY,
            PCWSTR::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
            || len <= 1
        {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_Interface_ListW(
            &GUID_DEVICE_BATTERY,
            PCWSTR::null(),
            buf.as_mut_ptr(),
            len,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        ) != CR_SUCCESS
        {
            return None;
        }
        let mut start = 0usize;
        while start < buf.len() && buf[start] != 0 {
            let mut end = start;
            while end < buf.len() && buf[end] != 0 {
                end += 1;
            }
            let path = PCWSTR(buf.as_ptr().add(start));
            if let Ok(handle) = CreateFileW(
                path,
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            ) {
                if !handle.is_invalid() {
                    let wait_ms = 0u32;
                    let mut tag = 0u32;
                    let mut ret = 0u32;
                    let got_tag = DeviceIoControl(
                        handle,
                        IOCTL_BATTERY_QUERY_TAG,
                        Some(&wait_ms as *const u32 as *const c_void),
                        size_of::<u32>() as u32,
                        Some(&mut tag as *mut u32 as *mut c_void),
                        size_of::<u32>() as u32,
                        Some(&mut ret),
                        None,
                    )
                    .is_ok()
                        && tag != 0;

                    let mut res = None;
                    if got_tag {
                        let bqi = BatteryQueryInformation {
                            battery_tag: tag,
                            information_level: 0, // BatteryInformation
                            at_rate: 0,
                        };
                        let mut info = BatteryInformation::default();
                        let mut info_ret = 0u32;
                        if DeviceIoControl(
                            handle,
                            IOCTL_BATTERY_QUERY_INFORMATION,
                            Some(&bqi as *const BatteryQueryInformation as *const c_void),
                            size_of::<BatteryQueryInformation>() as u32,
                            Some(&mut info as *mut BatteryInformation as *mut c_void),
                            size_of::<BatteryInformation>() as u32,
                            Some(&mut info_ret),
                            None,
                        )
                        .is_ok()
                            && info.designed_capacity > 0
                            && info.full_charged_capacity > 0
                        {
                            let cycles = if info.cycle_count > 0 {
                                Some(info.cycle_count)
                            } else {
                                None
                            };
                            res = Some((
                                info.designed_capacity,
                                info.full_charged_capacity,
                                cycles,
                            ));
                        }
                    }
                    let _ = CloseHandle(handle);
                    if res.is_some() {
                        return res;
                    }
                }
            }
            start = end + 1;
        }
    }
    None
}

/// Queries accurate Windows Battery/Power status. Pass `include_hardware_health = true` when opening Battery tab.
pub fn query_battery_snapshot(include_hardware_health: bool) -> BatterySnapshot {
    let mut snap = BatterySnapshot {
        is_win11_energy_saver: windows_build_number() >= 26100,
        ..Default::default()
    };
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_ok() {
            snap.has_battery = (sps.BatteryFlag & 128) == 0 && sps.BatteryLifePercent <= 100;
            snap.percent = if snap.has_battery {
                sps.BatteryLifePercent
            } else {
                0
            };
            snap.ac_plugged = sps.ACLineStatus == 1;
            snap.charging = snap.has_battery && (sps.BatteryFlag & 8) != 0;
            snap.life_seconds =
                if snap.has_battery && sps.BatteryLifeTime != u32::MAX && sps.BatteryLifeTime > 0 {
                    Some(sps.BatteryLifeTime)
                } else {
                    None
                };
            // STRICT OS TRUTH: read ONLY from SystemStatusFlag (never faked via power plan or threshold)
            snap.saver_on = sps.SystemStatusFlag != 0;
        }

        // Separate Windows Power Mode overlay scheme (Win10 1709+ & Win11)
        if let Some(guid) = get_effective_overlay_scheme() {
            snap.power_mode = if guid == OVERLAY_EFFICIENCY {
                PowerMode::Efficiency
            } else if guid == OVERLAY_PERFORMANCE {
                PowerMode::Performance
            } else {
                PowerMode::Balanced
            };
        } else {
            let mut active_ptr: *mut GUID = std::ptr::null_mut();
            if PowerGetActiveScheme(None, &mut active_ptr).0 == 0 && !active_ptr.is_null() {
                let scheme = *active_ptr;
                let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));
                if scheme == PLAN_POWER_SAVER {
                    snap.power_mode = PowerMode::Efficiency;
                } else if scheme == PLAN_HIGH_PERF {
                    snap.power_mode = PowerMode::Performance;
                }
            }
        }
    }

    if include_hardware_health && snap.has_battery {
        if let Some((design, full, cycles)) = query_battery_hardware_health() {
            snap.designed_capacity_mwh = Some(design);
            snap.full_charged_capacity_mwh = Some(full);
            snap.cycle_count = cycles;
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

/// Switches Windows 10 (1709+) & Windows 11 Power Mode (`Efficiency` / `Balanced` / `Performance`).
/// Strictly separate from Battery Saver / Energy Saver.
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
        let plan_guid = match mode {
            PowerMode::Efficiency => PLAN_POWER_SAVER,
            PowerMode::Balanced => PLAN_BALANCED,
            PowerMode::Performance => PLAN_HIGH_PERF,
        };
        PowerSetActiveScheme(None, Some(&plan_guid)).0 == 0
    }
}

#[derive(Clone, Debug)]
pub struct SaverToggleResult {
    pub confirmed_on: bool,
    pub blocked_reason: Option<String>,
}

/// Attempts a genuine Windows Battery Saver / Energy Saver toggle WITHOUT touching Power Mode,
/// then strictly verifies `GetSystemPowerStatus().SystemStatusFlag`.
/// If Windows blocks programmatic toggling (e.g. while plugged into AC power), restores the previous
/// threshold cleanly and returns an honest explanation so the UI never fakes success.
pub fn toggle_battery_saver_verified(enable: bool) -> SaverToggleResult {
    let mut snap_before = SYSTEM_POWER_STATUS::default();
    let _ = unsafe { GetSystemPowerStatus(&mut snap_before) };
    let on_ac = snap_before.ACLineStatus == 1;
    let is_win11_es = windows_build_number() >= 26100;
    let feature_name = if is_win11_es {
        "Energy Saver"
    } else {
        "Battery Saver"
    };

    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active_ptr).0 == 0 && !active_ptr.is_null() {
            let scheme = *active_ptr;
            let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));

            let mut prev_dc = 20u32;
            let mut prev_ac = 0u32;
            let _ = PowerReadDCValueIndex(
                None,
                Some(&scheme),
                Some(&SUB_ENERGYSAVER),
                Some(&ESBATTTHRESHOLD),
                &mut prev_dc,
            );
            let _ = PowerReadACValueIndex(
                None,
                Some(&scheme),
                Some(&SUB_ENERGYSAVER),
                Some(&ESBATTTHRESHOLD),
                &mut prev_ac,
            );

            let next_dc = if enable { 100u32 } else { 0u32 };
            let next_ac = if enable { 100u32 } else { 0u32 };

            if on_ac {
                let _ = PowerWriteACValueIndex(
                    None,
                    &scheme,
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    next_ac,
                );
            } else {
                let _ = PowerWriteDCValueIndex(
                    None,
                    &scheme,
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    next_dc,
                );
            }
            let _ = PowerSetActiveScheme(None, Some(&scheme));

            // Allow Windows Power Manager to evaluate the new threshold and update SystemStatusFlag
            thread::sleep(Duration::from_millis(160));

            let mut after = SYSTEM_POWER_STATUS::default();
            let actual_on = GetSystemPowerStatus(&mut after).is_ok() && after.SystemStatusFlag != 0;
            if actual_on == enable {
                // If turning OFF on battery and prev threshold was <= current pct, keep clean 20% default if it was 100%
                if !enable && !on_ac && prev_dc < after.BatteryLifePercent as u32 {
                    let _ = PowerWriteDCValueIndex(
                        None,
                        &scheme,
                        Some(&SUB_ENERGYSAVER),
                        Some(&ESBATTTHRESHOLD),
                        prev_dc,
                    );
                    let _ = PowerSetActiveScheme(None, Some(&scheme));
                }
                return SaverToggleResult {
                    confirmed_on: actual_on,
                    blocked_reason: None,
                };
            }

            // Windows did NOT change SystemStatusFlag -> revert threshold so we leave system clean!
            if on_ac {
                let _ = PowerWriteACValueIndex(
                    None,
                    &scheme,
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    prev_ac,
                );
            } else {
                let _ = PowerWriteDCValueIndex(
                    None,
                    &scheme,
                    Some(&SUB_ENERGYSAVER),
                    Some(&ESBATTTHRESHOLD),
                    prev_dc,
                );
            }
            let _ = PowerSetActiveScheme(None, Some(&scheme));

            let reason = if on_ac {
                format!(
                    "Windows restricts {} toggle while on AC — use More Battery Settings",
                    feature_name
                )
            } else {
                format!(
                    "Windows did not allow {} change — open More Battery Settings",
                    feature_name
                )
            };
            return SaverToggleResult {
                confirmed_on: actual_on,
                blocked_reason: Some(reason),
            };
        }
    }

    let mut after = SYSTEM_POWER_STATUS::default();
    let actual_on = unsafe { GetSystemPowerStatus(&mut after).is_ok() && after.SystemStatusFlag != 0 };
    SaverToggleResult {
        confirmed_on: actual_on,
        blocked_reason: Some(format!(
            "Could not toggle {} directly — open More Battery Settings",
            feature_name
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotspotAvailability {
    Available,
    NoInternetToShare,
    Unsupported,
}

#[derive(Clone, Debug)]
pub struct HotspotClient {
    pub display_name: String,
    pub mac_address: String,
    pub ip_address: Option<String>,
}

#[derive(Clone, Debug)]
pub struct HotspotSnapshot {
    pub availability: HotspotAvailability,
    pub available: bool,
    pub is_on: bool,
    pub busy: bool,
    pub client_count: u32,
    pub max_clients: u32,
    pub clients: Vec<HotspotClient>,
    pub ssid: String,
    pub passphrase: String,
    pub status_note: Option<String>,
}

impl Default for HotspotSnapshot {
    fn default() -> Self {
        Self {
            availability: HotspotAvailability::NoInternetToShare,
            available: false,
            is_on: false,
            busy: false,
            client_count: 0,
            max_clients: 8,
            clients: Vec::new(),
            ssid: String::new(),
            passphrase: String::new(),
            status_note: None,
        }
    }
}

fn open_tethering_manager() -> Result<NetworkOperatorTetheringManager, (HotspotAvailability, String)>
{
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let profile = NetworkInformation::GetInternetConnectionProfile().map_err(|_| {
        (
            HotspotAvailability::NoInternetToShare,
            String::from("Connect to internet to enable Mobile Hotspot"),
        )
    })?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile).map_err(|e| {
        (
            HotspotAvailability::Unsupported,
            format!("Mobile Hotspot unsupported on this device ({})", e.message()),
        )
    })
}

/// Queries live Windows Mobile Hotspot state, connected clients (`GetTetheringClients`), SSID, and Passphrase.
pub fn query_hotspot_snapshot_worker() -> HotspotSnapshot {
    let mgr = match open_tethering_manager() {
        Ok(m) => m,
        Err((avail, msg)) => {
            return HotspotSnapshot {
                availability: avail,
                available: false,
                status_note: Some(msg),
                ..Default::default()
            };
        }
    };

    let state = mgr
        .TetheringOperationalState()
        .unwrap_or(TetheringOperationalState::Off);
    let is_on = state == TetheringOperationalState::On;
    let busy = state == TetheringOperationalState::InTransition;
    let client_count = mgr.ClientCount().unwrap_or(0);
    let max_clients = mgr.MaxClientCount().unwrap_or(8).max(1);

    let mut clients = Vec::new();
    if is_on {
        if let Ok(raw_clients) = mgr.GetTetheringClients() {
            let n = raw_clients.Size().unwrap_or(0);
            for i in 0..n {
                if let Ok(c) = raw_clients.GetAt(i) {
                    let mac = c
                        .MacAddress()
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    let mut best_name = String::new();
                    let mut ip_addr = None;
                    if let Ok(hosts) = c.HostNames() {
                        let hn = hosts.Size().unwrap_or(0);
                        for j in 0..hn {
                            if let Ok(h) = hosts.GetAt(j) {
                                let text = h
                                    .DisplayName()
                                    .or_else(|_| h.RawName())
                                    .map(|s| s.to_string())
                                    .unwrap_or_default();
                                let trimmed = text.trim();
                                if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown") {
                                    continue;
                                }
                                let looks_like_ip = trimmed.chars().all(|ch| {
                                    ch.is_ascii_hexdigit() || ch == '.' || ch == ':'
                                });
                                if looks_like_ip {
                                    if ip_addr.is_none() {
                                        ip_addr = Some(trimmed.to_string());
                                    }
                                } else if best_name.is_empty() {
                                    best_name = trimmed.to_string();
                                }
                            }
                        }
                    }
                    let display_name = if !best_name.is_empty() {
                        best_name
                    } else if let Some(ref ip) = ip_addr {
                        ip.clone()
                    } else if !mac.is_empty() {
                        mac.clone()
                    } else {
                        String::from("Connected Device")
                    };
                    clients.push(HotspotClient {
                        display_name,
                        mac_address: mac,
                        ip_address: ip_addr,
                    });
                }
            }
        }
    }

    let (ssid, passphrase) = match mgr.GetCurrentAccessPointConfiguration() {
        Ok(cfg) => (
            cfg.Ssid().map(|s| s.to_string()).unwrap_or_default(),
            cfg.Passphrase().map(|s| s.to_string()).unwrap_or_default(),
        ),
        Err(_) => (String::new(), String::new()),
    };

    HotspotSnapshot {
        availability: HotspotAvailability::Available,
        available: true,
        is_on,
        busy,
        client_count: client_count.max(clients.len() as u32),
        max_clients,
        clients,
        ssid,
        passphrase,
        status_note: None,
    }
}

/// Turns Windows Mobile Hotspot ON or OFF cleanly via native WinRT `NetworkOperatorTetheringManager`.
/// Always verifies actual OS state before reporting success.
pub fn set_hotspot_enabled_worker(enable: bool) -> Result<HotspotSnapshot, String> {
    let mgr = open_tethering_manager().map_err(|(_, msg)| msg)?;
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
    let snap = query_hotspot_snapshot_worker();
    if snap.is_on != enable && !snap.busy {
        return Err(String::from("Windows did not confirm Hotspot state change"));
    }
    Ok(snap)
}

/// Updates Windows Mobile Hotspot Network Name (SSID) & Password natively (restarting cleanly if active).
/// Never logs passphrase.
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

    let mgr = open_tethering_manager().map_err(|(_, msg)| msg)?;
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
        thread::sleep(Duration::from_millis(350));
        if let Ok(start_op) = mgr.StartTetheringAsync() {
            let _ = start_op.get();
        }
    }

    let mut snap = query_hotspot_snapshot_worker();
    snap.status_note = Some(String::from("Hotspot credentials saved"));
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_math_handles_leap_years_and_rollovers() {
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(2026));
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(prev_month(2026, 1), (2025, 12));
        assert_eq!(next_month(2026, 12), (2027, 1));
        // Dec 1, 2026 is Tuesday (2)
        assert_eq!(first_weekday_sun0(2026, 12), 2);
    }

    #[test]
    fn desktop_without_battery_reports_clean_no_battery_state() {
        let desktop = BatterySnapshot::default();
        assert!(!desktop.has_battery);
        assert_eq!(desktop.percent, 0);
        assert_eq!(desktop.health_percent(), None);
        assert!(desktop.status_line().contains("No battery"));
    }

    #[test]
    fn battery_health_percent_rejects_zero_or_invalid_values() {
        let mut b = BatterySnapshot {
            has_battery: true,
            designed_capacity_mwh: Some(60_000),
            full_charged_capacity_mwh: Some(54_000),
            ..Default::default()
        };
        assert_eq!(b.health_percent(), Some(90));
        b.designed_capacity_mwh = Some(0);
        assert_eq!(b.health_percent(), None);
    }
}
