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
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1HwndRenderTarget, ID2D1RenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetColorizationColor, DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateBitmap, DeleteObject, EndPaint, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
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
    WM_MOUSEMOVE, WM_PAINT, WM_SETICON, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU,
};

use d2d::{ColorF, D2dContext, PaintCanvas, PaintResources};

const PAYLOAD_EXE: &[u8] = include_bytes!("../../target/release/nyxibel.exe");

const SETUP_CLASS_NAME: PCWSTR = w!("NyxibelFluentSetupWnd");
const WM_SETUP_DONE: u32 = WM_APP + 21;
const HR_D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000Cu32 as i32);

const LOGICAL_W: f32 = 468.0;
const LOGICAL_H: f32 = 344.0;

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
    ToggleStartMenu,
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
    install_path_display: String,
    opt_start_menu: bool,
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
        let accent_rgb = read_win11_accent_rgb().unwrap_or((96, 205, 255));
        let accent = ColorF::from_rgba8(accent_rgb.0, accent_rgb.1, accent_rgb.2, 255);

        let already_installed = installer::is_installed();
        let install_path_display = installer::install_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| String::from(r"%LOCALAPPDATA%\Programs\Nyxibel"));

        let opt_autostart = if already_installed {
            config::is_autostart_enabled()
        } else {
            true
        };

        let status_text = if already_installed {
            String::from("Nyxibel is already installed. Click Update or Uninstall.")
        } else {
            String::from("User-level setup · Zero administrator rights required.")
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
                install_path_display,
                opt_start_menu: true,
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
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, // Auto GPU + WARP fallback on all Win10/11 PCs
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
                self.hits = render_setup_scene(&self.view, &mut self.ctx, &base, &res);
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

    fn hit_at(&self, lx: f32, ly: f32) -> Option<SetupAction> {
        for (rect, act) in self.hits.iter().rev() {
            if rect.contains(lx, ly) {
                return Some(*act);
            }
        }
        None
    }

    fn on_click(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.scale;
        let ly = py as f32 / self.scale;
        let Some(action) = self.hit_at(lx, ly) else {
            return;
        };

        match action {
            SetupAction::ToggleStartMenu => {
                self.view.opt_start_menu = !self.view.opt_start_menu;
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
                self.view.phase = SetupPhase::Busy;
                self.view.status_text = String::from("Installing Nyxibel to LocalAppData...");
                self.invalidate();

                let sm = self.view.opt_start_menu;
                let auto = self.view.opt_autostart;
                let launch = self.view.opt_launch_after;
                let tx = self.tx.clone();
                let hwnd_raw = self.hwnd.0 as isize;
                thread::spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    let res = installer::install_payload_bytes(PAYLOAD_EXE, sm, auto, launch);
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
                self.view.phase = SetupPhase::Busy;
                self.view.status_text = String::from("Removing Nyxibel...");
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
                    self.view.phase = SetupPhase::Installed;
                    self.view.status_text = if self.view.opt_launch_after {
                        String::from("Installed cleanly! Nyxibel Notch is now running.")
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

fn render_setup_scene(
    view: &SetupViewState,
    ctx: &mut D2dContext,
    rt: &ID2D1RenderTarget,
    res: &PaintResources,
) -> Vec<(RectF, SetupAction)> {
    let mut hits = Vec::new();
    let mut canvas = PaintCanvas::new(ctx, rt, res);

    let bg = ColorF::from_rgba8(31, 31, 31, 255);
    let card = ColorF::from_rgba8(40, 40, 40, 255);
    let card_border = ColorF::from_rgba8(58, 58, 58, 255);
    let subtle_btn = ColorF::from_rgba8(48, 48, 48, 255);
    let subtle_hover = ColorF::from_rgba8(60, 60, 60, 255);
    let danger_bg = ColorF::from_rgba8(64, 34, 34, 255);
    let danger_hover = ColorF::from_rgba8(84, 42, 42, 255);
    let divider = ColorF::from_rgba8(255, 255, 255, 18);

    canvas.clear(bg);

    let pad = 22.0;
    let inner_w = LOGICAL_W - pad * 2.0;

    // 1. Header
    canvas.fill_rrect(pad, 20.0, 40.0, 40.0, 10.0, card);
    canvas.stroke_rrect(pad + 0.5, 20.5, 39.0, 39.0, 10.0, 1.0, card_border);
    canvas.fill_rrect(pad + 11.0, 35.0, 4.0, 12.0, 2.0, view.accent);
    canvas.fill_rrect(pad + 18.0, 29.0, 4.0, 22.0, 2.0, view.accent);
    canvas.fill_rrect(pad + 25.0, 33.0, 4.0, 16.0, 2.0, view.accent);

    canvas.draw_text("Nyxibel Setup", pad + 52.0, 20.0, 17.5, true, (245, 245, 245), 1.0);
    let sub = format!(
        "v{}  ·  Native GPU Notch · Audio, EQ, BT, Calendar & System",
        env!("CARGO_PKG_VERSION")
    );
    canvas.draw_text(&sub, pad + 52.0, 44.0, 11.2, false, (162, 162, 162), 1.0);

    // 2. Destination Card
    let card_y = 78.0;
    let card_h = 56.0;
    canvas.fill_rrect(pad, card_y, inner_w, card_h, 8.0, card);
    canvas.stroke_rrect(pad + 0.5, card_y + 0.5, inner_w - 1.0, card_h - 1.0, 8.0, 1.0, card_border);
    canvas.draw_text(
        "Install location (Current User)",
        pad + 12.0,
        card_y + 8.5,
        10.8,
        true,
        (156, 156, 156),
        1.0,
    );
    let disp_path = truncate_middle(&view.install_path_display, 54);
    canvas.draw_text(&disp_path, pad + 12.0, card_y + 27.5, 11.6, false, (236, 236, 236), 1.0);

    // 3. Interactive Win11 Checkboxes
    let disabled = view.phase == SetupPhase::Busy || view.phase == SetupPhase::Installed;
    let opts = [
        (
            view.opt_start_menu,
            "Create Start Menu shortcut",
            SetupAction::ToggleStartMenu,
        ),
        (
            view.opt_autostart,
            "Launch automatically at Windows startup",
            SetupAction::ToggleAutostart,
        ),
        (
            view.opt_launch_after,
            "Launch Nyxibel after setup finishes",
            SetupAction::ToggleLaunchAfter,
        ),
    ];

    for (i, (checked, label, action)) in opts.iter().enumerate() {
        let cy = 150.0 + i as f32 * 31.0;
        let row = RectF::new(pad, cy, inner_w, 26.0);
        let hov = !disabled && is_hovered(&row, view.mouse_logical);

        if hov {
            canvas.fill_rrect(
                row.x - 6.0,
                row.y,
                row.w + 12.0,
                row.h,
                6.0,
                ColorF::from_rgba8(44, 44, 44, 255),
            );
        }

        let bx = pad + 2.0;
        let by = cy + 4.0;
        let bs = 18.0;
        if *checked {
            canvas.fill_rrect(
                bx,
                by,
                bs,
                bs,
                4.5,
                if disabled {
                    view.accent.with_alpha(0.5)
                } else {
                    view.accent
                },
            );
            canvas.stroke_path(
                (bx + bs * 0.24, by + bs * 0.52),
                false,
                2.1,
                ColorF::from_rgba8(18, 18, 18, 255),
                |sink| unsafe {
                    sink.AddLine(D2D_POINT_2F {
                        x: bx + bs * 0.44,
                        y: by + bs * 0.72,
                    });
                    sink.AddLine(D2D_POINT_2F {
                        x: bx + bs * 0.78,
                        y: by + bs * 0.30,
                    });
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
                ColorF::from_rgba8(120, 120, 120, 255),
            );
        }

        canvas.draw_text(
            label,
            pad + 28.0,
            cy + 4.8,
            12.0,
            false,
            if disabled {
                (145, 145, 145)
            } else {
                (236, 236, 236)
            },
            1.0,
        );

        if !disabled {
            hits.push((row, *action));
        }
    }

    // 4. Status Bar & Progress Indicator
    let status_y = 252.0;
    let status_col = match view.phase {
        SetupPhase::Installed => view.accent_rgb,
        SetupPhase::Error => (255, 110, 110),
        SetupPhase::Uninstalled => (210, 210, 210),
        _ => (160, 160, 160),
    };
    let status_clipped = truncate_end(&view.status_text, 62);
    canvas.draw_text(&status_clipped, pad, status_y, 11.2, false, status_col, 1.0);

    let bar_y = status_y + 20.0;
    canvas.fill_rrect(pad, bar_y, inner_w, 3.5, 1.75, ColorF::from_rgba8(54, 54, 54, 255));
    let frac = match view.phase {
        SetupPhase::Ready => 0.0,
        SetupPhase::Busy => 0.55,
        SetupPhase::Installed | SetupPhase::Uninstalled | SetupPhase::Error => 1.0,
    };
    if frac > 0.0 {
        let col = if view.phase == SetupPhase::Error {
            ColorF::from_rgba8(230, 95, 95, 255)
        } else {
            view.accent
        };
        canvas.fill_rrect(pad, bar_y, inner_w * frac, 3.5, 1.75, col);
    }

    canvas.fill_rrect(0.0, 286.0, LOGICAL_W, 1.0, 0.0, divider);

    // 5. Bottom Action Buttons
    let btn_y = 298.0;
    let btn_h = 32.0;

    if view.already_installed && view.phase == SetupPhase::Ready {
        let uninst_btn = RectF::new(pad, btn_y, 96.0, btn_h);
        let hov = is_hovered(&uninst_btn, view.mouse_logical);
        canvas.fill_rrect(
            uninst_btn.x,
            uninst_btn.y,
            uninst_btn.w,
            uninst_btn.h,
            6.0,
            if hov { danger_hover } else { danger_bg },
        );
        let ul = "Uninstall";
        let uw = canvas.measure_text(ul, 12.0, false);
        canvas.draw_text(
            ul,
            uninst_btn.x + (uninst_btn.w - uw) * 0.5,
            uninst_btn.y + 7.8,
            12.0,
            false,
            (255, 145, 145),
            1.0,
        );
        hits.push((uninst_btn, SetupAction::Uninstall));
    }

    let primary_btn = RectF::new(LOGICAL_W - pad - 112.0, btn_y, 112.0, btn_h);
    let close_btn = RectF::new(primary_btn.x - 94.0, btn_y, 84.0, btn_h);

    let close_hov = view.phase != SetupPhase::Busy && is_hovered(&close_btn, view.mouse_logical);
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
    let cw = canvas.measure_text(close_lbl, 12.0, false);
    canvas.draw_text(
        close_lbl,
        close_btn.x + (close_btn.w - cw) * 0.5,
        close_btn.y + 7.8,
        12.0,
        false,
        (225, 225, 225),
        1.0,
    );
    if view.phase != SetupPhase::Busy {
        hits.push((close_btn, SetupAction::Close));
    }

    let pri_lbl = match view.phase {
        SetupPhase::Busy => "Working...",
        SetupPhase::Installed | SetupPhase::Uninstalled => "Finish",
        SetupPhase::Ready | SetupPhase::Error => {
            if view.already_installed {
                "Update"
            } else {
                "Install"
            }
        }
    };
    let pri_hov = view.phase != SetupPhase::Busy && is_hovered(&primary_btn, view.mouse_logical);
    let fill = if view.phase == SetupPhase::Busy {
        view.accent.with_alpha(0.55)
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
    canvas.fill_rrect(primary_btn.x, primary_btn.y, primary_btn.w, primary_btn.h, 6.0, fill);
    let pw = canvas.measure_text(pri_lbl, 12.2, true);
    canvas.draw_text(
        pri_lbl,
        primary_btn.x + (primary_btn.w - pw) * 0.5,
        primary_btn.y + 7.6,
        12.2,
        true,
        (18, 18, 18),
        1.0,
    );
    if view.phase != SetupPhase::Busy {
        hits.push((primary_btn, SetupAction::InstallOrFinish));
    }

    hits
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    if let Some(pos) = args.iter().position(|a| a == "--preview-png") {
        if let Some(out_path) = args.get(pos + 1) {
            if let Ok(mut app) = SetupApp::new(HWND::default(), 1.5) {
                app.save_preview_png(Path::new(out_path));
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

        // Native dark titlebar on both Windows 10 (1809+) and Windows 11 + Win11 rounded corners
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
