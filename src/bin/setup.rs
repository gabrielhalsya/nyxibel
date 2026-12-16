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
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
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
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetClientRect, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_PAINT, WM_SETICON, WM_SETTINGCHANGE, WNDCLASSEXW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use d2d::{ColorF, D2dContext, PaintCanvas, PaintResources};

const PAYLOAD_EXE: &[u8] = include_bytes!("../../target/release/nyxibel.exe");

const SETUP_CLASS_NAME: PCWSTR = w!("NyxibelFluentSetupWnd");
const WM_SETUP_DONE: u32 = WM_APP + 21;
const HR_D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000Cu32 as i32);

const LOGICAL_W: f32 = 480.0;
const LOGICAL_H: f32 = 388.0;
const POLICY_VIS: usize = 9;

const POLICY_LINES: &[(&str, bool)] = &[
    ("PRIVACY & SECURITY", true),
    ("1. Offline, no telemetry", true),
    ("   Nyxibel runs locally. It collects no analytics, crash logs or", false),
    ("   personal data and makes no calls to external servers.", false),
    ("", false),
    ("2. No credential storage", true),
    ("   Wi-Fi and hotspot passwords go straight to Windows networking", false),
    ("   APIs and are never written to settings.ini, logs or disk.", false),
    ("", false),
    ("3. Current user only", true),
    ("   Installs to %LOCALAPPDATA%\\Programs\\Nyxibel and HKCU.", false),
    ("   No administrator rights, no drivers, no background services.", false),
    ("", false),
    ("MIT LICENSE", true),
    ("Copyright (c) 2026 Gabriel", false),
    ("Permission is hereby granted, free of charge, to any person", false),
    ("obtaining a copy of this software and associated documentation", false),
    ("files (the \"Software\"), to deal in the Software without", false),
    ("restriction, including without limitation the rights to use,", false),
    ("copy, modify, merge, publish, distribute, sublicense, and/or", false),
    ("sell copies of the Software, subject to including this copyright", false),
    ("and permission notice in all copies.", false),
    ("", false),
    ("THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND,", false),
    ("EXPRESS OR IMPLIED, INCLUDING MERCHANTABILITY OR FITNESS FOR A", false),
    ("PARTICULAR PURPOSE. IN NO EVENT SHALL THE AUTHORS BE LIABLE FOR", false),
    ("ANY CLAIM, DAMAGES, OR OTHER LIABILITY ARISING FROM THE SOFTWARE.", false),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckSeverity {
    Pass,
    Info,
    Fail,
}

#[allow(dead_code)]
#[derive(Clone)]
struct CompatCheckItem {
    title: String,
    detail: String,
    severity: CheckSeverity,
}

#[allow(dead_code)]
#[derive(Clone)]
struct SystemCompatReport {
    checks: Vec<CompatCheckItem>,
    can_install: bool,
    summary_line: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardPage {
    Manage,
    Terms,
    Options,
    Progress,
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
    QuickUpdate,
    OpenModifyOptions,
    ToggleAcceptPolicy,
    ToggleStartMenu,
    ToggleDesktopShortcut,
    ToggleAutostart,
    ToggleLaunchAfter,
    InstallOrFinish,
    Uninstall,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Primary,
    Secondary,
    Danger,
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

type Rgb = (u8, u8, u8);

/// Flat, neutral palette that follows the Windows app theme.
struct Pal {
    bg: Rgb,
    surface: Rgb,
    border: Rgb,
    text: Rgb,
    subtext: Rgb,
    muted: Rgb,
    cta_bg: Rgb,
    cta_hover: Rgb,
    cta_fg: Rgb,
    sec_bg: Rgb,
    sec_hover: Rgb,
    sec_fg: Rgb,
    accent: Rgb,
    danger: Rgb,
}

impl Pal {
    fn new(light: bool) -> Self {
        if light {
            Self {
                bg: (250, 250, 250),
                surface: (255, 255, 255),
                border: (228, 228, 231),
                text: (9, 9, 11),
                subtext: (82, 82, 91),
                muted: (113, 113, 122),
                cta_bg: (24, 24, 27),
                cta_hover: (39, 39, 42),
                cta_fg: (250, 250, 250),
                sec_bg: (244, 244, 245),
                sec_hover: (228, 228, 231),
                sec_fg: (24, 24, 27),
                accent: (2, 132, 199),
                danger: (220, 38, 38),
            }
        } else {
            Self {
                bg: (17, 17, 19),
                surface: (24, 24, 27),
                border: (39, 39, 42),
                text: (250, 250, 250),
                subtext: (161, 161, 170),
                muted: (113, 113, 122),
                cta_bg: (244, 244, 245),
                cta_hover: (228, 228, 231),
                cta_fg: (9, 9, 11),
                sec_bg: (28, 28, 32),
                sec_hover: (39, 39, 44),
                sec_fg: (228, 228, 231),
                accent: (56, 189, 248),
                danger: (248, 113, 113),
            }
        }
    }
}

fn col(c: Rgb) -> ColorF {
    ColorF::from_rgba8(c.0, c.1, c.2, 255)
}

enum WorkerDone {
    Installed(Result<PathBuf, String>),
    Uninstalled(Result<(), String>),
}

struct SetupViewState {
    light: bool,
    already_installed: bool,
    was_update: bool,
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
    tx: Sender<WorkerDone>,
    rx: Receiver<WorkerDone>,
}

impl SetupApp {
    fn new(hwnd: HWND, scale: f32) -> Result<Self, String> {
        let ctx = D2dContext::new()?;
        let (light, _) = d2d::query_windows_light_theme();

        let already_installed = installer::is_installed();
        let installed_ver = if already_installed {
            installer::installed_version()
        } else {
            None
        };
        let has_reg = installer::has_uninstall_reg_key();
        let install_path_display = installer::install_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| String::from(r"%LOCALAPPDATA%\Programs\Nyxibel"));

        let compat = probe_system_compatibility(&install_path_display);

        let (init_page, policy_accepted, opt_start_menu, opt_desktop, opt_autostart) =
            if already_installed {
                (
                    WizardPage::Manage,
                    true,
                    if has_reg {
                        installer::has_start_menu_shortcut()
                    } else {
                        true
                    },
                    installer::has_desktop_shortcut(),
                    if has_reg {
                        config::is_autostart_enabled()
                    } else {
                        true
                    },
                )
            } else {
                (WizardPage::Terms, false, true, false, true)
            };

        let status_text = if !compat.can_install {
            String::from("This PC does not meet the minimum requirements.")
        } else if already_installed {
            String::from("Existing installation detected.")
        } else {
            String::from("Ready to install.")
        };

        let (tx, rx) = channel();
        let icon = unsafe { d2d::create_nyxibel_hicon(32, light, true) };

        let mut app = Self {
            hwnd,
            scale,
            ctx,
            rt: None,
            icon,
            view: SetupViewState {
                light,
                already_installed,
                was_update: already_installed,
                installed_ver,
                install_path_display,
                compat,
                page: init_page,
                policy_accepted,
                policy_scroll: 0,
                opt_start_menu,
                opt_desktop,
                opt_autostart,
                opt_launch_after: true,
                phase: SetupPhase::Ready,
                status_text,
                mouse_logical: None,
            },
            hits: Vec::new(),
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
                let (hits, _) = render_setup_scene(&self.view, &mut self.ctx, &base, &res);
                self.hits = hits;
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
        for (light, tag) in [(true, "light"), (false, "dark")] {
            self.view.light = light;
            self.view.already_installed = true;
            self.view.was_update = true;
            self.view.installed_ver = Some(String::from("0.6.1"));
            self.view.policy_accepted = true;
            self.view.phase = SetupPhase::Ready;
            self.view.page = WizardPage::Manage;
            self.save_preview_png(&dir.join(format!("v7_setup_{tag}_manage.png")));

            self.view.already_installed = false;
            self.view.was_update = false;
            self.view.installed_ver = None;
            self.view.page = WizardPage::Terms;
            self.save_preview_png(&dir.join(format!("v7_setup_{tag}_terms.png")));

            self.view.already_installed = true;
            self.view.was_update = true;
            self.view.installed_ver = Some(String::from("0.6.1"));
            self.view.page = WizardPage::Options;
            self.save_preview_png(&dir.join(format!("v7_setup_{tag}_options.png")));

            self.view.page = WizardPage::Progress;
            self.view.installed_ver = Some(String::from(env!("CARGO_PKG_VERSION")));
            self.view.phase = SetupPhase::Installed;
            self.view.status_text = format!(
                "Updated to v{}. Nyxibel is now running.",
                env!("CARGO_PKG_VERSION")
            );
            self.save_preview_png(&dir.join(format!("v7_setup_{tag}_done.png")));
        }
    }

    fn on_theme_change(&mut self) {
        let (light, _) = d2d::query_windows_light_theme();
        if light == self.view.light {
            return;
        }
        self.view.light = light;
        unsafe {
            apply_dwm(self.hwnd, light);
            let next = d2d::create_nyxibel_hicon(32, light, true);
            if !next.0.is_null() {
                SendMessageW(self.hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(next.0 as isize));
                SendMessageW(self.hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(next.0 as isize));
                let old = std::mem::replace(&mut self.icon, next);
                if !old.0.is_null() {
                    let _ = DestroyIcon(old);
                }
            }
        }
        self.invalidate();
    }

    fn hit_at(&self, lx: f32, ly: f32) -> Option<SetupAction> {
        for (rect, act) in self.hits.iter().rev() {
            if rect.contains(lx, ly) {
                return Some(*act);
            }
        }
        None
    }

    fn scroll_policy(&mut self, rows: i32) {
        if self.view.page != WizardPage::Terms {
            return;
        }
        let max_scroll = POLICY_LINES.len().saturating_sub(POLICY_VIS);
        let cur = self.view.policy_scroll as i32;
        self.view.policy_scroll = (cur + rows).clamp(0, max_scroll as i32) as usize;
        self.invalidate();
    }

    fn on_wheel(&mut self, delta: i16) {
        self.scroll_policy(if delta < 0 { 2 } else { -2 });
    }

    fn on_key(&mut self, vk: u32) {
        match vk {
            0x26 => self.scroll_policy(-1),
            0x28 => self.scroll_policy(1),
            0x21 => self.scroll_policy(-(POLICY_VIS as i32)),
            0x22 => self.scroll_policy(POLICY_VIS as i32),
            _ => {}
        }
    }

    fn start_install_worker(&mut self) {
        if !self.view.compat.can_install || !self.view.policy_accepted {
            return;
        }
        self.view.was_update = self.view.already_installed;
        self.view.page = WizardPage::Progress;
        self.view.phase = SetupPhase::Busy;
        self.view.status_text = if self.view.was_update {
            format!("Updating Nyxibel to v{}…", env!("CARGO_PKG_VERSION"))
        } else {
            String::from("Copying files and registering Nyxibel…")
        };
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

    fn on_click(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.scale;
        let ly = py as f32 / self.scale;
        let Some(action) = self.hit_at(lx, ly) else {
            return;
        };

        match action {
            SetupAction::Back => {
                self.view.page = match self.view.page {
                    WizardPage::Options => {
                        if self.view.already_installed {
                            WizardPage::Manage
                        } else {
                            WizardPage::Terms
                        }
                    }
                    WizardPage::Progress if self.view.phase == SetupPhase::Error => {
                        self.view.phase = SetupPhase::Ready;
                        if self.view.already_installed {
                            WizardPage::Manage
                        } else {
                            WizardPage::Options
                        }
                    }
                    other => other,
                };
                self.invalidate();
            }
            SetupAction::Next => {
                if self.view.page == WizardPage::Terms
                    && self.view.compat.can_install
                    && self.view.policy_accepted
                {
                    self.view.page = WizardPage::Options;
                }
                self.invalidate();
            }
            SetupAction::OpenModifyOptions => {
                self.view.policy_accepted = true;
                self.view.page = WizardPage::Options;
                self.invalidate();
            }
            SetupAction::QuickUpdate => {
                self.view.policy_accepted = true;
                self.start_install_worker();
            }
            SetupAction::ToggleAcceptPolicy => {
                self.view.policy_accepted = !self.view.policy_accepted;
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
                self.start_install_worker();
            }
            SetupAction::Uninstall => {
                self.view.page = WizardPage::Progress;
                self.view.phase = SetupPhase::Busy;
                self.view.status_text = String::from("Removing files, shortcuts and registry entries…");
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
                    let ver = installer::installed_version()
                        .unwrap_or_else(|| String::from(env!("CARGO_PKG_VERSION")));
                    self.view.already_installed = true;
                    self.view.installed_ver = Some(ver.clone());
                    self.view.phase = SetupPhase::Installed;
                    let prefix = if self.view.was_update {
                        format!("Updated to v{}.", ver)
                    } else {
                        format!("Installed v{}.", ver)
                    };
                    self.view.status_text = if self.view.opt_launch_after {
                        format!("{} Nyxibel is now running.", prefix)
                    } else {
                        format!("{} Find Nyxibel in the Start menu.", prefix)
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
                    self.view.status_text = String::from("Nyxibel has been removed.");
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

/// Performs live, read-only Windows 10 & Windows 11 system compatibility probes.
fn probe_system_compatibility(install_path: &str) -> SystemCompatReport {
    let mut checks = Vec::new();
    let mut can_install = true;

    let (build, disp_ver) = read_windows_build_and_version();
    let (os_detail, os_sev) = if build >= 22000 {
        (
            format!("Windows 11 {} (build {})", disp_ver, build),
            CheckSeverity::Pass,
        )
    } else if build >= 19044 {
        (
            format!("Windows 10 {} (build {})", disp_ver, build),
            CheckSeverity::Pass,
        )
    } else if build >= 17763 {
        (
            format!("Windows 10 (build {}) · EQ needs 21H2+", build),
            CheckSeverity::Info,
        )
    } else if build > 0 {
        can_install = false;
        (
            format!("Windows build {} is not supported (needs 10 1809+)", build),
            CheckSeverity::Fail,
        )
    } else {
        (String::from("Windows 10 / 11"), CheckSeverity::Info)
    };
    checks.push(CompatCheckItem {
        title: String::from("Operating system"),
        detail: os_detail,
        severity: os_sev,
    });

    let (gpu_detail, gpu_sev) = probe_graphics_tier();
    checks.push(CompatCheckItem {
        title: String::from("Graphics"),
        detail: gpu_detail,
        severity: gpu_sev,
    });

    let free_mb = query_free_space_mb(install_path);
    let (disk_detail, disk_sev) = match free_mb {
        Some(mb) if mb >= 20 => (
            format!("{:.1} GB free", mb as f64 / 1024.0),
            CheckSeverity::Pass,
        ),
        Some(mb) => {
            can_install = false;
            (
                format!("Only {} MB free, at least 20 MB needed", mb),
                CheckSeverity::Fail,
            )
        }
        None => (String::from("User folder is writable"), CheckSeverity::Pass),
    };
    checks.push(CompatCheckItem {
        title: String::from("Storage"),
        detail: disk_detail,
        severity: disk_sev,
    });

    let has_wifi = probe_has_wifi_adapter();
    let has_bt = probe_has_bt_radio();
    let has_bat = probe_has_battery();
    let has_lcd = probe_has_internal_lcd();
    let mut caps = vec![if build >= 19044 || build == 0 {
        "Audio & EQ"
    } else {
        "Audio"
    }];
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
    checks.push(CompatCheckItem {
        title: String::from("Hardware"),
        detail: caps.join(" · "),
        severity: CheckSeverity::Pass,
    });

    let summary_line = if can_install {
        String::from("Ready")
    } else {
        String::from("Setup cannot continue on this PC.")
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
            return (String::from("GPU accelerated"), CheckSeverity::Pass);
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
            return (String::from("Software rendering (WARP)"), CheckSeverity::Pass);
        }
    }
    (String::from("Basic software rendering"), CheckSeverity::Info)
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

fn button(
    canvas: &mut PaintCanvas,
    p: &Pal,
    r: RectF,
    label: &str,
    kind: BtnKind,
    enabled: bool,
    mouse: Option<(f32, f32)>,
) {
    let hov = enabled && is_hovered(&r, mouse);
    let (fill, fg) = match kind {
        BtnKind::Primary => (if hov { p.cta_hover } else { p.cta_bg }, p.cta_fg),
        BtnKind::Secondary => (if hov { p.sec_hover } else { p.sec_bg }, p.sec_fg),
        BtnKind::Danger => (if hov { p.sec_hover } else { p.sec_bg }, p.danger),
    };
    let a = if enabled { 1.0 } else { 0.4 };
    canvas.fill_rrect(r.x, r.y, r.w, r.h, 6.0, col(fill).with_alpha(a));
    let bold = kind == BtnKind::Primary;
    let tw = canvas.measure_text(label, 11.4, bold);
    canvas.draw_text(label, r.x + (r.w - tw) * 0.5, r.y + (r.h - 15.0) * 0.5, 11.4, bold, fg, a);
}

fn checkbox(canvas: &mut PaintCanvas, p: &Pal, row: &RectF, checked: bool, label: &str) {
    let (bx, by, bs) = (row.x, row.y + 3.0, 16.0);
    if checked {
        canvas.fill_rrect(bx, by, bs, bs, 4.0, col(p.cta_bg));
        canvas.stroke_path(
            (bx + bs * 0.26, by + bs * 0.52),
            false,
            1.8,
            col(p.cta_fg),
            |sink| unsafe {
                sink.AddLine(D2D_POINT_2F { x: bx + bs * 0.44, y: by + bs * 0.70 });
                sink.AddLine(D2D_POINT_2F { x: bx + bs * 0.76, y: by + bs * 0.32 });
            },
        );
    } else {
        canvas.fill_rrect(bx, by, bs, bs, 4.0, col(p.surface));
        canvas.stroke_rrect(bx + 0.5, by + 0.5, bs - 1.0, bs - 1.0, 4.0, 1.0, col(p.muted));
    }
    canvas.draw_text(label, row.x + 26.0, row.y + 4.0, 11.4, false, p.text, 1.0);
}

fn action_card(
    canvas: &mut PaintCanvas,
    p: &Pal,
    r: RectF,
    title: &str,
    detail: &str,
    title_col: Rgb,
    accent_chevron: bool,
    mouse: Option<(f32, f32)>,
) {
    let hov = is_hovered(&r, mouse);
    canvas.fill_rrect(r.x, r.y, r.w, r.h, 6.0, col(if hov { p.sec_hover } else { p.surface }));
    canvas.stroke_rrect(
        r.x + 0.5,
        r.y + 0.5,
        r.w - 1.0,
        r.h - 1.0,
        6.0,
        1.0,
        col(p.border),
    );
    canvas.draw_text(title, r.x + 14.0, r.y + 8.0, 11.6, true, title_col, 1.0);
    canvas.draw_text(detail, r.x + 14.0, r.y + 27.0, 10.2, false, p.subtext, 1.0);

    let cx = r.x + r.w - 18.0;
    let cy = r.y + r.h * 0.5;
    let chev_col = if accent_chevron { p.accent } else { p.muted };
    canvas.stroke_path((cx - 2.5, cy - 4.5), false, 1.5, col(chev_col), |sink| unsafe {
        sink.AddLine(D2D_POINT_2F { x: cx + 2.0, y: cy });
        sink.AddLine(D2D_POINT_2F { x: cx - 2.5, y: cy + 4.5 });
    });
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
    let p = Pal::new(view.light);
    let mouse = view.mouse_logical;

    canvas.clear(col(p.bg));

    let pad = 24.0;
    let inner_w = LOGICAL_W - pad * 2.0;

    // Header
    canvas.draw_nyxibel_mark(pad, 15.0, 32.0, view.light, true);
    canvas.draw_text("Nyxibel", pad + 44.0, 14.0, 15.5, true, p.text, 1.0);
    canvas.draw_text(
        &format!("Setup  ·  v{}", env!("CARGO_PKG_VERSION")),
        pad + 44.0,
        35.0,
        10.6,
        false,
        p.muted,
        1.0,
    );
    if view.already_installed {
        let t = match &view.installed_ver {
            Some(v) => format!("Installed v{}", v),
            None => String::from("Installed"),
        };
        let tw = canvas.measure_text(&t, 10.6, false);
        canvas.draw_text(&t, LOGICAL_W - pad - tw, 24.0, 10.6, false, p.muted, 1.0);
    }
    canvas.fill_rrect(0.0, 62.0, LOGICAL_W, 1.0, 0.0, col(p.border));

    let mut left: Option<(&str, SetupAction, BtnKind)> = None;
    let close_label;
    let mut close_visible = true;
    let mut primary_visible = true;
    let primary: (&str, bool, SetupAction);

    match view.page {
        WizardPage::Manage => {
            let cur_ver = env!("CARGO_PKG_VERSION");
            let inst_ver = view.installed_ver.as_deref().unwrap_or("previous");
            let is_upgrade = view.installed_ver.as_deref() != Some(cur_ver);

            let heading = if is_upgrade {
                format!("Update Nyxibel to v{}", cur_ver)
            } else {
                format!("Manage Nyxibel v{}", cur_ver)
            };
            let sub = if is_upgrade {
                format!(
                    "Installed: v{}  ·  Your settings and equalizer presets are kept.",
                    inst_ver
                )
            } else {
                String::from("Modify shortcuts and startup preferences, reinstall, or uninstall.")
            };
            canvas.draw_text(&heading, pad, 78.0, 14.5, true, p.text, 1.0);
            canvas.draw_text(&sub, pad, 101.0, 10.8, false, p.subtext, 1.0);

            let (upd_title, upd_sub) = if is_upgrade {
                (
                    format!("Update to v{}", cur_ver),
                    format!("Upgrade from v{} now and keep your current options", inst_ver),
                )
            } else {
                (
                    String::from("Reinstall / Repair"),
                    format!("Refresh v{} files, shortcuts and icon cache", cur_ver),
                )
            };

            let r1 = RectF::new(pad, 132.0, inner_w, 50.0);
            let r2 = RectF::new(pad, 192.0, inner_w, 50.0);
            let r3 = RectF::new(pad, 252.0, inner_w, 50.0);

            action_card(&mut canvas, &p, r1, &upd_title, &upd_sub, p.text, is_upgrade, mouse);
            action_card(
                &mut canvas,
                &p,
                r2,
                "Modify Options",
                "Change Start menu shortcut, Desktop shortcut, or Windows startup",
                p.text,
                false,
                mouse,
            );
            action_card(
                &mut canvas,
                &p,
                r3,
                "Uninstall Nyxibel",
                "Stop Nyxibel and remove files, shortcuts, and registry entries",
                p.danger,
                false,
                mouse,
            );

            if view.compat.can_install {
                hits.push((r1, SetupAction::QuickUpdate));
                hits.push((r2, SetupAction::OpenModifyOptions));
            }
            hits.push((r3, SetupAction::Uninstall));

            close_visible = false;
            primary_visible = false;
            close_label = "Cancel";
            primary = ("Cancel", true, SetupAction::Close);
            let cancel_r = RectF::new(LOGICAL_W - pad - 86.0, 341.0, 86.0, 32.0);
            button(&mut canvas, &p, cancel_r, "Cancel", BtnKind::Secondary, true, mouse);
            hits.push((cancel_r, SetupAction::Close));
        }

        WizardPage::Terms => {
            let fail = view
                .compat
                .checks
                .iter()
                .find(|c| c.severity == CheckSeverity::Fail);
            let (sys_txt, sys_col) = match fail {
                Some(c) => (c.detail.clone(), p.danger),
                None => (
                    format!(
                        "{}  ·  {}",
                        view.compat.checks[0].detail, view.compat.checks[2].detail
                    ),
                    p.text,
                ),
            };
            canvas.draw_text("System", pad, 78.0, 10.8, false, p.muted, 1.0);
            canvas.draw_text(&truncate_end(&sys_txt, 62), pad + 74.0, 78.0, 10.8, false, sys_col, 1.0);
            canvas.draw_text("Hardware", pad, 98.0, 10.8, false, p.muted, 1.0);
            canvas.draw_text(
                &truncate_end(&view.compat.checks[3].detail, 62),
                pad + 74.0,
                98.0,
                10.8,
                false,
                p.subtext,
                1.0,
            );

            let pbox = RectF::new(pad, 124.0, inner_w, 150.0);
            policy_box_out = Some(pbox);
            canvas.fill_rrect(pbox.x, pbox.y, pbox.w, pbox.h, 6.0, col(p.surface));
            canvas.stroke_rrect(pbox.x + 0.5, pbox.y + 0.5, pbox.w - 1.0, pbox.h - 1.0, 6.0, 1.0, col(p.border));

            let max_scroll = POLICY_LINES.len().saturating_sub(POLICY_VIS);
            let start = view.policy_scroll.min(max_scroll);
            for (i, (line, bold)) in POLICY_LINES.iter().skip(start).take(POLICY_VIS).enumerate() {
                if line.is_empty() {
                    continue;
                }
                canvas.draw_text(
                    line,
                    pbox.x + 12.0,
                    pbox.y + 8.0 + i as f32 * 15.4,
                    10.2,
                    *bold,
                    if *bold { p.text } else { p.subtext },
                    1.0,
                );
            }
            if max_scroll > 0 {
                let track_h = pbox.h - 16.0;
                let thumb_h = (track_h * POLICY_VIS as f32 / POLICY_LINES.len() as f32).max(24.0);
                let ty = pbox.y + 8.0 + (track_h - thumb_h) * (start as f32 / max_scroll as f32);
                canvas.fill_rrect(pbox.x + pbox.w - 8.0, ty, 3.0, thumb_h, 1.5, col(p.muted).with_alpha(0.55));
            }

            let chk = RectF::new(pad, 288.0, inner_w, 24.0);
            checkbox(&mut canvas, &p, &chk, view.policy_accepted, "I accept the MIT License and the privacy terms");
            hits.push((chk, SetupAction::ToggleAcceptPolicy));

            if view.already_installed {
                left = Some(("Uninstall", SetupAction::Uninstall, BtnKind::Danger));
            }
            close_label = "Cancel";
            primary = (
                "Continue",
                view.compat.can_install && view.policy_accepted,
                SetupAction::Next,
            );
        }

        WizardPage::Options => {
            let rows = [
                ("Location", truncate_middle(&format!("{}\\nyxibel.exe", view.install_path_display), 58)),
                ("Settings", String::from("%LOCALAPPDATA%\\Nyxibel\\settings.ini")),
                ("Access", String::from("Current user only (HKCU) · no administrator rights")),
            ];
            for (i, (k, v)) in rows.iter().enumerate() {
                let y = 78.0 + i as f32 * 20.0;
                canvas.draw_text(k, pad, y, 10.8, false, p.muted, 1.0);
                canvas.draw_text(v, pad + 74.0, y, 10.8, false, p.text, 1.0);
            }
            canvas.fill_rrect(pad, 146.0, inner_w, 1.0, 0.0, col(p.border));

            let opts = [
                (view.opt_start_menu, "Start menu shortcut", SetupAction::ToggleStartMenu),
                (view.opt_desktop, "Desktop shortcut", SetupAction::ToggleDesktopShortcut),
                (view.opt_autostart, "Start automatically with Windows", SetupAction::ToggleAutostart),
                (view.opt_launch_after, "Launch Nyxibel when finished", SetupAction::ToggleLaunchAfter),
            ];
            for (i, (checked, label, act)) in opts.iter().enumerate() {
                let row = RectF::new(pad, 162.0 + i as f32 * 34.0, inner_w, 24.0);
                checkbox(&mut canvas, &p, &row, *checked, label);
                hits.push((row, *act));
            }

            left = Some(("Back", SetupAction::Back, BtnKind::Secondary));
            close_label = "Cancel";
            let opt_cta = if !view.already_installed {
                "Install"
            } else if view.installed_ver.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
                "Update"
            } else {
                "Apply"
            };
            primary = (
                opt_cta,
                view.compat.can_install && view.policy_accepted,
                SetupAction::InstallOrFinish,
            );
        }

        WizardPage::Progress => {
            let inst_heading = if view.was_update {
                format!("Updated to Nyxibel v{}", env!("CARGO_PKG_VERSION"))
            } else {
                format!("Nyxibel v{} is installed", env!("CARGO_PKG_VERSION"))
            };
            let heading = match view.phase {
                SetupPhase::Busy => "Working…",
                SetupPhase::Installed => inst_heading.as_str(),
                SetupPhase::Uninstalled => "Nyxibel was removed",
                SetupPhase::Error => "Something went wrong",
                SetupPhase::Ready => "Ready",
            };
            canvas.draw_text(heading, pad, 82.0, 15.0, true, p.text, 1.0);
            canvas.draw_text(
                &truncate_end(&view.status_text, 72),
                pad,
                107.0,
                11.0,
                false,
                if view.phase == SetupPhase::Error { p.danger } else { p.subtext },
                1.0,
            );

            canvas.fill_rrect(pad, 136.0, inner_w, 3.0, 1.5, col(p.border));
            let frac = match view.phase {
                SetupPhase::Ready => 0.0,
                SetupPhase::Busy => 0.58,
                _ => 1.0,
            };
            if frac > 0.0 {
                let c = if view.phase == SetupPhase::Error { p.danger } else { p.accent };
                canvas.fill_rrect(pad, 136.0, inner_w * frac, 3.0, 1.5, col(c));
            }

            if view.phase == SetupPhase::Installed {
                let notes = [
                    "Click the notch at the top of the screen to open controls.",
                    "Click the clock for the calendar. Drag sideways to move it.",
                    "Click anywhere else or press Esc to close. Alt + V toggles.",
                ];
                for (i, n) in notes.iter().enumerate() {
                    canvas.draw_text(n, pad, 166.0 + i as f32 * 24.0, 10.8, false, p.subtext, 1.0);
                }
            }

            if view.phase == SetupPhase::Error {
                left = Some(("Back", SetupAction::Back, BtnKind::Secondary));
            }
            close_visible = matches!(view.phase, SetupPhase::Ready | SetupPhase::Error);
            close_label = if matches!(view.phase, SetupPhase::Installed | SetupPhase::Uninstalled) {
                "Close"
            } else {
                "Cancel"
            };
            primary = match view.phase {
                SetupPhase::Busy => ("Working…", false, SetupAction::InstallOrFinish),
                SetupPhase::Installed | SetupPhase::Uninstalled => {
                    ("Finish", true, SetupAction::InstallOrFinish)
                }
                SetupPhase::Error => ("Retry", true, SetupAction::InstallOrFinish),
                SetupPhase::Ready => ("Install", true, SetupAction::InstallOrFinish),
            };
        }
    }

    // Footer
    canvas.fill_rrect(0.0, 326.0, LOGICAL_W, 1.0, 0.0, col(p.border));
    let (btn_y, btn_h) = (341.0, 32.0);
    if let Some((label, act, kind)) = left {
        let r = RectF::new(pad, btn_y, if kind == BtnKind::Danger { 92.0 } else { 76.0 }, btn_h);
        button(&mut canvas, &p, r, label, kind, true, mouse);
        hits.push((r, act));
    }
    let pri = RectF::new(LOGICAL_W - pad - 96.0, btn_y, 96.0, btn_h);
    let sec = RectF::new(pri.x - 8.0 - 80.0, btn_y, 80.0, btn_h);
    if close_visible {
        button(&mut canvas, &p, sec, close_label, BtnKind::Secondary, true, mouse);
        hits.push((sec, SetupAction::Close));
    }
    if primary_visible {
        button(&mut canvas, &p, pri, primary.0, BtnKind::Primary, primary.1, mouse);
        if primary.1 {
            hits.push((pri, primary.2));
        }
    }

    (hits, policy_box_out)
}

unsafe fn apply_dwm(hwnd: HWND, light: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let dark: i32 = if light { 0 } else { 1 };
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
            w!("Nyxibel Setup"),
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

        let Ok(app) = SetupApp::new(hwnd, scale) else {
            let _ = DestroyWindow(hwnd);
            CoUninitialize();
            return;
        };
        apply_dwm(hwnd, app.view.light);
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
        WM_KEYDOWN => {
            app.on_key(wparam.0 as u32);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            app.on_theme_change();
            DefWindowProcW(hwnd, msg, wparam, lparam)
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
