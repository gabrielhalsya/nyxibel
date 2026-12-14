#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
#[path = "../config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../installer.rs"]
mod installer;
#[allow(dead_code)]
#[path = "../ui/d2d.rs"]
mod d2d;

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use windows::core::{w, Interface, HRESULT, PCWSTR};
use windows::Win32::Devices::Bluetooth::{
    BluetoothFindFirstRadio, BluetoothFindRadioClose, BLUETOOTH_FIND_RADIO_PARAMS,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_9_1,
    D3D_FEATURE_LEVEL_9_2, D3D_FEATURE_LEVEL_9_3,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetColorizationColor, DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, DeleteObject, EndPaint, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::NetworkManagement::WiFi::{
    WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetCursor, SetWindowLongPtrW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, HICON, ICONINFO, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOWNORMAL, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETICON, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use d2d::{ColorF, D2dContext, PaintCanvas, PaintResources};

const PAYLOAD_EXE: &[u8] = include_bytes!("../../target/release/nyxibel.exe");

const SETUP_CLASS_NAME: PCWSTR = w!("NyxibelFluentSetupWnd");
const WM_SETUP_DONE: u32 = WM_APP + 21;
const HR_D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000Cu32 as i32);

const LOGICAL_W: f32 = 560.0;
const LOGICAL_H: f32 = 478.0;

const POLICY_LINES: &[(&str, bool)] = &[
    ("PRIVACY & SECURITY POLICY", true),
    ("1. 100% Offline & Zero Telemetry", true),
    ("   Nyxibel runs strictly locally on your PC. It never collects analytics,", false),
    ("   crash logs, usage metrics, or personal data, and makes zero network", false),
    ("   calls to external servers.", false),
    ("", false),
    ("2. Zero Credential Storage or Logging", true),
    ("   Wi-Fi and Mobile Hotspot passwords entered in Nyxibel are passed", false),
    ("   directly to official Windows networking APIs (wlanapi.dll / WinRT)", false),
    ("   and are NEVER written to settings.ini, logs, or plaintext files.", false),
    ("", false),
    ("3. User-Level Install & Windows Permissions", true),
    ("   Installs only inside %LOCALAPPDATA%\\Programs\\Nyxibel and HKCU.", false),
    ("   No Administrator privileges, no UAC prompt, no kernel drivers, no", false),
    ("   background Windows services, and no cmd.exe scripts are used.", false),
    ("   Local OS APIs accessed: WASAPI Audio, Native Wi-Fi/Hotspot/BT,", false),
    ("   Power/Battery Status, and Display Brightness (LCD / DDC-CI).", false),
    ("", false),
    ("MIT OPEN-SOURCE SOFTWARE LICENSE", true),
    ("Copyright (c) 2026 Gabriel", false),
    ("Permission is hereby granted, free of charge, to any person obtaining", false),
    ("a copy of this software and associated documentation files (the", false),
    ("\"Software\"), to deal in the Software without restriction, including", false),
    ("without limitation the rights to use, copy, modify, merge, publish,", false),
    ("distribute, sublicense, and/or sell copies of the Software, subject", false),
    ("to including this copyright and permission notice in all copies.", false),
    ("", false),
    ("THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND,", false),
    ("EXPRESS OR IMPLIED, INCLUDING MERCHANTABILITY OR FITNESS FOR A", false),
    ("PARTICULAR PURPOSE. IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR ANY", false),
    ("CLAIM, DAMAGES, OR OTHER LIABILITY ARISING FROM THE SOFTWARE.", false),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckSeverity {
    Pass,
    Info,
    Fail,
}

#[derive(Clone)]
struct CompatCheckItem {
    title: String,
    detail: String,
    severity: CheckSeverity,
}

#[derive(Clone)]
struct SystemCompatReport {
    checks: Vec<CompatCheckItem>,
    can_install: bool,
    summary_line: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardPage {
    Compatibility,
    Policy,
    Options,
    Progress,
}

impl WizardPage {
    fn index(self) -> usize {
        match self {
            WizardPage::Compatibility => 0,
            WizardPage::Policy => 1,
            WizardPage::Options => 2,
            WizardPage::Progress => 3,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SetupPhase {
    Ready,
    Busy,
    Installed,
    Uninstalled,
    Error,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SetupAction {
    Back,
    Next,
    ToggleAcceptPolicy,
    ScrollPolicyUp,
    ScrollPolicyDown,
    ToggleStartMenu,
    ToggleDesktopShortcut,
    ToggleAutostart,
    ToggleLaunchAfter,
    InstallOrFinish,
    Uninstall,
    Close,
}

#[derive(Clone, Copy)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

enum WorkerDone {
    Installed(Result<PathBuf, String>),
    Uninstalled(Result<(), String>),
}

struct SetupViewState {
    accent: ColorF,
    accent_rgb: (u8, u8, u8),
    already_installed: bool,
    installed_ver: Option<String>,
    install_path_display: String,
    compat: SystemCompatReport,
    page: WizardPage,
    policy_accepted: bool,
    policy_scroll: usize,
    opt_start_menu: bool,
    opt_desktop: bool,
    opt_autostart: bool,
    opt_launch_after: bool,
    phase: SetupPhase,
    status_text: String,
    mouse_logical: Option<(f32, f32)>,
}

struct SetupApp {
    hwnd: HWND,
    scale: f32,
    ctx: D2dContext,
    rt: Option<(ID2D1HwndRenderTarget, PaintResources)>,
    icon: HICON,
    view: SetupViewState,
    hits: Vec<(RectF, SetupAction)>,
    policy_box_rect: Option<RectF>,
    tx: Sender<WorkerDone>,
    rx: Receiver<WorkerDone>,
}

impl SetupApp {
    fn new(hwnd: HWND, scale: f32) -> Result<Self, String> {
        let ctx = D2dContext::new()?;
        let accent_rgb = read_win11_accent_rgb().unwrap_or((96, 205, 255));
        let accent = ColorF::from_rgba8(accent_rgb.0, accent_rgb.1, accent_rgb.2, 255);

        let already_installed = installer::is_installed();
        let installed_ver = installer::installed_version();
        let install_path_display = installer::install_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| String::from(r"%LOCALAPPDATA%\Programs\Nyxibel"));

        let compat = probe_system_compatibility(&install_path_display);

        let opt_autostart = if already_installed {
            config::is_autostart_enabled()
        } else {
            true
        };

        let status_text = if !compat.can_install {
            String::from("This PC does not meet the minimum requirements for Nyxibel.")
        } else if already_installed {
            String::from("Existing Nyxibel installation detected. Proceed to update or uninstall.")
        } else {
            String::from("Ready for user-level Windows 10/11 setup (zero admin rights required).")
        };

        let (tx, rx) = channel();
        let icon = unsafe { create_setup_icon(accent_rgb) };

        let mut app = Self {
            hwnd,
            scale,
            ctx,
            rt: None,
            icon,
            view: SetupViewState {
                accent,
                accent_rgb,
                already_installed,
                installed_ver,
                install_path_display,
                compat,
                page: WizardPage::Compatibility,
                policy_accepted: false,
                policy_scroll: 0,
                opt_start_menu: true,
                opt_desktop: false,
                opt_autostart,
                opt_launch_after: true,
                phase: SetupPhase::Ready,
                status_text,
                mouse_logical: None,
            },
            hits: Vec::new(),
            policy_box_rect: None,
            tx,
            rx,
        };
        if !hwnd.0.is_null() {
            app.ensure_render_target();
        }
        Ok(app)
    }

    fn ensure_render_target(&mut self) {
        if self.rt.is_some() || self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            let mut crc = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut crc);
            let cw = (crc.right - crc.left).max(1) as u32;
            let ch = (crc.bottom - crc.top).max(1) as u32;
            let dpi = 96.0 * self.scale;

            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi,
                dpiY: dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: D2D_SIZE_U {
                    width: cw,
                    height: ch,
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };

            if let Ok(hwnd_rt) = self
                .ctx
                .d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
            {
                hwnd_rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                hwnd_rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
                if let Ok(base) = hwnd_rt.cast::<ID2D1RenderTarget>() {
                    if let Ok(res) = PaintResources::new(&base, &self.ctx.d2d_factory) {
                        self.rt = Some((hwnd_rt, res));
                    }
                }
            }
        }
    }

    fn invalidate(&self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    fn paint_hwnd(&mut self) {
        self.ensure_render_target();
        let Some((hwnd_rt, res)) = self.rt.take() else {
            return;
        };

        let mut recreate = false;
        unsafe {
            hwnd_rt.BeginDraw();
            if let Ok(base) = hwnd_rt.cast::<ID2D1RenderTarget>() {
                let (hits, pbox) = render_setup_scene(&self.view, &mut self.ctx, &base, &res);
                self.hits = hits;
                self.policy_box_rect = pbox;
            }
            if let Err(e) = hwnd_rt.EndDraw(None, None) {
                if e.code() == HR_D2DERR_RECREATE_TARGET {
                    recreate = true;
                }
            }
        }
        if !recreate {
            self.rt = Some((hwnd_rt, res));
        }
    }

    fn save_preview_png(&mut self, out_path: &Path) {
        let view = &self.view;
        let scale = self.scale;
        let _ = d2d::render_png_with_wic(
            &mut self.ctx,
            LOGICAL_W,
            LOGICAL_H,
            scale,
            out_path,
            |ctx, rt, res| {
                let _ = render_setup_scene(view, ctx, rt, res);
            },
        );
    }

    fn save_all_wizard_previews(&mut self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        self.view.page = WizardPage::Compatibility;
        self.save_preview_png(&dir.join("v6_setup_step1_compat.png"));

        self.view.page = WizardPage::Policy;
        self.view.policy_accepted = true;
        self.save_preview_png(&dir.join("v6_setup_step2_policy.png"));

        self.view.page = WizardPage::Options;
        self.save_preview_png(&dir.join("v6_setup_step3_options.png"));

        self.view.page = WizardPage::Progress;
        self.view.phase = SetupPhase::Installed;
        self.view.status_text = String::from("Installed cleanly! Nyxibel Control Center is now running.");
        self.save_preview_png(&dir.join("v6_setup_step4_done.png"));
    }

    fn hit_at(&self, lx: f32, ly: f32) -> Option<SetupAction> {
        for (rect, act) in self.hits.iter().rev() {
            if rect.contains(lx, ly) {
                return Some(*act);
            }
        }
        None
    }

    fn on_wheel(&mut self, delta: i16) {
        if self.view.page != WizardPage::Policy {
            return;
        }
        let max_scroll = POLICY_LINES.len().saturating_sub(12);
        if delta < 0 {
            self.view.policy_scroll = (self.view.policy_scroll + 2).min(max_scroll);
        } else {
            self.view.policy_scroll = self.view.policy_scroll.saturating_sub(2);
        }
        self.invalidate();
    }

    fn on_click(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.scale;
        let ly = py as f32 / self.scale;
        let Some(action) = self.hit_at(lx, ly) else {
            return;
        };

        let max_scroll = POLICY_LINES.len().saturating_sub(12);
        match action {
            SetupAction::Back => {
                self.view.page = match self.view.page {
                    WizardPage::Policy => WizardPage::Compatibility,
                    WizardPage::Options => WizardPage::Policy,
                    WizardPage::Progress if self.view.phase == SetupPhase::Error => {
                        self.view.phase = SetupPhase::Ready;
                        WizardPage::Options
                    }
                    other => other,
                };
                self.invalidate();
            }
            SetupAction::Next => {
                match self.view.page {
                    WizardPage::Compatibility if self.view.compat.can_install => {
                        self.view.page = WizardPage::Policy;
                    }
                    WizardPage::Policy if self.view.policy_accepted => {
                        self.view.page = WizardPage::Options;
                    }
                    _ => {}
                }
                self.invalidate();
            }
            SetupAction::ToggleAcceptPolicy => {
                self.view.policy_accepted = !self.view.policy_accepted;
                self.invalidate();
            }
            SetupAction::ScrollPolicyUp => {
                self.view.policy_scroll = self.view.policy_scroll.saturating_sub(3);
                self.invalidate();
            }
            SetupAction::ScrollPolicyDown => {
                self.view.policy_scroll = (self.view.policy_scroll + 3).min(max_scroll);
                self.invalidate();
            }
            SetupAction::ToggleStartMenu => {
                self.view.opt_start_menu = !self.view.opt_start_menu;
                self.invalidate();
            }
            SetupAction::ToggleDesktopShortcut => {
                self.view.opt_desktop = !self.view.opt_desktop;
                self.invalidate();
            }
            SetupAction::ToggleAutostart => {
                self.view.opt_autostart = !self.view.opt_autostart;
                self.invalidate();
            }
            SetupAction::ToggleLaunchAfter => {
                self.view.opt_launch_after = !self.view.opt_launch_after;
                self.invalidate();
            }
            SetupAction::Close => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            SetupAction::InstallOrFinish => {
                if matches!(self.view.phase, SetupPhase::Installed | SetupPhase::Uninstalled) {
                    unsafe {
                        let _ = DestroyWindow(self.hwnd);
                    }
                    return;
                }
                if !self.view.compat.can_install || !self.view.policy_accepted {
                    return;
                }
                self.view.page = WizardPage::Progress;
                self.view.phase = SetupPhase::Busy;
                self.view.status_text = String::from("Installing Nyxibel to LocalAppData...");
                self.invalidate();

                let sm = self.view.opt_start_menu;
                let desk = self.view.opt_desktop;
                let auto = self.view.opt_autostart;
                let launch = self.view.opt_launch_after;
                let tx = self.tx.clone();
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    let res = installer::install_payload_bytes(PAYLOAD_EXE, sm, desk, auto, launch);
                    unsafe { CoUninitialize() };
                    let _ = tx.send(WorkerDone::Installed(res));
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut c_void),
                            WM_SETUP_DONE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
            }
            SetupAction::Uninstall => {
                self.view.page = WizardPage::Progress;
                self.view.phase = SetupPhase::Busy;
                self.view.status_text = String::from("Removing Nyxibel files, shortcuts & registry entries...");
                self.invalidate();

                let tx = self.tx.clone();
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    let res = installer::uninstall_user_level();
                    let _ = tx.send(WorkerDone::Uninstalled(res));
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut c_void),
                            WM_SETUP_DONE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                });
            }
        }
    }

    fn on_worker_done(&mut self) {
        while let Ok(evt) = self.rx.try_recv() {
            match evt {
                WorkerDone::Installed(Ok(_)) => {
                    self.view.already_installed = true;
                    self.view.installed_ver = Some(String::from(env!("CARGO_PKG_VERSION")));
                    self.view.phase = SetupPhase::Installed;
                    self.view.status_text = if self.view.opt_launch_after {
                        String::from("Installed cleanly! Nyxibel Control Center is now running.")
                    } else {
                        String::from("Installed cleanly! Launch from Start Menu -> Nyxibel.")
                    };
                }
                WorkerDone::Installed(Err(e)) => {
                    self.view.phase = SetupPhase::Error;
                    self.view.status_text = format!("Install failed: {}", e);
                }
                WorkerDone::Uninstalled(Ok(())) => {
                    self.view.already_installed = false;
                    self.view.installed_ver = None;
                    self.view.phase = SetupPhase::Uninstalled;
                    self.view.status_text = String::from("Nyxibel has been uninstalled cleanly.");
                }
                WorkerDone::Uninstalled(Err(e)) => {
                    self.view.phase = SetupPhase::Error;
                    self.view.status_text = format!("Uninstall failed: {}", e);
                }
            }
        }
        self.invalidate();
    }
}

impl Drop for SetupApp {
    fn drop(&mut self) {
        if !self.icon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

/// Performs live, read-only Windows 10 & Windows 11 system compatibility & capability probes.
fn probe_system_compatibility(install_path: &str) -> SystemCompatReport {
    let mut checks = Vec::new();
    let mut can_install = true;

    // 1. OS Version & Build (real registry read — immune to legacy manifest shim!)
    let (build, disp_ver) = read_windows_build_and_version();
    let (os_detail, os_sev) = if build >= 22000 {
        (
            format!("Windows 11 {} (Build {}) — Fully supported", disp_ver, build),
            CheckSeverity::Pass,
        )
    } else if build >= 19044 {
        (
            format!("Windows 10 {} (Build {}) — Fully supported", disp_ver, build),
            CheckSeverity::Pass,
        )
    } else if build >= 17763 {
        (
            format!(
                "Windows 10 (Build {}) — Ready (5-Band EQ needs Win10 21H2+)",
                build
            ),
            CheckSeverity::Info,
        )
    } else if build > 0 {
        can_install = false;
        (
            format!("Windows Build {} unsupported (requires Windows 10 1809+)", build),
            CheckSeverity::Fail,
        )
    } else {
        (
            String::from("Windows 10 / 11 detected"),
            CheckSeverity::Info,
        )
    };
    checks.push(CompatCheckItem {
        title: String::from("Operating System & Architecture (x64)"),
        detail: os_detail,
        severity: os_sev,
    });

    // 2. Native GPU / Fallback Graphics Probe (D3D11 HW -> WARP -> WIC)
    let (gpu_detail, gpu_sev) = probe_graphics_tier();
    checks.push(CompatCheckItem {
        title: String::from("Graphics Engine (Direct2D / DirectComposition)"),
        detail: gpu_detail,
        severity: gpu_sev,
    });

    // 3. Disk Space & Zero-Admin User Permissions
    let free_mb = query_free_space_mb(install_path);
    let (disk_detail, disk_sev) = match free_mb {
        Some(mb) if mb >= 20 => {
            let gb = mb as f64 / 1024.0;
            (
                format!("{:.1} GB free (~2 MB needed) · Current User (no Admin/UAC)", gb),
                CheckSeverity::Pass,
            )
        }
        Some(mb) => {
            can_install = false;
            (
                format!("Only {} MB free — at least 20 MB recommended", mb),
                CheckSeverity::Fail,
            )
        }
        None => (
            String::from("Current User folder writable (~2 MB needed, zero Admin)"),
            CheckSeverity::Pass,
        ),
    };
    checks.push(CompatCheckItem {
        title: String::from("Storage & Permissions (No Admin Required)"),
        detail: disk_detail,
        severity: disk_sev,
    });

    // 4. Live Optional Hardware Capability Detection (Desktops & Laptops adapt automatically)
    let has_wifi = probe_has_wifi_adapter();
    let has_bt = probe_has_bt_radio();
    let has_bat = probe_has_battery();
    let has_lcd = probe_has_internal_lcd();
    let mut caps = Vec::new();
    caps.push(if build >= 19044 || build == 0 {
        "Audio+EQ"
    } else {
        "Audio Mixer"
    });
    if has_wifi {
        caps.push("Wi-Fi");
    }
    if has_bt {
        caps.push("Bluetooth");
    }
    if has_bat {
        caps.push("Battery");
    }
    if has_lcd {
        caps.push("Brightness");
    }
    let hw_detail = if caps.len() >= 2 {
        let mut s = format!("Detected: {}", caps.join(" · "));
        if build >= 26100 && has_wifi {
            s.push_str("  (Win11 scan: Location)");
        }
        s
    } else {
        String::from("Desktop mode — adapts cleanly for missing battery/wireless hardware")
    };
    checks.push(CompatCheckItem {
        title: String::from("Hardware & Feature Readiness"),
        detail: hw_detail,
        severity: CheckSeverity::Pass,
    });

    // 5. Runtime Dependencies Needed
    checks.push(CompatCheckItem {
        title: String::from("Required Runtimes & Dependencies"),
        detail: String::from("None — self-contained native binary (no .NET, WebView2, or VC++)"),
        severity: CheckSeverity::Pass,
    });

    let summary_line = if can_install {
        String::from("All system compatibility checks passed. Click Next to review Policy & License.")
    } else {
        String::from("One or more minimum requirements failed. Setup cannot continue on this PC.")
    };

    SystemCompatReport {
        checks,
        can_install,
        summary_line,
    }
}

fn read_windows_build_and_version() -> (u32, String) {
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
            return (0, String::new());
        }
        let build = read_reg_sz(hkey, w!("CurrentBuildNumber"))
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let disp = read_reg_sz(hkey, w!("DisplayVersion"))
            .or_else(|| read_reg_sz(hkey, w!("ReleaseId")))
            .unwrap_or_default();
        let _ = RegCloseKey(hkey);
        (build, disp)
    }
}

unsafe fn read_reg_sz(hkey: HKEY, name: PCWSTR) -> Option<String> {
    let mut ty = REG_VALUE_TYPE::default();
    let mut buf = [0u16; 64];
    let mut bytes = (buf.len() * 2) as u32;
    if RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr() as *mut u8),
        Some(&mut bytes),
    )
    .is_err()
    {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn probe_graphics_tier() -> (String, CheckSeverity) {
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_9_3,
        D3D_FEATURE_LEVEL_9_2,
        D3D_FEATURE_LEVEL_9_1,
    ];
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED;
    unsafe {
        let mut dev: Option<ID3D11Device> = None;
        if D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )
        .is_ok()
            && dev.is_some()
        {
            return (
                String::from("Tier 1 Hardware GPU (Direct3D 11 + DirectComposition)"),
                CheckSeverity::Pass,
            );
        }
        if D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            None,
            flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            None,
        )
        .is_ok()
            && dev.is_some()
        {
            return (
                String::from("Tier 2 WARP SIMD Fallback (Entry-level / VM supported)"),
                CheckSeverity::Pass,
            );
        }
    }
    (
        String::from("Tier 3 WIC Software Layered Mode (Safe Mode compatible)"),
        CheckSeverity::Info,
    )
}

fn query_free_space_mb(path_str: &str) -> Option<u64> {
    let probe_dir = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| path_str.to_string());
    let wide: Vec<u16> = probe_dir.encode_utf16().chain(std::iter::once(0)).collect();
    let mut free_avail = 0u64;
    unsafe {
        if GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free_avail), None, None).is_ok() {
            return Some(free_avail / (1024 * 1024));
        }
    }
    None
}

fn probe_has_wifi_adapter() -> bool {
    unsafe {
        let mut ver = 0u32;
        let mut h = HANDLE::default();
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return false;
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let ok = WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null();
        let has = if ok {
            let n = (*list).dwNumberOfItems;
            WlanFreeMemory(list as *const c_void);
            n > 0
        } else {
            false
        };
        let _ = WlanCloseHandle(h, None);
        has
    }
}

fn probe_has_bt_radio() -> bool {
    unsafe {
        let params = BLUETOOTH_FIND_RADIO_PARAMS {
            dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
        };
        let mut hr = HANDLE::default();
        if let Ok(hf) = BluetoothFindFirstRadio(&params, &mut hr) {
            if !hr.is_invalid() {
                let _ = CloseHandle(hr);
            }
            let _ = BluetoothFindRadioClose(hf);
            return true;
        }
        false
    }
}

fn probe_has_battery() -> bool {
    unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        GetSystemPowerStatus(&mut sps).is_ok()
            && (sps.BatteryFlag & 128) == 0
            && sps.BatteryLifePercent <= 100
    }
}

fn probe_has_internal_lcd() -> bool {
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

fn render_setup_scene(
    view: &SetupViewState,
    ctx: &mut D2dContext,
    rt: &ID2D1RenderTarget,
    res: &PaintResources,
) -> (Vec<(RectF, SetupAction)>, Option<RectF>) {
    let mut hits = Vec::new();
    let mut policy_box_out = None;
    let mut canvas = PaintCanvas::new(ctx, rt, res);

    let bg = ColorF::from_rgba8(24, 24, 27, 255);
    let card = ColorF::from_rgba8(34, 34, 38, 255);
    let card_dark = ColorF::from_rgba8(20, 20, 23, 255);
    let card_border = ColorF::from_rgba8(54, 54, 60, 255);
    let subtle_btn = ColorF::from_rgba8(44, 44, 50, 255);
    let subtle_hover = ColorF::from_rgba8(58, 58, 66, 255);
    let danger_bg = ColorF::from_rgba8(64, 32, 34, 255);
    let danger_hover = ColorF::from_rgba8(86, 40, 42, 255);
    let divider = ColorF::from_rgba8(255, 255, 255, 18);

    canvas.clear(bg);

    let pad = 22.0;
    let inner_w = LOGICAL_W - pad * 2.0;

    // 1. Header
    canvas.fill_rrect(pad, 16.0, 40.0, 40.0, 10.0, card);
    canvas.stroke_rrect(pad + 0.5, 16.5, 39.0, 39.0, 10.0, 1.0, card_border);
    canvas.fill_rrect(pad + 11.0, 31.0, 4.0, 12.0, 2.0, view.accent);
    canvas.fill_rrect(pad + 18.0, 25.0, 4.0, 22.0, 2.0, view.accent);
    canvas.fill_rrect(pad + 25.0, 29.0, 4.0, 16.0, 2.0, view.accent);

    canvas.draw_text("Nyxibel Setup", pad + 52.0, 16.0, 17.5, true, (246, 246, 248), 1.0);
    let sub = format!(
        "v{}  ·  Apple-Style Notch Control Center (Windows 10 & 11)",
        env!("CARGO_PKG_VERSION")
    );
    canvas.draw_text(&sub, pad + 52.0, 40.0, 11.0, false, (164, 166, 174), 1.0);

    if view.already_installed {
        let badge_txt = match &view.installed_ver {
            Some(v) => format!("Installed v{}", v),
            None => String::from("Installed"),
        };
        let bw = canvas.measure_text(&badge_txt, 10.0, true) + 16.0;
        let bx = LOGICAL_W - pad - bw;
        canvas.fill_rrect(bx, 18.0, bw, 22.0, 6.0, ColorF::from_rgba8(38, 52, 44, 255));
        canvas.draw_text(&badge_txt, bx + 8.0, 22.0, 10.0, true, (118, 218, 146), 1.0);
    }

    // 2. 4-Step Wizard Breadcrumb Strip
    let steps = ["1. Compatibility", "2. Policy & License", "3. Options & List", "4. Install"];
    let step_y = 68.0;
    let step_w = inner_w / 4.0;
    let cur_idx = view.page.index();
    for (i, label) in steps.iter().enumerate() {
        let sx = pad + i as f32 * step_w;
        let is_cur = i == cur_idx;
        let is_done = i < cur_idx || view.phase == SetupPhase::Installed;
        let col = if is_cur {
            view.accent_rgb
        } else if is_done {
            (118, 218, 146)
        } else {
            (112, 114, 122)
        };
        canvas.draw_text(label, sx + 2.0, step_y, 10.6, is_cur, col, 1.0);
        let bar_col = if is_cur {
            view.accent
        } else if is_done {
            ColorF::from_rgba8(110, 212, 138, 220)
        } else {
            ColorF::from_rgba8(52, 52, 58, 255)
        };
        canvas.fill_rrect(sx, step_y + 19.0, step_w - 6.0, 2.5, 1.25, bar_col);
    }

    canvas.fill_rrect(0.0, 98.0, LOGICAL_W, 1.0, 0.0, divider);

    // 3. Page Content Area (y = 110 .. 408)
    let content_y = 110.0;
    match view.page {
        WizardPage::Compatibility => {
            canvas.draw_text(
                "System Compatibility & Requirements Check",
                pad,
                content_y,
                12.6,
                true,
                (242, 242, 246),
                1.0,
            );
            let mut ry = content_y + 24.0;
            for item in &view.compat.checks {
                let rh = 46.0;
                canvas.fill_rrect(pad, ry, inner_w, rh, 8.0, card);
                canvas.stroke_rrect(pad + 0.5, ry + 0.5, inner_w - 1.0, rh - 1.0, 8.0, 1.0, card_border);

                let (badge, bg_c, txt_c) = match item.severity {
                    CheckSeverity::Pass => (
                        "PASS",
                        ColorF::from_rgba8(34, 58, 42, 255),
                        (118, 218, 146),
                    ),
                    CheckSeverity::Info => (
                        "INFO",
                        ColorF::from_rgba8(62, 52, 32, 255),
                        (242, 198, 104),
                    ),
                    CheckSeverity::Fail => (
                        "FAIL",
                        ColorF::from_rgba8(74, 34, 36, 255),
                        (255, 118, 118),
                    ),
                };
                canvas.fill_rrect(pad + 10.0, ry + 13.0, 42.0, 20.0, 5.0, bg_c);
                let bw = canvas.measure_text(badge, 9.4, true);
                canvas.draw_text(badge, pad + 10.0 + (42.0 - bw) * 0.5, ry + 16.5, 9.4, true, txt_c, 1.0);

                canvas.draw_text(&item.title, pad + 62.0, ry + 7.5, 11.2, true, (240, 240, 244), 1.0);
                canvas.draw_text(
                    &truncate_end(&item.detail, 76),
                    pad + 62.0,
                    ry + 24.5,
                    10.2,
                    false,
                    (172, 174, 182),
                    1.0,
                );
                ry += rh + 7.0;
            }
            canvas.draw_text(
                &truncate_end(&view.compat.summary_line, 88),
                pad,
                396.0,
                10.4,
                false,
                if view.compat.can_install {
                    (118, 218, 146)
                } else {
                    (255, 118, 118)
                },
                1.0,
            );
        }

        WizardPage::Policy => {
            canvas.draw_text(
                "Privacy Policy & Open-Source License (MIT)",
                pad,
                content_y,
                12.6,
                true,
                (242, 242, 246),
                1.0,
            );

            let pbox = RectF::new(pad, content_y + 24.0, inner_w, 224.0);
            policy_box_out = Some(pbox);
            canvas.fill_rrect(pbox.x, pbox.y, pbox.w, pbox.h, 8.0, card_dark);
            canvas.stroke_rrect(pbox.x + 0.5, pbox.y + 0.5, pbox.w - 1.0, pbox.h - 1.0, 8.0, 1.0, card_border);

            let vis_lines = 12usize;
            let max_scroll = POLICY_LINES.len().saturating_sub(vis_lines);
            let start = view.policy_scroll.min(max_scroll);
            for (i, (line, bold)) in POLICY_LINES.iter().skip(start).take(vis_lines).enumerate() {
                if !line.is_empty() {
                    let ly = pbox.y + 10.0 + i as f32 * 17.0;
                    canvas.draw_text(
                        line,
                        pbox.x + 12.0,
                        ly,
                        if *bold { 10.6 } else { 10.1 },
                        *bold,
                        if *bold { (242, 242, 246) } else { (186, 188, 196) },
                        1.0,
                    );
                }
            }

            // Scrollbar track & thumb + subtle Up/Down buttons
            let sb_x = pbox.x + pbox.w - 10.0;
            let sb_y = pbox.y + 10.0;
            let sb_h = pbox.h - 20.0;
            canvas.fill_rrect(sb_x, sb_y, 4.0, sb_h, 2.0, ColorF::from_rgba8(44, 44, 50, 255));
            if max_scroll > 0 {
                let thumb_h = (sb_h * (vis_lines as f32 / POLICY_LINES.len() as f32)).max(24.0);
                let frac = start as f32 / max_scroll as f32;
                let ty = sb_y + (sb_h - thumb_h) * frac;
                canvas.fill_rrect(sb_x, ty, 4.0, thumb_h, 2.0, view.accent.with_alpha(0.75));
            }

            let scroll_up = RectF::new(pbox.x + pbox.w - 94.0, pbox.y + pbox.h + 6.0, 42.0, 20.0);
            let scroll_dn = RectF::new(pbox.x + pbox.w - 46.0, pbox.y + pbox.h + 6.0, 46.0, 20.0);
            for (r, lbl, act) in [
                (scroll_up, "Up", SetupAction::ScrollPolicyUp),
                (scroll_dn, "Down", SetupAction::ScrollPolicyDown),
            ] {
                let h = is_hovered(&r, view.mouse_logical);
                canvas.fill_rrect(r.x, r.y, r.w, r.h, 5.0, if h { subtle_hover } else { subtle_btn });
                let lw = canvas.measure_text(lbl, 9.6, false);
                canvas.draw_text(lbl, r.x + (r.w - lw) * 0.5, r.y + 3.2, 9.6, false, (210, 212, 220), 1.0);
                hits.push((r, act));
            }
            canvas.draw_text(
                "Scroll with mouse wheel or Up/Down to read full license & privacy terms.",
                pad,
                pbox.y + pbox.h + 8.5,
                9.6,
                false,
                (136, 138, 146),
                1.0,
            );

            // Acceptance Checkbox
            let chk_row = RectF::new(pad, 386.0, inner_w, 28.0);
            draw_checkbox_row(
                &mut canvas,
                view,
                &chk_row,
                view.policy_accepted,
                false,
                "I have read and accept the Privacy Policy & MIT Open-Source License",
                card,
            );
            hits.push((chk_row, SetupAction::ToggleAcceptPolicy));
        }

        WizardPage::Options => {
            canvas.draw_text(
                "What Will Be Installed & Setup Options",
                pad,
                content_y,
                12.6,
                true,
                (242, 242, 246),
                1.0,
            );

            // Exact List of Installed Components & Destination Card
            let list_card_y = content_y + 24.0;
            let list_card_h = 128.0;
            canvas.fill_rrect(pad, list_card_y, inner_w, list_card_h, 8.0, card);
            canvas.stroke_rrect(
                pad + 0.5,
                list_card_y + 0.5,
                inner_w - 1.0,
                list_card_h - 1.0,
                8.0,
                1.0,
                card_border,
            );
            let rows = [
                (
                    "Application:",
                    truncate_middle(&format!("{}\\nyxibel.exe (~900 KB)", view.install_path_display), 58),
                ),
                (
                    "Settings:",
                    String::from("%LOCALAPPDATA%\\Nyxibel\\settings.ini (no passwords stored)"),
                ),
                (
                    "Uninstall:",
                    String::from("Registered in Windows Settings -> Apps -> Installed Apps (HKCU)"),
                ),
                (
                    "User PATH:",
                    String::from("Adds user install folder to HKCU\\Environment PATH"),
                ),
                (
                    "Needed:",
                    String::from("Zero extra runtimes · Zero Admin/UAC · Zero system file changes"),
                ),
            ];
            for (i, (k, v)) in rows.iter().enumerate() {
                let ry = list_card_y + 10.0 + i as f32 * 22.0;
                canvas.draw_text(k, pad + 12.0, ry, 10.4, true, (166, 168, 178), 1.0);
                canvas.draw_text(v, pad + 92.0, ry, 10.4, false, (234, 236, 242), 1.0);
            }

            // 4 Interactive Checkboxes
            let opts = [
                (
                    view.opt_start_menu,
                    "Create Start Menu shortcut (Start -> Nyxibel)",
                    SetupAction::ToggleStartMenu,
                ),
                (
                    view.opt_desktop,
                    "Create Desktop shortcut",
                    SetupAction::ToggleDesktopShortcut,
                ),
                (
                    view.opt_autostart,
                    "Launch automatically when Windows starts (Current User)",
                    SetupAction::ToggleAutostart,
                ),
                (
                    view.opt_launch_after,
                    "Launch Nyxibel Control Center after setup finishes",
                    SetupAction::ToggleLaunchAfter,
                ),
            ];
            for (i, (checked, label, act)) in opts.iter().enumerate() {
                let cy = list_card_y + list_card_h + 14.0 + i as f32 * 32.0;
                let row = RectF::new(pad, cy, inner_w, 26.0);
                draw_checkbox_row(&mut canvas, view, &row, *checked, false, label, card);
                hits.push((row, *act));
            }
        }

        WizardPage::Progress => {
            let heading = match view.phase {
                SetupPhase::Busy => "Applying Changes...",
                SetupPhase::Installed => "Nyxibel Setup Complete",
                SetupPhase::Uninstalled => "Nyxibel Uninstalled",
                SetupPhase::Error => "Setup Encountered an Error",
                SetupPhase::Ready => "Ready to Install",
            };
            canvas.draw_text(heading, pad, content_y, 13.5, true, (246, 246, 248), 1.0);

            let status_col = match view.phase {
                SetupPhase::Installed => (118, 218, 146),
                SetupPhase::Error => (255, 118, 118),
                _ => (182, 184, 192),
            };
            canvas.draw_text(
                &truncate_end(&view.status_text, 72),
                pad,
                content_y + 24.0,
                11.0,
                false,
                status_col,
                1.0,
            );

            // Progress bar
            let bar_y = content_y + 50.0;
            canvas.fill_rrect(pad, bar_y, inner_w, 5.0, 2.5, ColorF::from_rgba8(50, 50, 56, 255));
            let frac = match view.phase {
                SetupPhase::Ready => 0.0,
                SetupPhase::Busy => 0.58,
                SetupPhase::Installed | SetupPhase::Uninstalled | SetupPhase::Error => 1.0,
            };
            if frac > 0.0 {
                let col = if view.phase == SetupPhase::Error {
                    ColorF::from_rgba8(236, 95, 95, 255)
                } else if view.phase == SetupPhase::Installed {
                    ColorF::from_rgba8(110, 212, 138, 255)
                } else {
                    view.accent
                };
                canvas.fill_rrect(pad, bar_y, inner_w * frac, 5.0, 2.5, col);
            }

            // Summary / Quick Tips Card
            let info_y = bar_y + 22.0;
            let info_h = 198.0;
            canvas.fill_rrect(pad, info_y, inner_w, info_h, 9.0, card);
            canvas.stroke_rrect(pad + 0.5, info_y + 0.5, inner_w - 1.0, info_h - 1.0, 9.0, 1.0, card_border);

            let tips = if view.phase == SetupPhase::Uninstalled {
                vec![
                    ("Uninstall Summary", true),
                    ("• Removed nyxibel.exe and install directory.", false),
                    ("• Removed Start Menu & Desktop shortcuts.", false),
                    ("• Removed Startup (HKCU\\Run) & Installed Apps registry entries.", false),
                    ("• Removed Nyxibel entry from user PATH.", false),
                ]
            } else {
                vec![
                    ("Quick Controls Guide (Windows 10 & 11)", true),
                    ("• Click the top Apple Notch to open or close the Control Center.", false),
                    ("• Click Time / Date on the Notch to open Time & Calendar directly.", false),
                    ("• Drag > 5px horizontally to move along the top bezel across monitors.", false),
                    ("• Hover does nothing — no accidental activation while working.", false),
                    ("• Click any other app, switch focus, or press Escape to auto-minimize · Alt+V.", false),
                    ("• Right-click the Notch or System Tray icon for quick options.", false),
                ]
            };
            for (i, (line, bold)) in tips.iter().enumerate() {
                canvas.draw_text(
                    line,
                    pad + 14.0,
                    info_y + 14.0 + i as f32 * 24.0,
                    if *bold { 11.4 } else { 10.6 },
                    *bold,
                    if *bold { (244, 244, 248) } else { (194, 196, 204) },
                    1.0,
                );
            }
        }
    }

    // 4. Footer Navigation Bar
    canvas.fill_rrect(0.0, 422.0, LOGICAL_W, 1.0, 0.0, divider);
    let btn_y = 434.0;
    let btn_h = 32.0;

    // Left-side button: Uninstall (on page 1 when installed) OR Back (on pages 2/3 or Error)
    if view.page == WizardPage::Compatibility && view.already_installed {
        let ubtn = RectF::new(pad, btn_y, 98.0, btn_h);
        let h = is_hovered(&ubtn, view.mouse_logical);
        canvas.fill_rrect(ubtn.x, ubtn.y, ubtn.w, ubtn.h, 6.0, if h { danger_hover } else { danger_bg });
        let uw = canvas.measure_text("Uninstall", 11.8, false);
        canvas.draw_text("Uninstall", ubtn.x + (ubtn.w - uw) * 0.5, ubtn.y + 7.8, 11.8, false, (255, 148, 148), 1.0);
        hits.push((ubtn, SetupAction::Uninstall));
    } else if matches!(view.page, WizardPage::Policy | WizardPage::Options)
        || (view.page == WizardPage::Progress && view.phase == SetupPhase::Error)
    {
        let bbtn = RectF::new(pad, btn_y, 88.0, btn_h);
        let h = is_hovered(&bbtn, view.mouse_logical);
        canvas.fill_rrect(bbtn.x, bbtn.y, bbtn.w, bbtn.h, 6.0, if h { subtle_hover } else { subtle_btn });
        let bw = canvas.measure_text("Back", 11.8, false);
        canvas.draw_text("Back", bbtn.x + (bbtn.w - bw) * 0.5, bbtn.y + 7.8, 11.8, false, (226, 228, 234), 1.0);
        hits.push((bbtn, SetupAction::Back));
    }

    // Right-side buttons: Cancel/Close + Primary (Next / Install / Update / Finish)
    let pri_btn = RectF::new(LOGICAL_W - pad - 116.0, btn_y, 116.0, btn_h);
    let close_btn = RectF::new(pri_btn.x - 94.0, btn_y, 84.0, btn_h);

    let close_enabled = view.phase != SetupPhase::Busy;
    let close_hov = close_enabled && is_hovered(&close_btn, view.mouse_logical);
    canvas.fill_rrect(
        close_btn.x,
        close_btn.y,
        close_btn.w,
        close_btn.h,
        6.0,
        if close_hov { subtle_hover } else { subtle_btn },
    );
    let close_lbl = if matches!(view.phase, SetupPhase::Installed | SetupPhase::Uninstalled) {
        "Close"
    } else {
        "Cancel"
    };
    let cw = canvas.measure_text(close_lbl, 11.8, false);
    canvas.draw_text(
        close_lbl,
        close_btn.x + (close_btn.w - cw) * 0.5,
        close_btn.y + 7.8,
        11.8,
        false,
        if close_enabled { (226, 228, 234) } else { (120, 122, 128) },
        1.0,
    );
    if close_enabled {
        hits.push((close_btn, SetupAction::Close));
    }

    let (pri_lbl, pri_enabled, pri_action) = match view.page {
        WizardPage::Compatibility => ("Next", view.compat.can_install, SetupAction::Next),
        WizardPage::Policy => ("Next", view.policy_accepted, SetupAction::Next),
        WizardPage::Options => (
            if view.already_installed { "Update" } else { "Install" },
            view.compat.can_install && view.policy_accepted,
            SetupAction::InstallOrFinish,
        ),
        WizardPage::Progress => match view.phase {
            SetupPhase::Busy => ("Working...", false, SetupAction::InstallOrFinish),
            SetupPhase::Installed | SetupPhase::Uninstalled => {
                ("Finish", true, SetupAction::InstallOrFinish)
            }
            SetupPhase::Error => ("Retry", true, SetupAction::InstallOrFinish),
            SetupPhase::Ready => ("Install", true, SetupAction::InstallOrFinish),
        },
    };
    let pri_hov = pri_enabled && is_hovered(&pri_btn, view.mouse_logical);
    let pri_fill = if !pri_enabled {
        view.accent.with_alpha(0.32)
    } else if pri_hov {
        ColorF::from_rgba8(
            view.accent_rgb.0.saturating_add(14),
            view.accent_rgb.1.saturating_add(14),
            view.accent_rgb.2.saturating_add(14),
            255,
        )
    } else {
        view.accent
    };
    canvas.fill_rrect(pri_btn.x, pri_btn.y, pri_btn.w, pri_btn.h, 6.0, pri_fill);
    let pw = canvas.measure_text(pri_lbl, 12.0, true);
    canvas.draw_text(
        pri_lbl,
        pri_btn.x + (pri_btn.w - pw) * 0.5,
        pri_btn.y + 7.6,
        12.0,
        true,
        if pri_enabled { (18, 18, 20) } else { (90, 92, 98) },
        1.0,
    );
    if pri_enabled {
        hits.push((pri_btn, pri_action));
    }

    (hits, policy_box_out)
}

fn draw_checkbox_row(
    canvas: &mut PaintCanvas,
    view: &SetupViewState,
    row: &RectF,
    checked: bool,
    disabled: bool,
    label: &str,
    card: ColorF,
) {
    let hov = !disabled && is_hovered(row, view.mouse_logical);
    if hov {
        canvas.fill_rrect(
            row.x - 6.0,
            row.y,
            row.w + 12.0,
            row.h,
            6.0,
            ColorF::from_rgba8(40, 40, 46, 255),
        );
    }

    let bx = row.x + 2.0;
    let by = row.y + 4.0;
    let bs = 18.0;
    if checked {
        canvas.fill_rrect(
            bx,
            by,
            bs,
            bs,
            4.5,
            if disabled { view.accent.with_alpha(0.5) } else { view.accent },
        );
        canvas.stroke_path(
            (bx + bs * 0.24, by + bs * 0.52),
            false,
            2.1,
            ColorF::from_rgba8(18, 18, 20, 255),
            |sink| unsafe {
                sink.AddLine(D2D_POINT_2F { x: bx + bs * 0.44, y: by + bs * 0.72 });
                sink.AddLine(D2D_POINT_2F { x: bx + bs * 0.78, y: by + bs * 0.30 });
            },
        );
    } else {
        canvas.fill_rrect(bx, by, bs, bs, 4.5, card);
        canvas.stroke_rrect(
            bx + 0.6,
            by + 0.6,
            bs - 1.2,
            bs - 1.2,
            4.5,
            1.2,
            ColorF::from_rgba8(126, 128, 136, 255),
        );
    }

    canvas.draw_text(
        label,
        row.x + 28.0,
        row.y + 4.8,
        11.6,
        false,
        if disabled { (145, 145, 150) } else { (236, 238, 242) },
        1.0,
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    if let Some(pos) = args.iter().position(|a| a == "--preview-png") {
        if let Some(out_arg) = args.get(pos + 1) {
            let p = Path::new(out_arg);
            if let Ok(mut app) = SetupApp::new(HWND::default(), 1.5) {
                if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                    app.save_preview_png(p);
                } else {
                    app.save_all_wizard_previews(p);
                }
            }
        }
        unsafe { CoUninitialize() };
        return;
    }

    unsafe {
        let Ok(hinstance) = GetModuleHandleW(None) else {
            CoUninitialize();
            return;
        };
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(setup_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: cursor,
            lpszClassName: SETUP_CLASS_NAME,
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 {
            CoUninitialize();
            return;
        }

        let dpi = GetDpiForSystem();
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let client_w = (LOGICAL_W * scale).round() as i32;
        let client_h = (LOGICAL_H * scale).round() as i32;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

        let mut rc = RECT {
            left: 0,
            top: 0,
            right: client_w,
            bottom: client_h,
        };
        let _ = AdjustWindowRectEx(&mut rc, style, false, WS_EX_APPWINDOW);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sw - win_w) / 2).max(0);
        let y = ((sh - win_h) / 2).max(0);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            SETUP_CLASS_NAME,
            w!("Nyxibel Setup — Windows 10 & 11"),
            style,
            x,
            y,
            win_w,
            win_h,
            None,
            None,
            hinstance,
            None,
        ) else {
            CoUninitialize();
            return;
        };

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(19),
            &dark as *const i32 as *const c_void,
            size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            size_of::<i32>() as u32,
        );

        let Ok(app) = SetupApp::new(hwnd, scale) else {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
            return;
        };
        let icon_raw = app.icon.0 as isize;
        let ptr = Box::into_raw(Box::new(app));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon_raw));
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon_raw));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
}

unsafe extern "system" fn setup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SetupApp;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let _ = BeginPaint(hwnd, &mut ps);
            app.paint_hwnd();
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as i32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let lx = px as f32 / app.scale;
            let ly = py as f32 / app.scale;
            app.view.mouse_logical = Some((lx, ly));
            let interactive = app.hit_at(lx, ly).is_some();
            if let Ok(cur) = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(cur);
            }
            app.invalidate();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as i32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            app.on_click(px, py);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            app.on_wheel(delta);
            LRESULT(0)
        }
        WM_SETUP_DONE => {
            app.on_worker_done();
            LRESULT(0)
        }
        WM_CLOSE => {
            if app.view.phase != SetupPhase::Busy {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn is_hovered(rect: &RectF, mouse: Option<(f32, f32)>) -> bool {
    mouse.is_some_and(|(mx, my)| rect.contains(mx, my))
}

fn read_win11_accent_rgb() -> Option<(u8, u8, u8)> {
    unsafe {
        let mut argb = 0u32;
        let mut opaque = windows::Win32::Foundation::BOOL(0);
        if DwmGetColorizationColor(&mut argb, &mut opaque).is_err() {
            return None;
        }
        let r = ((argb >> 16) & 0xFF) as f32;
        let g = ((argb >> 8) & 0xFF) as f32;
        let b = (argb & 0xFF) as f32;
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        let lift = if luma < 145.0 { 0.45 } else { 0.24 };
        Some((
            (r + (255.0 - r) * lift).clamp(110.0, 248.0) as u8,
            (g + (255.0 - g) * lift).clamp(110.0, 248.0) as u8,
            (b + (255.0 - b) * lift).clamp(110.0, 248.0) as u8,
        ))
    }
}

fn truncate_end(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn truncate_middle(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    let keep = (max.saturating_sub(3)) / 2;
    let left: String = chars[..keep].iter().collect();
    let right: String = chars[chars.len() - keep..].iter().collect();
    format!("{}...{}", left, right)
}

unsafe fn create_setup_icon(accent: (u8, u8, u8)) -> HICON {
    let size = 32i32;
    let mut pixels = vec![0u8; (size * size * 4) as usize];
    let c = size as f32 * 0.5;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let d = ((fx - c).powi(2) + (fy - c).powi(2)).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if d <= 14.5 {
                let aa = (14.5 - d).clamp(0.0, 1.0);
                let mut r = 34u8;
                let mut g = 34u8;
                let mut b = 34u8;
                let b1 = (fx - 10.0).abs() <= 1.6 && (fy - 16.0).abs() <= 4.5;
                let b2 = (fx - 16.0).abs() <= 1.6 && (fy - 16.0).abs() <= 7.8;
                let b3 = (fx - 22.0).abs() <= 1.6 && (fy - 16.0).abs() <= 5.5;
                if b1 || b2 || b3 {
                    r = accent.0;
                    g = accent.1;
                    b = accent.2;
                }
                pixels[idx] = b;
                pixels[idx + 1] = g;
                pixels[idx + 2] = r;
                pixels[idx + 3] = (255.0 * aa) as u8;
            }
        }
    }
    let color_bmp = CreateBitmap(size, size, 1, 32, Some(pixels.as_ptr() as *const c_void));
    let mask = vec![0u8; ((size * size) / 8) as usize];
    let mask_bmp = CreateBitmap(size, size, 1, 1, Some(mask.as_ptr() as *const c_void));
    let ii = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let icon = CreateIconIndirect(&ii).unwrap_or_default();
    let _ = DeleteObject(color_bmp);
    let _ = DeleteObject(mask_bmp);
    icon
}
