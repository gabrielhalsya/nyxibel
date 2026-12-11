use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, GUID};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{CloseHandle, LocalFree, BOOL, HLOCAL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{
    GetSystemPowerStatus, PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    PowerSetActiveScheme, PowerWriteACValueIndex, PowerWriteDCValueIndex, SYSTEM_POWER_STATUS,
};

/// `SUB_VIDEO` `{7516b95f-f776-4464-8c53-06167f40cc99}`
const SUB_VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
/// `VIDEONORMALLEVEL` (Display brightness %) `{aded5e82-b909-4619-9949-f5d71dac0bcb}`
const VIDEONORMALLEVEL: GUID = GUID::from_u128(0xaded5e82_b909_4619_9949_f5d71dac0bcb);
/// `IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS` (`CTL_CODE(FILE_DEVICE_VIDEO=0x23, 0x126, METHOD_BUFFERED=0, FILE_ANY_ACCESS=0)`)
const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;

#[repr(C)]
#[derive(Default)]
struct DisplayBrightness {
    display_policy: u8,
    ac_brightness: u8,
    dc_brightness: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrightnessBackend {
    InternalPanel,
    ExternalDdcCi,
    Unsupported,
}

impl BrightnessBackend {
    pub fn label(self) -> &'static str {
        match self {
            BrightnessBackend::InternalPanel => "Built-in Display",
            BrightnessBackend::ExternalDdcCi => "External Monitor (DDC/CI)",
            BrightnessBackend::Unsupported => "Unavailable",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrightnessSnapshot {
    pub available: bool,
    pub percent: u8,
    pub backend: BrightnessBackend,
}

impl Default for BrightnessSnapshot {
    fn default() -> Self {
        Self {
            available: false,
            percent: 50,
            backend: BrightnessBackend::Unsupported,
        }
    }
}

/// Fast zero-admin hardware brightness read via `\\.\LCD` (`IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS`).
fn read_internal_lcd_ioctl() -> Option<u8> {
    unsafe {
        let handle = CreateFileW(
            w!(r"\\.\LCD"),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?;
        if handle.is_invalid() {
            return None;
        }
        let mut db = DisplayBrightness::default();
        let mut returned = 0u32;
        let ok = DeviceIoControl(
            handle,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            None,
            0,
            Some(&mut db as *mut DisplayBrightness as *mut c_void),
            size_of::<DisplayBrightness>() as u32,
            Some(&mut returned),
            None,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || returned < 3 {
            return None;
        }
        let mut sps = SYSTEM_POWER_STATUS::default();
        let on_ac = GetSystemPowerStatus(&mut sps).is_ok() && sps.ACLineStatus == 1;
        // display_policy bit 1 = AC, bit 2 = DC
        let val = if (db.display_policy & 1) != 0 || on_ac {
            db.ac_brightness
        } else {
            db.dc_brightness
        };
        Some(val.min(100))
    }
}

/// Reads active scheme `SUB_VIDEO / VIDEONORMALLEVEL` brightness (works on Win10 & Win11 laptops, zero admin).
fn read_power_scheme_brightness() -> Option<u8> {
    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active_ptr).0 != 0 || active_ptr.is_null() {
            return None;
        }
        let scheme = *active_ptr;
        let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));

        let mut sps = SYSTEM_POWER_STATUS::default();
        let on_ac = GetSystemPowerStatus(&mut sps).is_ok() && sps.ACLineStatus == 1;
        let mut val = 0u32;
        let ok = if on_ac {
            PowerReadACValueIndex(
                None,
                Some(&scheme),
                Some(&SUB_VIDEO),
                Some(&VIDEONORMALLEVEL),
                &mut val,
            )
            .0 == 0
        } else {
            PowerReadDCValueIndex(
                None,
                Some(&scheme),
                Some(&SUB_VIDEO),
                Some(&VIDEONORMALLEVEL),
                &mut val,
            ) == 0
        };
        if ok && val <= 100 {
            Some(val as u8)
        } else {
            None
        }
    }
}

/// Writes `SUB_VIDEO / VIDEONORMALLEVEL` to active power scheme (works zero-admin on Windows 10 & Windows 11).
fn write_internal_panel_brightness(percent: u8) -> bool {
    let pct = percent.min(100) as u32;
    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active_ptr).0 != 0 || active_ptr.is_null() {
            return false;
        }
        let scheme = *active_ptr;
        let _ = LocalFree(HLOCAL(active_ptr as *mut c_void));

        let r_ac = PowerWriteACValueIndex(
            None,
            &scheme,
            Some(&SUB_VIDEO),
            Some(&VIDEONORMALLEVEL),
            pct,
        );
        let r_dc = PowerWriteDCValueIndex(
            None,
            &scheme,
            Some(&SUB_VIDEO),
            Some(&VIDEONORMALLEVEL),
            pct,
        );
        let r_apply = PowerSetActiveScheme(None, Some(&scheme));
        (r_ac.0 == 0 || r_dc == 0) && r_apply.0 == 0
    }
}

unsafe extern "system" fn collect_monitors_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<HMONITOR>);
    list.push(hmon);
    BOOL(1)
}

fn enum_hmonitors() -> Vec<HMONITOR> {
    let mut list = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(collect_monitors_cb),
            LPARAM(&mut list as *mut Vec<HMONITOR> as isize),
        );
    }
    list
}

/// Reads the first DDC/CI-capable external monitor brightness via `dxva2.dll` (desktop PC support).
fn read_external_ddcci_brightness() -> Option<u8> {
    for hmon in enum_hmonitors() {
        unsafe {
            let mut cnt = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut cnt).is_err() || cnt == 0 {
                continue;
            }
            let mut arr = vec![PHYSICAL_MONITOR::default(); cnt as usize];
            if GetPhysicalMonitorsFromHMONITOR(hmon, &mut arr).is_err() {
                continue;
            }
            let mut found = None;
            for pm in &arr {
                let mut mn = 0u32;
                let mut cur = 0u32;
                let mut mx = 0u32;
                if GetMonitorBrightness(pm.hPhysicalMonitor, &mut mn, &mut cur, &mut mx) != 0
                    && mx > mn
                {
                    let pct = (((cur.saturating_sub(mn)) as f32 / (mx - mn) as f32) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u8;
                    found = Some(pct);
                    break;
                }
            }
            let _ = DestroyPhysicalMonitors(&arr);
            if found.is_some() {
                return found;
            }
        }
    }
    None
}

/// Writes brightness to all DDC/CI-capable external monitors via `dxva2.dll`.
fn write_external_ddcci_brightness(percent: u8) -> bool {
    let pct = percent.min(100) as f32 / 100.0;
    let mut any_ok = false;
    for hmon in enum_hmonitors() {
        unsafe {
            let mut cnt = 0u32;
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut cnt).is_err() || cnt == 0 {
                continue;
            }
            let mut arr = vec![PHYSICAL_MONITOR::default(); cnt as usize];
            if GetPhysicalMonitorsFromHMONITOR(hmon, &mut arr).is_err() {
                continue;
            }
            for pm in &arr {
                let mut mn = 0u32;
                let mut cur = 0u32;
                let mut mx = 0u32;
                if GetMonitorBrightness(pm.hPhysicalMonitor, &mut mn, &mut cur, &mut mx) != 0
                    && mx > mn
                {
                    let target = mn + ((mx - mn) as f32 * pct).round() as u32;
                    if SetMonitorBrightness(pm.hPhysicalMonitor, target.clamp(mn, mx)) != 0 {
                        any_ok = true;
                    }
                }
            }
            let _ = DestroyPhysicalMonitors(&arr);
        }
    }
    any_ok
}

/// Queries live display brightness across internal laptop LCD/eDP and external DDC/CI monitors.
pub fn query_brightness_snapshot() -> BrightnessSnapshot {
    if let Some(pct) = read_internal_lcd_ioctl() {
        return BrightnessSnapshot {
            available: true,
            percent: pct,
            backend: BrightnessBackend::InternalPanel,
        };
    }
    if let Some(pct) = read_external_ddcci_brightness() {
        return BrightnessSnapshot {
            available: true,
            percent: pct,
            backend: BrightnessBackend::ExternalDdcCi,
        };
    }
    // Some Windows 10 laptops block \\.\LCD read for non-admin yet allow power-scheme brightness
    // Only use power-scheme fallback if `\\.\LCD` exists? No, check DDC/CI first; desktops have no internal LCD.
    // To avoid showing a fake slider on desktops without DDC/CI, verify `\\.\LCD` exists OR DDC/CI succeeded.
    if has_internal_lcd_device() {
        if let Some(pct) = read_power_scheme_brightness() {
            return BrightnessSnapshot {
                available: true,
                percent: pct,
                backend: BrightnessBackend::InternalPanel,
            };
        }
    }
    BrightnessSnapshot::default()
}

fn has_internal_lcd_device() -> bool {
    unsafe {
        if let Ok(h) = CreateFileW(
            w!(r"\\.\LCD"),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) {
            if !h.is_invalid() {
                let _ = CloseHandle(h);
                return true;
            }
        }
        false
    }
}

/// Applies screen brightness (`0..=100`) natively on Windows 10 & Windows 11 without admin rights.
pub fn set_screen_brightness(percent: u8, backend: BrightnessBackend) -> bool {
    let clamped = percent.min(100);
    match backend {
        BrightnessBackend::InternalPanel => write_internal_panel_brightness(clamped),
        BrightnessBackend::ExternalDdcCi => write_external_ddcci_brightness(clamped),
        BrightnessBackend::Unsupported => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_brightness_never_succeeds_falsely() {
        assert!(!set_screen_brightness(50, BrightnessBackend::Unsupported));
        let snap = BrightnessSnapshot::default();
        assert!(!snap.available);
        assert_eq!(snap.backend, BrightnessBackend::Unsupported);
    }
}
