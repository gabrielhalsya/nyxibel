use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed, ManuallyDrop};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, COLORREF, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1RenderTarget,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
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
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, IDXGISwapChain2, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateRectRgn, DeleteDC, DeleteObject,
    GetDC, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject,
    SetWindowRgn, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnDemand, WICBitmapLockRead, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Power::{
    RegisterPowerSettingNotification, UnregisterPowerSettingNotification, HPOWERNOTIFY,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, RegisterHotKey, ReleaseCapture, SetCapture, SetFocus,
    TrackMouseEvent, UnregisterHotKey, MOD_ALT, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW, NIM_MODIFY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsZoomed, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, UpdateLayeredWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    DEVICE_NOTIFY_WINDOW_HANDLE, GWLP_USERDATA, GWL_EXSTYLE,
    HICON, HTCLIENT, HTTRANSPARENT,
    ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, WM_SETICON, WM_SETTINGCHANGE, SendMessageW,
    IDC_ARROW, IDC_HAND, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG,
    SM_CXSCREEN, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, ULW_ALPHA,
    WM_APP, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST,
    WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMECHANGE, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::config::{is_autostart_enabled, set_autostart_enabled, UserConfig};
use crate::core::audio::AudioController;
use crate::core::bluetooth::{
    pair_new_bluetooth_device_worker, scan_nearby_unpaired_bt_devices,
    set_bluetooth_device_connected, set_bt_radio_enabled_worker,
};
use crate::core::brightness::{
    query_brightness_snapshot, set_screen_brightness, BrightnessSnapshot,
};
use crate::core::equalizer::{unmute_all_sessions_recovery, EqController, EQ_PRESET_GAINS};
use crate::core::policy_config::{set_default_input_device, set_default_output_device};
use crate::core::system::{
    configure_hotspot_credentials_worker, next_month, prev_month, query_battery_snapshot,
    query_hotspot_snapshot_worker, set_hotspot_enabled_worker, set_power_mode,
    toggle_battery_saver_verified, BatterySnapshot, HotspotSnapshot, LocalClock,
    SaverToggleResult, GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING,
    GUID_POWER_SAVING_STATUS,
};
use crate::core::wifi::{
    connect_wifi_network_worker, disconnect_wifi_worker, query_wifi_snapshot_worker,
    set_wifi_radio_enabled_worker, WifiSnapshot,
};
use crate::core::{BtConnectionState, DiscoveredBtDevice, SystemAudioSnapshot};
pub use crate::installer::{WINDOW_CLASS_NAME, WM_QUIT_INSTANCE};

use super::d2d::{D2dContext, PaintResources};
use super::renderer::{IslandRenderer, RenderState};
use super::{
    ActiveTab, FrameLayout, HitAction, IslandStage, LogicalRect, TextFieldFocus, WheelTarget,
};

const WM_ACTIVATE_MSG: u32 = 0x0006;
const WM_ACTIVATEAPP_MSG: u32 = 0x001C;
const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_TRAYICON: u32 = WM_APP + 10;
const WM_WORKER_EVENT: u32 = WM_APP + 11;
pub const WM_TOGGLE_FROM_SECOND_INSTANCE: u32 = WM_APP + 12;
const WM_VSYNC_TICK: u32 = WM_APP + 14;
const WM_FOCUS_LOST_CHECK: u32 = WM_APP + 15;

const HOTKEY_ID_TOGGLE: i32 = 1;
const HOTKEY_ID_ESC: i32 = 2;
const TIMER_IDLE_POLL: usize = 2;
const TIMER_EXPANDED_WATCH: usize = 3;

const MENU_TOGGLE: usize = 1001;
const MENU_PIN: usize = 1002;
const MENU_EQ_TOGGLE: usize = 1003;
const MENU_AUTOSTART: usize = 1005;
const MENU_RESET_POS: usize = 1006;
const MENU_SOUND_SETTINGS: usize = 1007;
const MENU_WIFI_SETTINGS: usize = 1008;
const MENU_BT_SETTINGS: usize = 1009;
const MENU_QUIT: usize = 1010;

const HR_D2DERR_RECREATE_TARGET: HRESULT = HRESULT(0x8899_000Cu32 as i32);
const HR_DXGI_ERROR_DEVICE_REMOVED: HRESULT = HRESULT(0x887A_0005u32 as i32);
const HR_DXGI_ERROR_DEVICE_RESET: HRESULT = HRESULT(0x887A_0007u32 as i32);
const CF_UNICODETEXT_FMT: u32 = 13;

/// Strict 5px drag threshold per specification: `> 5px` is drag, `<= 5px` is click.
#[inline]
pub fn exceeds_drag_threshold(dx: i32, dy: i32) -> bool {
    dx.abs() > 5 || dy.abs() > 5
}

/// Pure focus-loss policy: Expanded mode auto-minimizes to Notch whenever foreground moves to
/// another window (or changes away from the initial foreground window if foreground lock prevented activation),
/// unless pinned open, in a context menu, or mid-drag.
#[inline]
pub fn should_auto_minimize_on_focus_change(
    stage: IslandStage,
    pinned: bool,
    in_context_menu: bool,
    is_dragging: bool,
    had_foreground: bool,
    self_hwnd: isize,
    initial_fg_hwnd: isize,
    current_fg_hwnd: isize,
) -> bool {
    if stage != IslandStage::Expanded || pinned || in_context_menu || is_dragging {
        return false;
    }
    if current_fg_hwnd == self_hwnd {
        return false;
    }
    if had_foreground {
        true
    } else {
        current_fg_hwnd != 0 && current_fg_hwnd != initial_fg_hwnd
    }
}

#[inline]
fn current_mouse_buttons_down() -> bool {
    unsafe {
        ((GetAsyncKeyState(0x01) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(0x02) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(0x04) as u16 & 0x8000) != 0)
    }
}

/// Clamps window horizontal coordinate `x` so the centered Notch/Control Center stays strictly inside `[mon_left, mon_right]`.
pub fn clamp_notch_x_to_monitor(
    desired_x: i32,
    canvas_phys_w: i32,
    active_panel_phys_w: i32,
    mon_left: i32,
    mon_right: i32,
) -> i32 {
    let inset = ((canvas_phys_w - active_panel_phys_w) / 2).max(0);
    let min_x = mon_left - inset;
    let max_x = (mon_right - active_panel_phys_w - inset).max(min_x);
    desired_x.clamp(min_x, max_x)
}

struct VsyncPacer {
    active: Arc<(Mutex<bool>, Condvar)>,
    quit: Arc<AtomicBool>,
    tick_pending: Arc<AtomicBool>,
    waitable_handle: Arc<AtomicIsize>,
    handle: Option<JoinHandle<()>>,
}

impl VsyncPacer {
    fn new(hwnd: HWND, waitable: HANDLE) -> Self {
        let active = Arc::new((Mutex::new(false), Condvar::new()));
        let quit = Arc::new(AtomicBool::new(false));
        let tick_pending = Arc::new(AtomicBool::new(false));
        let waitable_handle = Arc::new(AtomicIsize::new(waitable.0 as isize));

        let active_bg = Arc::clone(&active);
        let quit_bg = Arc::clone(&quit);
        let pending_bg = Arc::clone(&tick_pending);
        let waitable_bg = Arc::clone(&waitable_handle);
        let hwnd_raw = hwnd.0 as isize;

        let handle = thread::spawn(move || {
            while !quit_bg.load(Ordering::Relaxed) {
                {
                    let (lock, cvar) = &*active_bg;
                    let Ok(mut is_on) = lock.lock() else { break };
                    while !*is_on && !quit_bg.load(Ordering::Relaxed) {
                        let Ok(guard) = cvar.wait(is_on) else { return };
                        is_on = guard;
                    }
                }
                if quit_bg.load(Ordering::Relaxed) {
                    break;
                }

                let t0 = Instant::now();
                let wh = waitable_bg.load(Ordering::Acquire);
                unsafe {
                    if wh != 0 {
                        let _ = WaitForSingleObject(HANDLE(wh as *mut c_void), 25);
                    } else {
                        let _ = DwmFlush();
                    }
                }
                let elapsed = t0.elapsed();
                if elapsed < Duration::from_millis(4) {
                    thread::sleep(Duration::from_millis(7) - elapsed);
                }

                if !quit_bg.load(Ordering::Relaxed)
                    && pending_bg
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut c_void),
                            WM_VSYNC_TICK,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            }
        });

        Self {
            active,
            quit,
            tick_pending,
            waitable_handle,
            handle: Some(handle),
        }
    }

    fn set_waitable_handle(&self, h: HANDLE) {
        self.waitable_handle.store(h.0 as isize, Ordering::Release);
    }

    fn set_active(&self, on: bool) {
        let (lock, cvar) = &*self.active;
        if let Ok(mut guard) = lock.lock() {
            if *guard != on {
                *guard = on;
                if on {
                    cvar.notify_one();
                }
            }
        }
    }

    fn ack_tick(&self) {
        self.tick_pending.store(false, Ordering::Release);
    }
}

impl Drop for VsyncPacer {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        let (lock, cvar) = &*self.active;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
            cvar.notify_all();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct DirectCompBackend {
    _d3d_device: ID3D11Device,
    swapchain: IDXGISwapChain1,
    _d2d_device: ID2D1Device,
    d2d_dc: ID2D1DeviceContext,
    target_bmp: ID2D1Bitmap1,
    res: PaintResources,
    _dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    waitable_handle: HANDLE,
}

impl Drop for DirectCompBackend {
    fn drop(&mut self) {
        unsafe {
            self.d2d_dc.SetTarget(None);
            if !self.waitable_handle.0.is_null() {
                let _ = CloseHandle(self.waitable_handle);
            }
        }
    }
}

struct WicLayeredBackend {
    wic_bmp: IWICBitmap,
    rt: ID2D1RenderTarget,
    res: PaintResources,
    mem_dc: HDC,
    dib_bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    dib_ptr: *mut u8,
    phys_w: i32,
    phys_h: i32,
}

impl Drop for WicLayeredBackend {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.dib_bitmap);
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

enum PresentBackend {
    DirectComp(DirectCompBackend),
    WicLayered(WicLayeredBackend),
}

impl PresentBackend {
    fn create(
        hwnd: HWND,
        ctx: &D2dContext,
        phys_w: i32,
        phys_h: i32,
        scale: f32,
    ) -> Result<Self, String> {
        if let Ok(dc) = Self::try_create_direct_comp(hwnd, ctx, phys_w, phys_h, scale) {
            return Ok(PresentBackend::DirectComp(dc));
        }

        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let new_ex = (ex & !WS_EX_NOREDIRECTIONBITMAP.0) | WS_EX_LAYERED.0;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex as isize);
            let _ = SetWindowRgn(hwnd, None, false);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        let wic = Self::create_wic_layered(ctx, phys_w, phys_h, scale)?;
        Ok(PresentBackend::WicLayered(wic))
    }

    fn try_create_direct_comp(
        hwnd: HWND,
        ctx: &D2dContext,
        phys_w: i32,
        phys_h: i32,
        scale: f32,
    ) -> Result<DirectCompBackend, String> {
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
            let mut d3d_opt: Option<ID3D11Device> = None;
            let hw_ok = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_opt),
                None,
                None,
            )
            .is_ok();

            if !hw_ok || d3d_opt.is_none() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_opt),
                    None,
                    None,
                )
                .map_err(|e| format!("D3D11CreateDevice (HW+WARP) failed: {}", e))?;
            }

            let d3d_device = d3d_opt.ok_or_else(|| String::from("D3D11 device was None"))?;
            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("Cast IDXGIDevice failed: {}", e))?;
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("GetAdapter failed: {}", e))?;
            let dxgi_factory: IDXGIFactory2 = adapter
                .GetParent()
                .map_err(|e| format!("GetParent IDXGIFactory2 failed: {}", e))?;

            let mut desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: phys_w.max(1) as u32,
                Height: phys_h.max(1) as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            };

            let (swapchain, has_waitable) =
                match dxgi_factory.CreateSwapChainForComposition(&d3d_device, &desc, None) {
                    Ok(sc) => (sc, true),
                    Err(_) => {
                        desc.Flags = 0;
                        let sc = dxgi_factory
                            .CreateSwapChainForComposition(&d3d_device, &desc, None)
                            .map_err(|e| format!("CreateSwapChainForComposition failed: {}", e))?;
                        (sc, false)
                    }
                };

            let waitable_handle = if has_waitable {
                if let Ok(sc2) = swapchain.cast::<IDXGISwapChain2>() {
                    let _ = sc2.SetMaximumFrameLatency(1);
                    sc2.GetFrameLatencyWaitableObject()
                } else {
                    HANDLE::default()
                }
            } else {
                HANDLE::default()
            };

            let d2d_device = ctx
                .d2d_factory
                .CreateDevice(&dxgi_device)
                .map_err(|e| format!("ID2D1Factory1::CreateDevice failed: {}", e))?;
            let d2d_dc = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext failed: {}", e))?;

            let dpi = 96.0 * scale;
            d2d_dc.SetDpi(dpi, dpi);
            d2d_dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            d2d_dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let surface: IDXGISurface = swapchain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain GetBuffer(0) failed: {}", e))?;
            let bmp_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let target_bmp = d2d_dc
                .CreateBitmapFromDxgiSurface(&surface, Some(&bmp_props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {}", e))?;

            let rt_base: ID2D1RenderTarget = d2d_dc
                .cast()
                .map_err(|e| format!("Cast ID2D1RenderTarget failed: {}", e))?;
            let res = PaintResources::new(&rt_base, &ctx.d2d_factory)?;

            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("DCompositionCreateDevice failed: {}", e))?;
            let dcomp_target = dcomp_device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd failed: {}", e))?;
            let dcomp_visual = dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {}", e))?;
            dcomp_visual
                .SetContent(&swapchain)
                .map_err(|e| format!("Visual::SetContent failed: {}", e))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|e| format!("Target::SetRoot failed: {}", e))?;
            dcomp_device
                .Commit()
                .map_err(|e| format!("DComp Commit failed: {}", e))?;

            Ok(DirectCompBackend {
                _d3d_device: d3d_device,
                swapchain,
                _d2d_device: d2d_device,
                d2d_dc,
                target_bmp,
                res,
                _dcomp_device: dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                waitable_handle,
            })
        }
    }

    fn create_wic_layered(
        ctx: &D2dContext,
        phys_w: i32,
        phys_h: i32,
        scale: f32,
    ) -> Result<WicLayeredBackend, String> {
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("WIC factory failed: {}", e))?;
            let wic_bmp = wic
                .CreateBitmap(
                    phys_w.max(1) as u32,
                    phys_h.max(1) as u32,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnDemand,
                )
                .map_err(|e| format!("WIC CreateBitmap failed: {}", e))?;

            let dpi = 96.0 * scale;
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = ctx
                .d2d_factory
                .CreateWicBitmapRenderTarget(&wic_bmp, &rt_props)
                .map_err(|e| format!("CreateWicBitmapRenderTarget failed: {}", e))?;
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let res = PaintResources::new(&rt, &ctx.d2d_factory)?;

            let screen_dc = GetDC(None);
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: phys_w,
                    biHeight: -phys_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..zeroed()
                },
                ..zeroed()
            };
            let mut dib_bits: *mut c_void = std::ptr::null_mut();
            let dib_bitmap =
                CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut dib_bits, None, 0)
                    .map_err(|e| format!("CreateDIBSection failed: {}", e))?;
            let old_obj = SelectObject(mem_dc, dib_bitmap);
            ReleaseDC(None, screen_dc);

            Ok(WicLayeredBackend {
                wic_bmp,
                rt,
                res,
                mem_dc,
                dib_bitmap,
                old_obj,
                dib_ptr: dib_bits as *mut u8,
                phys_w,
                phys_h,
            })
        }
    }

    fn waitable_handle(&self) -> HANDLE {
        match self {
            PresentBackend::DirectComp(dc) => dc.waitable_handle,
            PresentBackend::WicLayered(_) => HANDLE::default(),
        }
    }

    fn is_direct_comp(&self) -> bool {
        matches!(self, PresentBackend::DirectComp(_))
    }
}

#[derive(Clone, Debug)]
enum ClickActionAfterDrag {
    None,
    TogglePanel,
    OpenCalendarTab,
    CollapsePanel,
}

#[derive(Clone, Debug)]
enum DragTarget {
    MasterOutput(LogicalRect),
    MasterMic(LogicalRect),
    App { key: String, track: LogicalRect },
    EqBand { band: usize, track: LogicalRect },
    Brightness(LogicalRect),
    MoveNotch {
        start_screen_x: i32,
        start_screen_y: i32,
        orig_win_x: i32,
        click_action: ClickActionAfterDrag,
        right_button: bool,
        did_drag: bool,
    },
}

enum WorkerEvent {
    // Wi-Fi
    WifiQueried { gen: u64, snap: WifiSnapshot },
    WifiOpDone { gen: u64, res: Result<WifiSnapshot, String> },
    // Bluetooth
    BtDeviceDone(String),
    BtRadioDone,
    BtScanUpdate(Vec<DiscoveredBtDevice>),
    BtScanDone,
    BtPairDone { id: String, result: Result<String, String> },
    // Hotspot
    HotspotQueried { gen: u64, snap: HotspotSnapshot },
    HotspotOpDone(Result<HotspotSnapshot, String>),
    // Battery Saver (verified off-UI thread so 160ms verify sleep never blocks UI!)
    BatterySaverDone(SaverToggleResult),
}

struct AppShell {
    hwnd: HWND,
    vsync: VsyncPacer,
    config: UserConfig,
    autostart_enabled: bool,

    // Window position & GPU/fallback Direct2D renderer
    win_x: i32,
    win_y: i32,
    renderer: IslandRenderer,
    backend: PresentBackend,
    last_rgn_rect: Option<(i32, i32, i32, i32)>,
    power_notifies: Vec<HPOWERNOTIFY>,

    // Core subsystems
    audio: AudioController,
    eq: EqController,
    snapshot: SystemAudioSnapshot,
    wifi: WifiSnapshot,
    wifi_req_gen: u64,
    wifi_last_scan: Option<Instant>,
    wifi_selected_ssid: Option<String>,
    wifi_pass_input: String,
    wifi_show_pass: bool,
    wifi_connect_cancel: Arc<AtomicBool>,
    clock: LocalClock,
    cal_view_year: i32,
    cal_view_month: u32,
    battery: BatterySnapshot,
    brightness: BrightnessSnapshot,
    hotspot: HotspotSnapshot,
    hotspot_req_gen: u64,
    hotspot_last_query: Option<Instant>,
    hotspot_ssid_input: String,
    hotspot_pass_input: String,
    hotspot_show_pass: bool,
    text_focus: TextFieldFocus,
    caret_visible: bool,
    layout: FrameLayout,

    // 2-stage Apple Notch animated state (Compact <-> Expanded)
    stage: IslandStage,
    esc_hotkey_registered: bool,
    cur_w: f32,
    cur_h: f32,
    cur_r: f32,
    cur_opacity: f32,
    compact_alpha: f32,
    expanded_alpha: f32,
    tab_indicator_pos: f32,
    switch_anims: HashMap<String, f32>,
    fg_fullscreen_or_maximized: bool,
    last_tick: Instant,
    last_device_refresh: Instant,
    last_audio_poll: Instant,
    last_compact_audio_check: Instant,
    last_battery_fallback_poll: Instant,
    prev_outside_click_down: bool,
    expanded_had_foreground: bool,
    expanded_initial_fg: HWND,
    in_context_menu: bool,
    last_external_collapse: Option<Instant>,

    // Interaction state (ZERO hover expansion!)
    active_tab: ActiveTab,
    scroll_offset: usize,
    mouse_logical: Option<(f32, f32)>,
    tracking_mouse_leave: bool,
    stage_changed_at: Instant,
    dragging: Option<DragTarget>,

    // Async worker channel
    pending_bt: HashMap<String, BtConnectionState>,
    bt_radio_busy: bool,
    bt_scanning: bool,
    bt_scan_stop: Arc<AtomicBool>,
    discovered_bt: Vec<DiscoveredBtDevice>,
    worker_tx: Sender<WorkerEvent>,
    worker_rx: Receiver<WorkerEvent>,

    // System tray
    tray_icon: HICON,
    window_icon: HICON,
    apps_light_theme: bool,
    system_light_theme: bool,
    taskbar_created_msg: u32,
}

impl AppShell {
    unsafe fn new(
        hwnd: HWND,
        mut renderer: IslandRenderer,
        mut config: UserConfig,
        win_x: i32,
        win_y: i32,
    ) -> Result<Self, String> {
        let (phys_w, phys_h) = renderer.physical_size();
        let backend = PresentBackend::create(hwnd, &renderer.ctx, phys_w, phys_h, renderer.scale)?;

        if config.eq_crash_guard {
            unmute_all_sessions_recovery();
            config.eq_crash_guard = false;
            config.save();
        }

        let mut eq = EqController::new(config.eq_gains);
        if config.eq_enabled {
            config.eq_crash_guard = true;
            config.save();
            eq.set_enabled(true);
        }

        let (worker_tx, worker_rx) = channel();
        let pending_bt = HashMap::new();
        let audio = AudioController::new();

        // Lightweight startup snapshot ONLY for collapsed Apple Notch (NO Wi-Fi/BT/Hotspot scanning!)
        let mut snapshot = SystemAudioSnapshot::default();
        if let Some((kind, name, muted)) = AudioController::query_active_output_kind_only() {
            snapshot.active_output_kind = kind;
            snapshot.active_output_name = name;
            snapshot.master_muted = muted;
        }

        let clock = LocalClock::now();
        let battery = query_battery_snapshot(false);
        let brightness = BrightnessSnapshot::default();
        let wifi = WifiSnapshot::default();
        let hotspot = HotspotSnapshot::default();
        let active_tab = ActiveTab::from_index(config.last_tab);

        let fg_fs = is_foreground_fullscreen_or_maximized(hwnd);
        let init_opacity = if fg_fs { 0.56 } else { 0.98 };

        let cur_w = renderer.compact_target_width(&clock, battery.has_battery);
        let cur_h = renderer.theme.compact_h;
        let cur_r = renderer.theme.compact_radius;

        let mut switch_anims = HashMap::new();
        seed_switch_anims(
            &mut switch_anims,
            &snapshot,
            wifi.radio_on,
            config.eq_enabled,
            battery.saver_on,
            hotspot.is_on,
        );

        let (apps_light_theme, system_light_theme) = super::d2d::query_windows_light_theme();
        let tray_px = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
        let win_px = GetSystemMetrics(SM_CXICON).clamp(32, 64);
        let tray_icon = super::d2d::create_nyxibel_hicon(tray_px, system_light_theme, false);
        let window_icon = super::d2d::create_nyxibel_hicon(win_px, apps_light_theme, true);
        if !window_icon.0.is_null() {
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(window_icon.0 as isize));
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(window_icon.0 as isize));
        }
        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let autostart_enabled = is_autostart_enabled();
        let vsync = VsyncPacer::new(hwnd, backend.waitable_handle());

        // Event-driven OS power/battery notifications (zero aggressive polling!)
        let mut power_notifies = Vec::new();
        for guid in [
            GUID_POWER_SAVING_STATUS,
            GUID_ACDC_POWER_SOURCE,
            GUID_BATTERY_PERCENTAGE_REMAINING,
        ] {
            if let Ok(h) = RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &guid,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ) {
                power_notifies.push(h);
            }
        }

        let mut shell = Self {
            hwnd,
            vsync,
            config,
            autostart_enabled,
            win_x,
            win_y,
            renderer,
            backend,
            last_rgn_rect: None,
            power_notifies,
            audio,
            eq,
            snapshot,
            wifi,
            wifi_req_gen: 0,
            wifi_last_scan: None,
            wifi_selected_ssid: None,
            wifi_pass_input: String::new(),
            wifi_show_pass: false,
            wifi_connect_cancel: Arc::new(AtomicBool::new(false)),
            clock,
            cal_view_year: clock.year,
            cal_view_month: clock.month,
            battery,
            brightness,
            hotspot,
            hotspot_req_gen: 0,
            hotspot_last_query: None,
            hotspot_ssid_input: String::new(),
            hotspot_pass_input: String::new(),
            hotspot_show_pass: false,
            text_focus: TextFieldFocus::None,
            caret_visible: true,
            layout: FrameLayout::default(),
            stage: IslandStage::Compact,
            esc_hotkey_registered: false,
            cur_w,
            cur_h,
            cur_r,
            cur_opacity: init_opacity,
            compact_alpha: 1.0,
            expanded_alpha: 0.0,
            tab_indicator_pos: active_tab.index() as f32,
            switch_anims,
            fg_fullscreen_or_maximized: fg_fs,
            last_tick: Instant::now(),
            last_device_refresh: Instant::now() - Duration::from_secs(10),
            last_audio_poll: Instant::now() - Duration::from_secs(10),
            last_compact_audio_check: Instant::now(),
            last_battery_fallback_poll: Instant::now(),
            prev_outside_click_down: false,
            expanded_had_foreground: false,
            expanded_initial_fg: HWND::default(),
            in_context_menu: false,
            last_external_collapse: None,
            active_tab,
            scroll_offset: 0,
            mouse_logical: None,
            tracking_mouse_leave: false,
            stage_changed_at: Instant::now(),
            dragging: None,
            pending_bt,
            bt_radio_busy: false,
            bt_scanning: false,
            bt_scan_stop: Arc::new(AtomicBool::new(false)),
            discovered_bt: Vec::new(),
            worker_tx,
            worker_rx,
            tray_icon,
            window_icon,
            apps_light_theme,
            system_light_theme,
            taskbar_created_msg,
        };

        let init_rect = shell.renderer.island_rect_for(cur_w, cur_h);
        shell.apply_hit_region(&init_rect);
        Ok(shell)
    }

    fn apply_hit_region(&mut self, logical_rect: &LogicalRect) {
        if !self.backend.is_direct_comp() {
            return;
        }
        let s = self.renderer.scale;
        let (phys_w, phys_h) = self.renderer.physical_size();
        let ear_pad = self.renderer.theme.notch_ear_r + 4.0;
        let l = (((logical_rect.x - ear_pad) * s).floor() as i32).clamp(0, phys_w);
        let t = ((logical_rect.y * s).floor() as i32).clamp(0, phys_h);
        let r = (((logical_rect.x + logical_rect.w + ear_pad) * s).ceil() as i32).clamp(0, phys_w);
        let b = (((logical_rect.y + logical_rect.h + 5.0) * s).ceil() as i32).clamp(0, phys_h);
        let next = (l, t, r, b);
        if self.last_rgn_rect == Some(next) {
            return;
        }
        unsafe {
            let hrgn = CreateRectRgn(l, t, r, b);
            if !hrgn.0.is_null() {
                if SetWindowRgn(self.hwnd, hrgn, false) == 0 {
                    let _ = DeleteObject(hrgn);
                } else {
                    self.last_rgn_rect = Some(next);
                }
            }
        }
    }

    fn set_esc_hotkey(&mut self, enable: bool) {
        if self.esc_hotkey_registered == enable {
            return;
        }
        unsafe {
            if enable {
                let _ = RegisterHotKey(self.hwnd, HOTKEY_ID_ESC, MOD_NOREPEAT, 0x1B); // VK_ESCAPE
            } else {
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_ID_ESC);
            }
        }
        self.esc_hotkey_registered = enable;
    }

    /// Enables normal Win32 foreground activation while Expanded (so Windows delivers instant
    /// `WM_ACTIVATE(WA_INACTIVE)` / `WM_ACTIVATEAPP(0)` when clicking another app or pressing Alt+Tab),
    /// and restores `WS_EX_NOACTIVATE` when collapsed back to the top Notch.
    fn set_window_activatable(&self, activatable: bool) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32;
            let new_ex = if activatable {
                ex & !WS_EX_NOACTIVATE.0
            } else {
                ex | WS_EX_NOACTIVATE.0
            };
            if new_ex != ex {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, new_ex as isize);
            }
            if activatable {
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetFocus(self.hwnd);
            }
        }
    }

    fn collapse_from_external_focus(&mut self) {
        if self.stage == IslandStage::Expanded {
            self.last_external_collapse = Some(Instant::now());
            self.set_stage(IslandStage::Compact);
        }
    }

    fn on_focus_lost_check(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        if fg == self.hwnd {
            self.expanded_had_foreground = true;
            return;
        }
        if should_auto_minimize_on_focus_change(
            self.stage,
            self.config.pinned,
            self.in_context_menu,
            self.dragging.is_some(),
            true,
            self.hwnd.0 as isize,
            self.expanded_initial_fg.0 as isize,
            fg.0 as isize,
        ) {
            self.collapse_from_external_focus();
        }
    }

    fn on_expanded_focus_watch(&mut self) {
        if self.stage != IslandStage::Expanded {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_EXPANDED_WATCH);
            }
            return;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg == self.hwnd {
            self.expanded_had_foreground = true;
        } else if should_auto_minimize_on_focus_change(
            self.stage,
            self.config.pinned,
            self.in_context_menu,
            self.dragging.is_some(),
            self.expanded_had_foreground,
            self.hwnd.0 as isize,
            self.expanded_initial_fg.0 as isize,
            fg.0 as isize,
        ) {
            self.collapse_from_external_focus();
            return;
        }

        self.check_outside_click_close();
    }

    /// Toggles keyboard input focus inside Wi-Fi / Hotspot fields while preserving Expanded activation.
    fn set_text_focus(&mut self, next: TextFieldFocus) {
        if self.text_focus == next {
            return;
        }
        let now_typing = next != TextFieldFocus::None;
        self.text_focus = next;
        self.caret_visible = true;

        if now_typing {
            self.set_window_activatable(true);
        } else if self.stage == IslandStage::Compact {
            self.set_window_activatable(false);
        }
        self.render_and_present();
    }

    fn wake_vsync(&mut self) {
        self.last_tick = Instant::now();
        self.vsync.set_active(true);
    }

    fn target_geometry(&mut self) -> (f32, f32, f32) {
        match self.stage {
            IslandStage::Compact => {
                let cw = self
                    .renderer
                    .compact_target_width(&self.clock, self.battery.has_battery);
                (
                    cw,
                    self.renderer.theme.compact_h,
                    self.renderer.theme.compact_radius,
                )
            }
            IslandStage::Expanded => {
                let (ew, eh) = self.renderer.expanded_target_size(
                    self.active_tab,
                    &self.snapshot,
                    &self.wifi,
                    self.wifi_selected_ssid.is_some(),
                    self.config.eq_drawer_open,
                    &self.hotspot,
                    &self.battery,
                    &self.brightness,
                );
                (ew, eh, self.renderer.theme.expanded_radius)
            }
        }
    }

    fn target_opacity(&self) -> f32 {
        if self.stage == IslandStage::Compact
            && self.dragging.is_none()
            && self.fg_fullscreen_or_maximized
        {
            0.56
        } else {
            0.98
        }
    }

    fn current_island_rect(&self) -> LogicalRect {
        self.renderer.island_rect_for(self.cur_w, self.cur_h)
    }

    /// Ensures the current monitor bounds always contain the active Notch / Expanded panel cleanly.
    fn clamp_to_current_monitor(&mut self, active_logical_w: f32) {
        let (phys_w, _) = self.renderer.physical_size();
        let panel_phys_w = ((active_logical_w + self.renderer.theme.notch_ear_r * 2.0)
            * self.renderer.scale)
            .ceil() as i32;
        let center_pt = POINT {
            x: self.win_x + phys_w / 2,
            y: self.win_y + 10,
        };
        unsafe {
            let hmon = MonitorFromPoint(center_pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let nx = clamp_notch_x_to_monitor(
                    self.win_x,
                    phys_w,
                    panel_phys_w,
                    mi.rcMonitor.left,
                    mi.rcMonitor.right,
                );
                let ny = mi.rcMonitor.top; // Always Apple-Notch flush to top bezel!
                if nx != self.win_x || ny != self.win_y {
                    self.move_window_to(nx, ny);
                }
            }
        }
    }

    /// Triggers lazy, tab-scoped asynchronous data loading ONLY for the active tab (Section 13).
    fn load_active_tab_data(&mut self, force: bool) {
        match self.active_tab {
            ActiveTab::Wifi => {
                let stale = self
                    .wifi_last_scan
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(8));
                if force || stale {
                    self.spawn_wifi_query(true);
                }
            }
            ActiveTab::MixerEq => {
                self.refresh_snapshot(false);
                if self.snapshot.outputs.is_empty() {
                    self.refresh_snapshot(true);
                }
                self.brightness = query_brightness_snapshot();
            }
            ActiveTab::DevicesBluetooth => {
                self.refresh_snapshot(true);
            }
            ActiveTab::Hotspot => {
                let stale = self
                    .hotspot_last_query
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(4));
                if force || stale {
                    self.spawn_hotspot_query();
                }
            }
            ActiveTab::Calendar => {
                self.clock = LocalClock::now();
                self.cal_view_year = self.clock.year;
                self.cal_view_month = self.clock.month;
            }
            ActiveTab::BatteryPower => {
                let prev_note = self.battery.saver_note.clone();
                self.battery = query_battery_snapshot(true);
                self.battery.saver_note = prev_note;
                self.brightness = query_brightness_snapshot();
            }
        }
    }

    fn set_stage(&mut self, next: IslandStage) {
        if self.stage == next {
            return;
        }
        if next == IslandStage::Compact {
            self.set_text_focus(TextFieldFocus::None);
            self.set_esc_hotkey(false);
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_EXPANDED_WATCH);
            }
            self.expanded_had_foreground = false;
            self.expanded_initial_fg = HWND::default();
            self.clear_wifi_password_state();
            if self.bt_scanning {
                self.bt_scan_stop.store(true, Ordering::Relaxed);
                self.bt_scanning = false;
            }
            self.mouse_logical = None;
            self.dragging = None;
        }

        self.stage = next;
        self.stage_changed_at = Instant::now();
        self.prev_outside_click_down = current_mouse_buttons_down();

        if next == IslandStage::Expanded {
            self.scroll_offset = 0;
            self.clock = LocalClock::now();
            self.set_esc_hotkey(true);
            self.load_active_tab_data(false);
            let (tw, th, _) = self.target_geometry();
            self.clamp_to_current_monitor(tw);
            let target_rect = self.renderer.island_rect_for(tw, th);
            self.apply_hit_region(&target_rect);

            // Activate Expanded flyout so clicking any other app or switching focus auto-minimizes to Notch!
            self.set_window_activatable(true);
            let fg = unsafe { GetForegroundWindow() };
            self.expanded_had_foreground = fg == self.hwnd;
            self.expanded_initial_fg = fg;
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_EXPANDED_WATCH, 40, None);
            }
        } else {
            // Restore non-activating top Notch style when collapsed
            self.set_window_activatable(false);

            // Restore saved X anchor cleanly if it was temporarily nudged for wide expanded tab
            if let Some(saved_x) = self.config.island_x {
                let (tw, _, _) = self.target_geometry();
                let (phys_w, _) = self.renderer.physical_size();
                let panel_w = ((tw + self.renderer.theme.notch_ear_r * 2.0) * self.renderer.scale)
                    .ceil() as i32;
                let center_pt = POINT {
                    x: saved_x + phys_w / 2,
                    y: self.win_y + 10,
                };
                unsafe {
                    let hmon = MonitorFromPoint(center_pt, MONITOR_DEFAULTTONEAREST);
                    let mut mi: MONITORINFO = zeroed();
                    mi.cbSize = size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                        let nx = clamp_notch_x_to_monitor(
                            saved_x,
                            phys_w,
                            panel_w,
                            mi.rcMonitor.left,
                            mi.rcMonitor.right,
                        );
                        self.move_window_to(nx, mi.rcMonitor.top);
                    }
                }
            }
        }

        self.wake_vsync();
    }

    fn select_tab(&mut self, tab: ActiveTab) {
        if self.active_tab != tab {
            self.set_text_focus(TextFieldFocus::None);
            self.clear_wifi_password_state();
            if self.active_tab == ActiveTab::DevicesBluetooth && self.bt_scanning {
                self.bt_scan_stop.store(true, Ordering::Relaxed);
                self.bt_scanning = false;
            }
            self.active_tab = tab;
            self.scroll_offset = 0;
            self.config.last_tab = tab.index() as u8;
            self.config.save();
        }
        self.load_active_tab_data(false);
        let (tw, th, _) = self.target_geometry();
        self.clamp_to_current_monitor(tw);
        let target_rect = self.renderer.island_rect_for(tw, th);
        self.apply_hit_region(&target_rect);
        self.wake_vsync();
    }

    fn toggle_expanded(&mut self) {
        if self.stage == IslandStage::Expanded {
            self.set_stage(IslandStage::Compact);
        } else {
            self.set_stage(IslandStage::Expanded);
        }
    }

    fn clear_wifi_password_state(&mut self) {
        self.wifi_selected_ssid = None;
        // Zeroize transient password characters in memory
        unsafe {
            for b in self.wifi_pass_input.as_bytes_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        self.wifi_pass_input.clear();
        self.wifi_show_pass = false;
    }

    fn refresh_snapshot(&mut self, include_devices_and_bt: bool) {
        if include_devices_and_bt {
            self.last_device_refresh = Instant::now();
        }
        self.last_audio_poll = Instant::now();
        let eq_vols = self.eq.eq_user_volumes_snapshot();
        self.snapshot = self.audio.capture_snapshot(
            include_devices_and_bt,
            Some(&self.snapshot),
            &self.pending_bt,
            self.bt_radio_busy,
            &eq_vols,
        );
    }

    fn recreate_backend_after_device_loss(&mut self) {
        let (phys_w, phys_h) = self.renderer.physical_size();
        self.vsync.set_waitable_handle(HANDLE::default());
        if let Ok(new_backend) = PresentBackend::create(
            self.hwnd,
            &self.renderer.ctx,
            phys_w,
            phys_h,
            self.renderer.scale,
        ) {
            self.vsync.set_waitable_handle(new_backend.waitable_handle());
            self.backend = new_backend;
            self.last_rgn_rect = None;
            let (tw, th, _) = self.target_geometry();
            let rect = self.renderer.island_rect_for(tw, th);
            self.apply_hit_region(&rect);
        }
    }

    fn handle_dpi_change(&mut self, new_dpi: u32) {
        if new_dpi == 0 {
            return;
        }
        let new_scale = new_dpi as f32 / 96.0;
        if (new_scale - self.renderer.scale).abs() < 0.01 {
            return;
        }
        self.renderer.scale = new_scale;
        let (phys_w, phys_h) = self.renderer.physical_size();
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                self.win_x,
                self.win_y,
                phys_w,
                phys_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        self.recreate_backend_after_device_loss();
        let (tw, _, _) = self.target_geometry();
        self.clamp_to_current_monitor(tw);
        self.render_and_present();
    }

    fn render_and_present(&mut self) {
        let state = RenderState {
            stage: self.stage,
            cur_w: self.cur_w,
            cur_h: self.cur_h,
            cur_r: self.cur_r,
            opacity: self.cur_opacity,
            compact_alpha: self.compact_alpha,
            expanded_alpha: self.expanded_alpha,
            tab_indicator_pos: self.tab_indicator_pos,
            pinned: self.config.pinned,
            active_tab: self.active_tab,
            scroll_offset: self.scroll_offset,
            mouse_logical: if self.stage == IslandStage::Expanded {
                self.mouse_logical
            } else {
                None
            },
            wifi: &self.wifi,
            wifi_selected_ssid: self.wifi_selected_ssid.as_deref(),
            wifi_pass_input: &self.wifi_pass_input,
            wifi_show_pass: self.wifi_show_pass,
            eq_drawer_open: self.config.eq_drawer_open,
            eq_enabled: self.config.eq_enabled,
            eq_unsupported_os: self.eq.is_loopback_unsupported(),
            eq_active_streams: self.eq.active_stream_count(),
            eq_gains: self.config.eq_gains,
            eq_preset: self.config.eq_preset,
            bt_scanning: self.bt_scanning,
            discovered_bt: &self.discovered_bt,
            hotspot: &self.hotspot,
            hotspot_ssid_input: &self.hotspot_ssid_input,
            hotspot_pass_input: &self.hotspot_pass_input,
            hotspot_show_pass: self.hotspot_show_pass,
            clock: self.clock,
            cal_view_year: self.cal_view_year,
            cal_view_month: self.cal_view_month,
            battery: &self.battery,
            brightness: &self.brightness,
            text_focus: self.text_focus,
            caret_visible: self.caret_visible,
            switch_anims: &self.switch_anims,
        };

        let mut need_recreate = false;

        match &self.backend {
            PresentBackend::DirectComp(dc) => unsafe {
                dc.d2d_dc.SetTarget(&dc.target_bmp);
                dc.d2d_dc.BeginDraw();
                if let Ok(rt_base) = dc.d2d_dc.cast::<ID2D1RenderTarget>() {
                    self.layout = self
                        .renderer
                        .render(&rt_base, &dc.res, &self.snapshot, &state);
                }
                let end_res = dc.d2d_dc.EndDraw(None, None);
                dc.d2d_dc.SetTarget(None);

                let present_hr = dc.swapchain.Present(1, DXGI_PRESENT(0));
                if let Err(err) = end_res {
                    if err.code() == HR_D2DERR_RECREATE_TARGET {
                        need_recreate = true;
                    }
                }
                if present_hr == HR_DXGI_ERROR_DEVICE_REMOVED
                    || present_hr == HR_DXGI_ERROR_DEVICE_RESET
                {
                    need_recreate = true;
                }
            },
            PresentBackend::WicLayered(wic) => unsafe {
                wic.rt.BeginDraw();
                self.layout = self
                    .renderer
                    .render(&wic.rt, &wic.res, &self.snapshot, &state);
                if wic.rt.EndDraw(None, None).is_ok() {
                    let rc = WICRect {
                        X: 0,
                        Y: 0,
                        Width: wic.phys_w,
                        Height: wic.phys_h,
                    };
                    if let Ok(lock) = wic.wic_bmp.Lock(&rc, WICBitmapLockRead.0 as u32) {
                        let mut buf_size = 0u32;
                        let mut data_ptr: *mut u8 = std::ptr::null_mut();
                        if lock.GetDataPointer(&mut buf_size, &mut data_ptr).is_ok()
                            && !data_ptr.is_null()
                        {
                            let expected = (wic.phys_w * wic.phys_h * 4) as usize;
                            let copy_len = expected.min(buf_size as usize);
                            std::ptr::copy_nonoverlapping(data_ptr, wic.dib_ptr, copy_len);
                        }
                    }
                    let pt_dst = POINT {
                        x: self.win_x,
                        y: self.win_y,
                    };
                    let sz = SIZE {
                        cx: wic.phys_w,
                        cy: wic.phys_h,
                    };
                    let pt_src = POINT { x: 0, y: 0 };
                    let blend = BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 255,
                        AlphaFormat: AC_SRC_ALPHA as u8,
                    };
                    let _ = UpdateLayeredWindow(
                        self.hwnd,
                        None,
                        Some(&pt_dst),
                        Some(&sz),
                        wic.mem_dc,
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    );
                }
            },
        }

        if need_recreate {
            self.recreate_backend_after_device_loss();
        }
    }

    fn move_window_to(&mut self, x: i32, y: i32) {
        self.win_x = x;
        self.win_y = y;
        if self.backend.is_direct_comp() {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    self.win_x,
                    self.win_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        } else {
            self.render_and_present();
        }
    }

    fn check_outside_click_close(&mut self) {
        if self.stage != IslandStage::Expanded
            || self.config.pinned
            || self.in_context_menu
            || self.dragging.is_some()
            || self.stage_changed_at.elapsed() < Duration::from_millis(60)
        {
            self.prev_outside_click_down = current_mouse_buttons_down();
            return;
        }
        let down = current_mouse_buttons_down();
        if down && !self.prev_outside_click_down {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt).is_ok() } {
                let lx = (pt.x - self.win_x) as f32 / self.renderer.scale;
                let ly = (pt.y - self.win_y) as f32 / self.renderer.scale;
                let (tw, th, _) = self.target_geometry();
                let mut r = self
                    .renderer
                    .island_rect_for(self.cur_w.max(tw), self.cur_h.max(th));
                let ear = self.renderer.theme.notch_ear_r;
                r.x -= ear;
                r.w += ear * 2.0;
                if !r.contains(lx, ly) {
                    self.collapse_from_external_focus();
                }
            }
        }
        self.prev_outside_click_down = down;
    }

    fn on_vsync_tick(&mut self) {
        self.vsync.ack_tick();

        let now = Instant::now();
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_tick = now;

        // 1. Click-outside dismissal (NEVER hover-triggered!)
        self.check_outside_click_close();

        // 2. Smooth critically-damped exponential transitions
        let (tw, th, tr) = self.target_geometry();
        let top = self.target_opacity();
        let t_compact = if self.stage == IslandStage::Compact { 1.0 } else { 0.0 };
        let t_expanded = if self.stage == IslandStage::Expanded { 1.0 } else { 0.0 };
        let t_tab = self.active_tab.index() as f32;

        let mut animating = false;
        animating |= step_exp(&mut self.cur_w, tw, 18.0, dt, 0.15);
        animating |= step_exp(&mut self.cur_h, th, 18.0, dt, 0.15);
        animating |= step_exp(&mut self.cur_r, tr, 18.0, dt, 0.12);
        animating |= step_exp(&mut self.cur_opacity, top, 14.0, dt, 0.003);
        animating |= step_exp(&mut self.compact_alpha, t_compact, 24.0, dt, 0.004);
        animating |= step_exp(&mut self.expanded_alpha, t_expanded, 22.0, dt, 0.004);
        animating |= step_exp(&mut self.tab_indicator_pos, t_tab, 22.0, dt, 0.003);

        let targets = collect_switch_targets(
            &self.snapshot,
            self.wifi.radio_on,
            self.config.eq_enabled,
            self.battery.saver_on,
            self.hotspot.is_on,
        );
        for (key, target_val) in targets {
            let entry = self.switch_anims.entry(key).or_insert(target_val);
            animating |= step_exp(entry, target_val, 24.0, dt, 0.004);
        }

        self.render_and_present();

        if !animating {
            let settled_rect = self.renderer.island_rect_for(tw, th);
            self.apply_hit_region(&settled_rect);
        }

        // Keep VSync parked at 0.00% GPU/CPU when not animating (outside click is watched smoothly via timer!)
        let needs_vsync = animating || self.dragging.is_some();
        if !needs_vsync {
            self.vsync.set_active(false);
        }
    }

    fn on_idle_poll(&mut self) {
        self.check_outside_click_close();

        let prev_fs = self.fg_fullscreen_or_maximized;
        self.fg_fullscreen_or_maximized = is_foreground_fullscreen_or_maximized(self.hwnd);

        let prev_clock = self.clock;
        self.clock = LocalClock::now();

        let mut caret_changed = false;
        if self.text_focus != TextFieldFocus::None {
            self.caret_visible = !self.caret_visible;
            caret_changed = true;
        }

        let mut state_changed = prev_fs != self.fg_fullscreen_or_maximized || caret_changed;

        if self.stage == IslandStage::Compact {
            // COLLAPSED LAZY MODE: ONLY time/date, lightweight active output icon, & event-driven battery!
            // ZERO Wi-Fi scans, ZERO BT discovery, ZERO Hotspot client enumeration, ZERO USB polling!
            if prev_clock.minute != self.clock.minute || prev_clock.day != self.clock.day {
                state_changed = true;
            }
            if self.last_compact_audio_check.elapsed() >= Duration::from_secs(2) {
                self.last_compact_audio_check = Instant::now();
                if let Some((kind, name, muted)) = AudioController::query_active_output_kind_only()
                {
                    if self.snapshot.active_output_kind != kind
                        || self.snapshot.master_muted != muted
                        || self.snapshot.active_output_name != name
                    {
                        self.snapshot.active_output_kind = kind;
                        self.snapshot.active_output_name = name;
                        self.snapshot.master_muted = muted;
                        state_changed = true;
                    }
                }
            }
            if self.last_battery_fallback_poll.elapsed() >= Duration::from_secs(30) {
                self.last_battery_fallback_poll = Instant::now();
                let next_bat = query_battery_snapshot(false);
                if next_bat.percent != self.battery.percent
                    || next_bat.charging != self.battery.charging
                    || next_bat.saver_on != self.battery.saver_on
                    || next_bat.has_battery != self.battery.has_battery
                {
                    self.battery = next_bat;
                    state_changed = true;
                }
            }
            if state_changed {
                let (tw, th, _) = self.target_geometry();
                if (tw - self.cur_w).abs() > 0.5 || prev_fs != self.fg_fullscreen_or_maximized {
                    self.wake_vsync();
                } else {
                    let r = self.renderer.island_rect_for(tw, th);
                    self.apply_hit_region(&r);
                    self.render_and_present();
                }
            }
        } else {
            // EXPANDED MODE: refresh ONLY the currently active tab's lightweight live state!
            match self.active_tab {
                ActiveTab::MixerEq => {
                    if self.dragging.is_none()
                        && self.last_audio_poll.elapsed() >= Duration::from_millis(650)
                    {
                        self.refresh_snapshot(false);
                        state_changed = true;
                    }
                }
                ActiveTab::DevicesBluetooth => {
                    if self.last_device_refresh.elapsed() >= Duration::from_secs(3) {
                        self.refresh_snapshot(true);
                        state_changed = true;
                    }
                }
                ActiveTab::Calendar => {
                    if prev_clock.second != self.clock.second {
                        state_changed = true;
                    }
                }
                ActiveTab::BatteryPower => {
                    if self.last_battery_fallback_poll.elapsed() >= Duration::from_secs(4) {
                        self.last_battery_fallback_poll = Instant::now();
                        let prev_note = self.battery.saver_note.clone();
                        let next_bat = query_battery_snapshot(false);
                        self.battery.percent = next_bat.percent;
                        self.battery.ac_plugged = next_bat.ac_plugged;
                        self.battery.charging = next_bat.charging;
                        self.battery.life_seconds = next_bat.life_seconds;
                        self.battery.saver_on = next_bat.saver_on;
                        self.battery.power_mode = next_bat.power_mode;
                        self.battery.saver_note = prev_note;
                        state_changed = true;
                    }
                }
                ActiveTab::Wifi | ActiveTab::Hotspot => {}
            }

            if state_changed {
                self.render_and_present();
            }
        }
    }

    fn on_power_broadcast(&mut self) {
        let prev_note = self.battery.saver_note.clone();
        let prev_design = self.battery.designed_capacity_mwh;
        let prev_full = self.battery.full_charged_capacity_mwh;
        let prev_cycles = self.battery.cycle_count;

        self.battery = query_battery_snapshot(false);
        // Preserve cached hardware health + clear stale blocked note if OS saver flipped externally!
        self.battery.designed_capacity_mwh = prev_design;
        self.battery.full_charged_capacity_mwh = prev_full;
        self.battery.cycle_count = prev_cycles;
        if self.battery.saver_on {
            self.battery.saver_note = None;
        } else {
            self.battery.saver_note = prev_note;
        }

        if self.stage == IslandStage::Expanded
            && matches!(self.active_tab, ActiveTab::BatteryPower | ActiveTab::MixerEq)
        {
            self.brightness = query_brightness_snapshot();
        }
        self.wake_vsync();
    }

    fn on_time_change(&mut self) {
        self.clock = LocalClock::now();
        self.cal_view_year = self.clock.year;
        self.cal_view_month = self.clock.month;
        self.wake_vsync();
    }

    fn hit_test_action(&self, lx: f32, ly: f32) -> Option<HitAction> {
        for hz in self.layout.hits.iter().rev() {
            if hz.rect.contains(lx, ly) {
                return Some(hz.action.clone());
            }
        }
        None
    }

    fn wheel_target_at(&self, lx: f32, ly: f32) -> Option<WheelTarget> {
        for wz in self.layout.wheels.iter().rev() {
            if wz.rect.contains(lx, ly) {
                return Some(wz.target.clone());
            }
        }
        None
    }

    fn update_cursor(&self, lx: f32, ly: f32) {
        let interactive =
            self.stage == IslandStage::Expanded && self.hit_test_action(lx, ly).is_some();
        unsafe {
            if let Ok(cur) = LoadCursorW(None, if interactive { IDC_HAND } else { IDC_ARROW }) {
                SetCursor(cur);
            }
        }
    }

    /// STRICT SECTION 4.1 COMPLIANCE:
    /// Hover on the collapsed Notch MUST do absolutely nothing (no expansion, no menus, no commands, no hover effects).
    /// Visual hover feedback is permitted ONLY on buttons/controls inside the Expanded Control Center.
    fn on_mouse_move(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.renderer.scale;
        let ly = py as f32 / self.renderer.scale;

        if let Some(drag) = self.dragging.clone() {
            self.handle_drag_move(drag, lx, ly);
            return;
        }

        if self.stage == IslandStage::Compact {
            // STRICT NO-OP on hover over collapsed Notch!
            return;
        }

        if !self.tracking_mouse_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_mouse_leave = true;
        }

        if self.current_island_rect().contains(lx, ly) {
            self.mouse_logical = Some((lx, ly));
            self.update_cursor(lx, ly);
            self.render_and_present();
        } else if self.mouse_logical.is_some() {
            self.mouse_logical = None;
            self.render_and_present();
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_mouse_leave = false;
        if self.stage == IslandStage::Expanded && self.mouse_logical.is_some() {
            self.mouse_logical = None;
            self.render_and_present();
        }
    }

    fn handle_drag_move(&mut self, drag: DragTarget, lx: f32, ly: f32) {
        match drag {
            DragTarget::MasterOutput(track) => {
                let v = track.normalized_x(lx);
                let _ = AudioController::set_master_volume(v);
                self.snapshot.master_volume = v;
                if self.snapshot.master_muted && v > 0.01 {
                    let _ = AudioController::set_master_mute(false);
                    self.snapshot.master_muted = false;
                }
                self.render_and_present();
            }
            DragTarget::MasterMic(track) => {
                let v = track.normalized_x(lx);
                let _ = AudioController::set_mic_volume(v);
                self.snapshot.mic_volume = v;
                if self.snapshot.mic_muted && v > 0.01 {
                    let _ = AudioController::set_mic_mute(false);
                    self.snapshot.mic_muted = false;
                }
                self.render_and_present();
            }
            DragTarget::App { key, track } => {
                let v = track.normalized_x(lx);
                if let Some(app) = self.snapshot.apps.iter_mut().find(|a| a.key == key) {
                    app.volume = v;
                    let handled_by_eq = self.eq.is_enabled()
                        && app.pid != 0
                        && self.eq.set_user_pid_volume(app.pid, v);
                    if !handled_by_eq {
                        let _ = self.audio.set_app_volume(&key, v);
                    }
                }
                self.render_and_present();
            }
            DragTarget::EqBand { band, track } => {
                if band < 5 {
                    let db = (track.normalized_y_up(ly) * 24.0 - 12.0).clamp(-12.0, 12.0);
                    let snapped = if db.abs() < 0.4 {
                        0.0
                    } else {
                        (db * 2.0).round() * 0.5
                    };
                    self.config.eq_gains[band] = snapped;
                    self.config.eq_preset = usize::MAX;
                    self.eq.set_gains(self.config.eq_gains);
                    self.render_and_present();
                }
            }
            DragTarget::Brightness(track) => {
                let pct = (track.normalized_x(lx) * 100.0).round().clamp(0.0, 100.0) as u8;
                if pct != self.brightness.percent {
                    self.brightness.percent = pct;
                    let _ = set_screen_brightness(pct, self.brightness.backend);
                    self.render_and_present();
                }
            }
            DragTarget::MoveNotch {
                start_screen_x,
                start_screen_y,
                orig_win_x,
                click_action,
                right_button,
                mut did_drag,
            } => {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt).is_ok() } {
                    let dx = pt.x - start_screen_x;
                    let dy = pt.y - start_screen_y;
                    if !did_drag && exceeds_drag_threshold(dx, dy) {
                        did_drag = true;
                    }
                    if did_drag {
                        // True Apple Notch multi-monitor drag: glides along top bezel (`rcMonitor.top`) of whichever monitor cursor is over!
                        let (phys_w, _) = self.renderer.physical_size();
                        let panel_phys_w = ((self.cur_w + self.renderer.theme.notch_ear_r * 2.0)
                            * self.renderer.scale)
                            .ceil() as i32;
                        unsafe {
                            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                            let mut mi: MONITORINFO = zeroed();
                            mi.cbSize = size_of::<MONITORINFO>() as u32;
                            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                                let desired_x = orig_win_x + dx;
                                let nx = clamp_notch_x_to_monitor(
                                    desired_x,
                                    phys_w,
                                    panel_phys_w,
                                    mi.rcMonitor.left,
                                    mi.rcMonitor.right,
                                );
                                let ny = mi.rcMonitor.top;
                                self.dragging = Some(DragTarget::MoveNotch {
                                    start_screen_x,
                                    start_screen_y,
                                    orig_win_x,
                                    click_action,
                                    right_button,
                                    did_drag,
                                });
                                self.move_window_to(nx, ny);
                            }
                        }
                    }
                }
            }
        }
    }

    fn begin_move_drag(&mut self, click_action: ClickActionAfterDrag, right_button: bool) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_ok() } {
            self.dragging = Some(DragTarget::MoveNotch {
                start_screen_x: pt.x,
                start_screen_y: pt.y,
                orig_win_x: self.win_x,
                click_action,
                right_button,
                did_drag: false,
            });
            unsafe { SetCapture(self.hwnd) };
        }
    }

    fn on_lbutton_down(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.renderer.scale;
        let ly = py as f32 / self.renderer.scale;
        if self.stage == IslandStage::Expanded {
            self.mouse_logical = Some((lx, ly));
        }

        let Some(action) = self.hit_test_action(lx, ly) else {
            self.set_text_focus(TextFieldFocus::None);
            return;
        };

        if !matches!(
            action,
            HitAction::FocusWifiPassword
                | HitAction::ToggleShowWifiPass
                | HitAction::FocusHotspotSsid
                | HitAction::FocusHotspotPass
                | HitAction::ToggleShowHotspotPass
        ) {
            self.set_text_focus(TextFieldFocus::None);
        }

        match action {
            HitAction::CompactNotchBody => {
                self.begin_move_drag(ClickActionAfterDrag::TogglePanel, false);
            }
            HitAction::CompactTimeDateClick => {
                self.begin_move_drag(ClickActionAfterDrag::OpenCalendarTab, false);
            }
            HitAction::IslandDragHeader => {
                self.begin_move_drag(ClickActionAfterDrag::CollapsePanel, false);
            }
            HitAction::TogglePin => {
                self.config.pinned = !self.config.pinned;
                self.config.save();
                self.render_and_present();
            }
            HitAction::CollapseToCompact => {
                self.set_stage(IslandStage::Compact);
            }
            HitAction::SelectTab(tab) => {
                self.select_tab(tab);
            }

            // --- Tab 1: Wi-Fi ---
            HitAction::ToggleWifiRadio => self.spawn_wifi_radio_toggle(),
            HitAction::RefreshWifi => self.spawn_wifi_query(true),
            HitAction::SelectWifiNetwork(ssid) => self.on_select_wifi_network(&ssid),
            HitAction::DisconnectWifi => self.spawn_wifi_disconnect(),
            HitAction::FocusWifiPassword => self.set_text_focus(TextFieldFocus::WifiPassword),
            HitAction::ToggleShowWifiPass => {
                self.wifi_show_pass = !self.wifi_show_pass;
                self.render_and_present();
            }
            HitAction::ConnectWifiSubmit => self.spawn_wifi_connect_with_password(),
            HitAction::CancelWifiConnect => {
                self.wifi_connect_cancel.store(true, Ordering::Relaxed);
                self.wifi.connecting_ssid = None;
                self.clear_wifi_password_state();
                self.set_text_focus(TextFieldFocus::None);
                self.wake_vsync();
            }
            HitAction::OpenWinWifiSettings => open_settings_uri(w!("ms-settings:network-wifi"), Some(w!("ms-settings:network"))),
            HitAction::OpenWinLocationSettings => open_settings_uri(w!("ms-settings:privacy-location"), Some(w!("ms-settings:network-wifi"))),

            // --- Tab 2: Mixer & EQ + Brightness ---
            HitAction::MasterMuteToggle => {
                let next = !self.snapshot.master_muted;
                let _ = AudioController::set_master_mute(next);
                self.snapshot.master_muted = next;
                self.wake_vsync();
            }
            HitAction::MasterSlider(track) => {
                let v = track.normalized_x(lx);
                let _ = AudioController::set_master_volume(v);
                self.snapshot.master_volume = v;
                if self.snapshot.master_muted && v > 0.01 {
                    let _ = AudioController::set_master_mute(false);
                    self.snapshot.master_muted = false;
                }
                self.dragging = Some(DragTarget::MasterOutput(track));
                unsafe { SetCapture(self.hwnd) };
                self.render_and_present();
            }
            HitAction::MicMuteToggle => {
                let next = !self.snapshot.mic_muted;
                let _ = AudioController::set_mic_mute(next);
                self.snapshot.mic_muted = next;
                self.wake_vsync();
            }
            HitAction::MicSlider(track) => {
                let v = track.normalized_x(lx);
                let _ = AudioController::set_mic_volume(v);
                self.snapshot.mic_volume = v;
                if self.snapshot.mic_muted && v > 0.01 {
                    let _ = AudioController::set_mic_mute(false);
                    self.snapshot.mic_muted = false;
                }
                self.dragging = Some(DragTarget::MasterMic(track));
                unsafe { SetCapture(self.hwnd) };
                self.render_and_present();
            }
            HitAction::AppMuteToggle(key) => {
                if let Some(app) = self.snapshot.apps.iter_mut().find(|a| a.key == key) {
                    let next = !app.muted;
                    app.muted = next;
                    let _ = self.audio.set_app_mute(&key, next);
                    self.wake_vsync();
                }
            }
            HitAction::AppSlider { key, track } => {
                let v = track.normalized_x(lx);
                if let Some(app) = self.snapshot.apps.iter_mut().find(|a| a.key == key) {
                    app.volume = v;
                    let handled_by_eq = self.eq.is_enabled()
                        && app.pid != 0
                        && self.eq.set_user_pid_volume(app.pid, v);
                    if !handled_by_eq {
                        let _ = self.audio.set_app_volume(&key, v);
                    }
                }
                self.dragging = Some(DragTarget::App { key, track });
                unsafe { SetCapture(self.hwnd) };
                self.render_and_present();
            }
            HitAction::CycleNextOutput => {
                if self.snapshot.outputs.len() > 1 {
                    let cur_idx = self
                        .snapshot
                        .outputs
                        .iter()
                        .position(|o| o.is_default)
                        .unwrap_or(0);
                    let next_idx = (cur_idx + 1) % self.snapshot.outputs.len();
                    let next_id = self.snapshot.outputs[next_idx].id.clone();
                    let _ = set_default_output_device(&next_id);
                    self.refresh_snapshot(true);
                    self.wake_vsync();
                }
            }
            HitAction::ToggleEqDrawer => {
                self.config.eq_drawer_open = !self.config.eq_drawer_open;
                self.config.save();
                let (tw, th, _) = self.target_geometry();
                let r = self.renderer.island_rect_for(tw, th);
                self.apply_hit_region(&r);
                self.wake_vsync();
            }
            HitAction::EqToggle => self.toggle_equalizer(),
            HitAction::EqSelectPreset(idx) => {
                if idx < EQ_PRESET_GAINS.len() {
                    self.config.eq_preset = idx;
                    self.config.eq_gains = EQ_PRESET_GAINS[idx];
                    self.eq.set_gains(self.config.eq_gains);
                    if idx != 0 && !self.config.eq_enabled {
                        self.config.eq_enabled = true;
                        self.config.eq_crash_guard = true;
                        self.eq.set_enabled(true);
                    }
                    self.config.save();
                    self.wake_vsync();
                }
            }
            HitAction::EqBandSlider { band, track } => {
                if band < 5 {
                    let db = (track.normalized_y_up(ly) * 24.0 - 12.0).clamp(-12.0, 12.0);
                    let snapped = if db.abs() < 0.4 {
                        0.0
                    } else {
                        (db * 2.0).round() * 0.5
                    };
                    self.config.eq_gains[band] = snapped;
                    self.config.eq_preset = usize::MAX;
                    self.eq.set_gains(self.config.eq_gains);
                    if !self.config.eq_enabled && snapped.abs() > 0.1 {
                        self.config.eq_enabled = true;
                        self.config.eq_crash_guard = true;
                        self.eq.set_enabled(true);
                    }
                    self.dragging = Some(DragTarget::EqBand { band, track });
                    unsafe { SetCapture(self.hwnd) };
                    self.wake_vsync();
                }
            }
            HitAction::BrightnessSlider(track) => {
                let pct = (track.normalized_x(lx) * 100.0).round().clamp(0.0, 100.0) as u8;
                self.brightness.percent = pct;
                let _ = set_screen_brightness(pct, self.brightness.backend);
                self.dragging = Some(DragTarget::Brightness(track));
                unsafe { SetCapture(self.hwnd) };
                self.render_and_present();
            }
            HitAction::OpenWinSoundSettings => open_settings_uri(w!("ms-settings:sound"), None),
            HitAction::OpenWinVolumeMixer => open_settings_uri(w!("ms-settings:apps-volume"), Some(w!("ms-settings:sound"))),

            // --- Tab 3: Devices & Bluetooth ---
            HitAction::SelectOutput(id) => {
                let _ = set_default_output_device(&id);
                self.refresh_snapshot(true);
                self.wake_vsync();
            }
            HitAction::SelectInput(id) => {
                let _ = set_default_input_device(&id);
                self.refresh_snapshot(true);
                self.wake_vsync();
            }
            HitAction::ToggleBtRadio => self.spawn_bt_radio_toggle(),
            HitAction::ToggleBluetooth(cid) => self.spawn_bt_device_toggle(&cid),
            HitAction::StartOrStopBtScan => self.toggle_bt_scan(),
            HitAction::PairNewBtDevice(aep_id) => self.spawn_bt_pair(&aep_id),
            HitAction::OpenWinQuickConnect => open_windows_bt_quick_connect(),
            HitAction::OpenWinDeviceSettings => open_settings_uri(w!("ms-settings:bluetooth"), Some(w!("ms-settings:connecteddevices"))),

            // --- Tab 4: Hotspot ---
            HitAction::ToggleHotspot => self.spawn_hotspot_toggle(),
            HitAction::FocusHotspotSsid => self.set_text_focus(TextFieldFocus::HotspotSsid),
            HitAction::FocusHotspotPass => self.set_text_focus(TextFieldFocus::HotspotPass),
            HitAction::ToggleShowHotspotPass => {
                self.hotspot_show_pass = !self.hotspot_show_pass;
                self.render_and_present();
            }
            HitAction::ApplyHotspotConfig => self.spawn_hotspot_apply_config(),
            HitAction::OpenWinHotspotSettings => open_settings_uri(w!("ms-settings:network-mobilehotspot"), Some(w!("ms-settings:network"))),

            // --- Tab 5: Time & Calendar ---
            HitAction::CalendarPrevMonth => {
                let (y, m) = prev_month(self.cal_view_year, self.cal_view_month);
                self.cal_view_year = y;
                self.cal_view_month = m;
                self.render_and_present();
            }
            HitAction::CalendarNextMonth => {
                let (y, m) = next_month(self.cal_view_year, self.cal_view_month);
                self.cal_view_year = y;
                self.cal_view_month = m;
                self.render_and_present();
            }
            HitAction::CalendarJumpToday => {
                self.clock = LocalClock::now();
                self.cal_view_year = self.clock.year;
                self.cal_view_month = self.clock.month;
                self.render_and_present();
            }
            HitAction::OpenWinTimeSettings => open_settings_uri(w!("ms-settings:dateandtime"), None),

            // --- Tab 6: Battery & Power ---
            HitAction::ToggleBatterySaver => self.spawn_battery_saver_toggle(),
            HitAction::SelectPowerMode(mode) => {
                let _ = set_power_mode(mode);
                let prev_note = self.battery.saver_note.clone();
                let prev_d = self.battery.designed_capacity_mwh;
                let prev_f = self.battery.full_charged_capacity_mwh;
                let prev_c = self.battery.cycle_count;
                self.battery = query_battery_snapshot(false);
                self.battery.designed_capacity_mwh = prev_d;
                self.battery.full_charged_capacity_mwh = prev_f;
                self.battery.cycle_count = prev_c;
                self.battery.saver_note = prev_note;
                self.wake_vsync();
            }
            HitAction::OpenWinBatterySettings => {
                open_settings_uri(w!("ms-settings:batterysaver"), Some(w!("ms-settings:powersleep")));
            }
        }
    }

    fn on_char(&mut self, ch_code: u32) {
        if self.text_focus == TextFieldFocus::None {
            return;
        }
        let Some(ch) = char::from_u32(ch_code) else {
            return;
        };
        if ch.is_control() {
            return;
        }
        match self.text_focus {
            TextFieldFocus::WifiPassword => {
                if self.wifi_pass_input.chars().count() < 63 {
                    self.wifi_pass_input.push(ch);
                    self.wifi.status_note = None;
                }
            }
            TextFieldFocus::HotspotSsid => {
                if self.hotspot_ssid_input.chars().count() < 32 {
                    self.hotspot_ssid_input.push(ch);
                    self.hotspot.status_note = None;
                }
            }
            TextFieldFocus::HotspotPass => {
                if self.hotspot_pass_input.chars().count() < 63 {
                    self.hotspot_pass_input.push(ch);
                    self.hotspot.status_note = None;
                }
            }
            TextFieldFocus::None => {}
        }
        self.caret_visible = true;
        self.render_and_present();
    }

    fn on_key_down(&mut self, vk: u32) {
        if vk == 0x1B {
            if self.text_focus != TextFieldFocus::None {
                self.set_text_focus(TextFieldFocus::None);
            } else if self.stage == IslandStage::Expanded {
                self.set_stage(IslandStage::Compact);
            }
            return;
        }
        if self.text_focus == TextFieldFocus::None {
            return;
        }
        let ctrl_down = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };

        match vk {
            0x08 => {
                let target = match self.text_focus {
                    TextFieldFocus::WifiPassword => &mut self.wifi_pass_input,
                    TextFieldFocus::HotspotSsid => &mut self.hotspot_ssid_input,
                    TextFieldFocus::HotspotPass => &mut self.hotspot_pass_input,
                    TextFieldFocus::None => return,
                };
                if ctrl_down {
                    target.clear();
                } else {
                    target.pop();
                }
                self.caret_visible = true;
                self.render_and_present();
            }
            0x09 => {
                if matches!(
                    self.text_focus,
                    TextFieldFocus::HotspotSsid | TextFieldFocus::HotspotPass
                ) {
                    let next = if self.text_focus == TextFieldFocus::HotspotSsid {
                        TextFieldFocus::HotspotPass
                    } else {
                        TextFieldFocus::HotspotSsid
                    };
                    self.set_text_focus(next);
                }
            }
            0x0D => match self.text_focus {
                TextFieldFocus::WifiPassword => {
                    self.set_text_focus(TextFieldFocus::None);
                    self.spawn_wifi_connect_with_password();
                }
                TextFieldFocus::HotspotSsid | TextFieldFocus::HotspotPass => {
                    self.set_text_focus(TextFieldFocus::None);
                    self.spawn_hotspot_apply_config();
                }
                TextFieldFocus::None => {}
            },
            0x56 if ctrl_down => {
                if let Some(clip) = read_clipboard_text(self.hwnd) {
                    let clean: String = clip.chars().filter(|c| !c.is_control()).collect();
                    match self.text_focus {
                        TextFieldFocus::WifiPassword => {
                            let rem = 63usize.saturating_sub(self.wifi_pass_input.chars().count());
                            self.wifi_pass_input.extend(clean.chars().take(rem));
                        }
                        TextFieldFocus::HotspotSsid => {
                            let rem =
                                32usize.saturating_sub(self.hotspot_ssid_input.chars().count());
                            self.hotspot_ssid_input.extend(clean.chars().take(rem));
                        }
                        TextFieldFocus::HotspotPass => {
                            let rem =
                                63usize.saturating_sub(self.hotspot_pass_input.chars().count());
                            self.hotspot_pass_input.extend(clean.chars().take(rem));
                        }
                        TextFieldFocus::None => {}
                    }
                    self.caret_visible = true;
                    self.render_and_present();
                }
            }
            _ => {}
        }
    }

    fn on_lbutton_up(&mut self) {
        let Some(drag) = self.dragging.take() else {
            return;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        match drag {
            DragTarget::MoveNotch {
                click_action,
                right_button: false,
                did_drag,
                ..
            } => {
                if did_drag {
                    // Persist exact dragged position across restarts; NEVER accidentally expand!
                    self.config.island_x = Some(self.win_x);
                    self.config.island_y = self.win_y;
                    self.config.save();
                } else {
                    match click_action {
                        ClickActionAfterDrag::TogglePanel => self.toggle_expanded(),
                        ClickActionAfterDrag::OpenCalendarTab => {
                            self.active_tab = ActiveTab::Calendar;
                            self.config.last_tab = ActiveTab::Calendar.index() as u8;
                            self.config.save();
                            if self.stage == IslandStage::Compact {
                                self.set_stage(IslandStage::Expanded);
                            } else {
                                self.select_tab(ActiveTab::Calendar);
                            }
                        }
                        ClickActionAfterDrag::CollapsePanel => {
                            self.set_stage(IslandStage::Compact);
                        }
                        ClickActionAfterDrag::None => {}
                    }
                }
            }
            DragTarget::EqBand { .. } => {
                self.config.save();
            }
            _ => {}
        }
    }

    fn on_rbutton_down(&mut self, px: i32, py: i32) {
        let lx = px as f32 / self.renderer.scale;
        let ly = py as f32 / self.renderer.scale;
        if self.current_island_rect().contains(lx, ly) {
            self.begin_move_drag(ClickActionAfterDrag::None, true);
        }
    }

    fn on_rbutton_up(&mut self) {
        if let Some(DragTarget::MoveNotch {
            right_button: true,
            did_drag,
            ..
        }) = self.dragging.take()
        {
            unsafe {
                let _ = ReleaseCapture();
            }
            if did_drag {
                self.config.island_x = Some(self.win_x);
                self.config.island_y = self.win_y;
                self.config.save();
            } else {
                self.show_context_menu();
            }
        } else {
            self.show_context_menu();
        }
    }

    fn on_mbutton_down(&mut self) {
        if self.stage == IslandStage::Expanded {
            let next = !self.snapshot.master_muted;
            let _ = AudioController::set_master_mute(next);
            self.snapshot.master_muted = next;
            self.wake_vsync();
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16, px: i32, py: i32) {
        // Strict Section 3.3: no wheel controls on collapsed Notch!
        if self.stage != IslandStage::Expanded {
            return;
        }
        let lx = px as f32 / self.renderer.scale;
        let ly = py as f32 / self.renderer.scale;
        let steps = if delta > 0 { 1 } else { -1 };

        if let Some(target) = self.wheel_target_at(lx, ly) {
            match target {
                WheelTarget::MasterOutput => {
                    let nv = (self.snapshot.master_volume + steps as f32 * 0.04).clamp(0.0, 1.0);
                    let _ = AudioController::set_master_volume(nv);
                    self.snapshot.master_volume = nv;
                    if self.snapshot.master_muted && nv > 0.01 {
                        let _ = AudioController::set_master_mute(false);
                        self.snapshot.master_muted = false;
                    }
                }
                WheelTarget::MasterMic => {
                    let nv = (self.snapshot.mic_volume + steps as f32 * 0.04).clamp(0.0, 1.0);
                    let _ = AudioController::set_mic_volume(nv);
                    self.snapshot.mic_volume = nv;
                }
                WheelTarget::App(key) => {
                    if let Some(app) = self.snapshot.apps.iter_mut().find(|a| a.key == key) {
                        let nv = (app.volume + steps as f32 * 0.05).clamp(0.0, 1.0);
                        app.volume = nv;
                        let handled_by_eq = self.eq.is_enabled()
                            && app.pid != 0
                            && self.eq.set_user_pid_volume(app.pid, nv);
                        if !handled_by_eq {
                            let _ = self.audio.set_app_volume(&key, nv);
                        }
                    }
                }
                WheelTarget::EqBand(band) => {
                    if band < 5 {
                        let ndb =
                            (self.config.eq_gains[band] + steps as f32 * 1.0).clamp(-12.0, 12.0);
                        self.config.eq_gains[band] = ndb;
                        self.config.eq_preset = usize::MAX;
                        self.eq.set_gains(self.config.eq_gains);
                        self.config.save();
                    }
                }
                WheelTarget::Brightness => {
                    if self.brightness.available {
                        let np = (self.brightness.percent as i32 + steps * 5).clamp(0, 100) as u8;
                        self.brightness.percent = np;
                        let _ = set_screen_brightness(np, self.brightness.backend);
                    }
                }
                WheelTarget::ScrollList => {
                    if steps < 0 {
                        self.scroll_offset = self.scroll_offset.saturating_add(1);
                    } else {
                        self.scroll_offset = self.scroll_offset.saturating_sub(1);
                    }
                }
            }
            self.render_and_present();
            return;
        }

        if steps < 0 {
            self.scroll_offset = self.scroll_offset.saturating_add(1);
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub(1);
        }
        self.render_and_present();
    }

    fn toggle_equalizer(&mut self) {
        let next = !self.config.eq_enabled;
        self.config.eq_enabled = next;
        self.config.eq_crash_guard = next;
        self.config.save();
        self.eq.set_enabled(next);
        self.refresh_snapshot(false);
        self.wake_vsync();
    }

    // --- Async Wi-Fi Workers ---
    fn spawn_wifi_query(&mut self, trigger_scan: bool) {
        self.wifi_req_gen = self.wifi_req_gen.wrapping_add(1);
        let gen = self.wifi_req_gen;
        self.wifi.scanning = true;
        self.wifi_last_scan = Some(Instant::now());
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let snap = query_wifi_snapshot_worker(trigger_scan);
            let _ = tx.send(WorkerEvent::WifiQueried { gen, snap });
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_wifi_radio_toggle(&mut self) {
        if self.wifi.radio_busy || !self.wifi.hardware_present {
            return;
        }
        let target_on = !self.wifi.radio_on;
        self.wifi_req_gen = self.wifi_req_gen.wrapping_add(1);
        let gen = self.wifi_req_gen;
        self.wifi.radio_busy = true;
        self.wifi.status_note = None;
        self.clear_wifi_password_state();
        self.wake_vsync();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = set_wifi_radio_enabled_worker(target_on);
            let _ = tx.send(WorkerEvent::WifiOpDone { gen, res });
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn on_select_wifi_network(&mut self, ssid: &str) {
        let Some(net) = self.wifi.networks.iter().find(|n| n.ssid == ssid).cloned() else {
            return;
        };
        if net.saved_profile.is_some() || !net.security.needs_passphrase() {
            // Connect directly using Windows-managed saved profile or Open security
            self.clear_wifi_password_state();
            self.spawn_wifi_connect_direct(net.ssid, net.security, net.saved_profile, None);
        } else if !net.security.supports_inline_psk() {
            self.wifi.status_note = Some(String::from(
                "Enterprise network — use More Wi-Fi Settings",
            ));
            self.render_and_present();
        } else {
            // Open inline password prompt cleanly
            self.clear_wifi_password_state();
            self.wifi_selected_ssid = Some(net.ssid);
            self.set_text_focus(TextFieldFocus::WifiPassword);
            let (tw, th, _) = self.target_geometry();
            let r = self.renderer.island_rect_for(tw, th);
            self.apply_hit_region(&r);
            self.wake_vsync();
        }
    }

    fn spawn_wifi_connect_with_password(&mut self) {
        let Some(ssid) = self.wifi_selected_ssid.clone() else {
            return;
        };
        let Some(net) = self.wifi.networks.iter().find(|n| n.ssid == ssid).cloned() else {
            return;
        };
        let pass = self.wifi_pass_input.clone();
        if pass.len() < 8 {
            self.wifi.status_note = Some(String::from("Password must be at least 8 characters"));
            self.render_and_present();
            return;
        }
        self.spawn_wifi_connect_direct(net.ssid, net.security, None, Some(pass));
    }

    fn spawn_wifi_connect_direct(
        &mut self,
        ssid: String,
        security: crate::core::wifi::WifiSecurity,
        saved_profile: Option<String>,
        passphrase: Option<String>,
    ) {
        self.wifi_connect_cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        self.wifi_connect_cancel = Arc::clone(&cancel);

        self.wifi_req_gen = self.wifi_req_gen.wrapping_add(1);
        let gen = self.wifi_req_gen;
        self.wifi.connecting_ssid = Some(ssid.clone());
        self.wifi.status_note = Some(format!("Connecting to {}...", ssid));
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = connect_wifi_network_worker(
                &ssid,
                security,
                saved_profile.as_deref(),
                passphrase.as_deref(),
                &cancel,
            );
            let _ = tx.send(WorkerEvent::WifiOpDone { gen, res });
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_wifi_disconnect(&mut self) {
        self.wifi_req_gen = self.wifi_req_gen.wrapping_add(1);
        let gen = self.wifi_req_gen;
        self.wifi.status_note = Some(String::from("Disconnecting..."));
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = disconnect_wifi_worker();
            let _ = tx.send(WorkerEvent::WifiOpDone { gen, res });
            post_worker_wakeup(hwnd_raw);
        });
    }

    // --- Async Battery Saver Worker (never blocks UI thread during 160ms OS verification) ---
    fn spawn_battery_saver_toggle(&mut self) {
        let target_on = !self.battery.saver_on;
        self.battery.saver_note = Some(String::from("Updating Windows setting..."));
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = toggle_battery_saver_verified(target_on);
            let _ = tx.send(WorkerEvent::BatterySaverDone(res));
            post_worker_wakeup(hwnd_raw);
        });
    }

    // --- Async Hotspot Workers ---
    fn spawn_hotspot_query(&mut self) {
        self.hotspot_req_gen = self.hotspot_req_gen.wrapping_add(1);
        let gen = self.hotspot_req_gen;
        self.hotspot_last_query = Some(Instant::now());

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let snap = query_hotspot_snapshot_worker();
            let _ = tx.send(WorkerEvent::HotspotQueried { gen, snap });
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_hotspot_toggle(&mut self) {
        if self.hotspot.busy || !self.hotspot.available {
            return;
        }
        let target_on = !self.hotspot.is_on;
        self.hotspot.busy = true;
        self.hotspot.status_note = None;
        self.wake_vsync();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = set_hotspot_enabled_worker(target_on);
            let _ = tx.send(WorkerEvent::HotspotOpDone(res));
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_hotspot_apply_config(&mut self) {
        if self.hotspot.busy || !self.hotspot.available {
            return;
        }
        let ssid = self.hotspot_ssid_input.trim().to_string();
        let pass = self.hotspot_pass_input.clone();
        if ssid.is_empty() {
            self.hotspot.status_note = Some(String::from("Network name cannot be empty"));
            self.render_and_present();
            return;
        }
        if pass.len() < 8 {
            self.hotspot.status_note = Some(String::from("Password must be at least 8 chars"));
            self.render_and_present();
            return;
        }

        self.hotspot.busy = true;
        self.hotspot.status_note = Some(String::from("Applying Hotspot credentials..."));
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let res = configure_hotspot_credentials_worker(&ssid, &pass);
            let _ = tx.send(WorkerEvent::HotspotOpDone(res));
            post_worker_wakeup(hwnd_raw);
        });
    }

    // --- Async Bluetooth Workers (reused from v0.5.0) ---
    fn spawn_bt_radio_toggle(&mut self) {
        if self.bt_radio_busy {
            return;
        }
        let target_on = !self.snapshot.bt_radio_on;
        self.bt_radio_busy = true;
        self.snapshot.bt_radio_busy = true;
        self.wake_vsync();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        thread::spawn(move || {
            let _ = set_bt_radio_enabled_worker(target_on);
            let _ = tx.send(WorkerEvent::BtRadioDone);
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_bt_device_toggle(&mut self, cid: &str) {
        let Some(dev) = self
            .snapshot
            .bluetooth_devices
            .iter()
            .find(|b| b.container_id == cid)
            .cloned()
        else {
            return;
        };
        let connect = dev.state != BtConnectionState::Connected;
        let pending_state = if connect {
            BtConnectionState::Connecting
        } else {
            BtConnectionState::Disconnecting
        };
        self.pending_bt.insert(cid.to_string(), pending_state);
        if let Some(b) = self
            .snapshot
            .bluetooth_devices
            .iter_mut()
            .find(|b| b.container_id == cid)
        {
            b.state = pending_state;
        }
        self.wake_vsync();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let cid_owned = cid.to_string();
        thread::spawn(move || {
            let _ = set_bluetooth_device_connected(
                &dev.endpoint_ids,
                dev.primary_render_id.as_deref(),
                connect,
            );
            let _ = tx.send(WorkerEvent::BtDeviceDone(cid_owned));
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn toggle_bt_scan(&mut self) {
        if self.bt_scanning {
            self.bt_scan_stop.store(true, Ordering::Relaxed);
            self.bt_scanning = false;
            self.render_and_present();
            return;
        }

        let stop = Arc::new(AtomicBool::new(false));
        self.bt_scan_stop = Arc::clone(&stop);
        self.bt_scanning = true;
        self.discovered_bt.clear();
        self.scroll_offset = 0;
        self.render_and_present();

        let tx_update = self.worker_tx.clone();
        let tx_done = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;

        thread::spawn(move || {
            scan_nearby_unpaired_bt_devices(stop, move |list| {
                let _ = tx_update.send(WorkerEvent::BtScanUpdate(list));
                post_worker_wakeup(hwnd_raw);
            });
            let _ = tx_done.send(WorkerEvent::BtScanDone);
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn spawn_bt_pair(&mut self, aep_id: &str) {
        if let Some(d) = self.discovered_bt.iter_mut().find(|d| d.id == aep_id) {
            if d.pairing {
                return;
            }
            d.pairing = true;
        }
        self.render_and_present();

        let tx = self.worker_tx.clone();
        let hwnd_raw = self.hwnd.0 as isize;
        let id_owned = aep_id.to_string();

        thread::spawn(move || {
            let result = pair_new_bluetooth_device_worker(&id_owned);
            let _ = tx.send(WorkerEvent::BtPairDone {
                id: id_owned,
                result,
            });
            post_worker_wakeup(hwnd_raw);
        });
    }

    fn on_worker_events(&mut self) {
        let mut need_device_refresh = false;
        while let Ok(evt) = self.worker_rx.try_recv() {
            match evt {
                WorkerEvent::WifiQueried { gen, snap } => {
                    if gen == self.wifi_req_gen {
                        let prev_note = self.wifi.status_note.clone();
                        self.wifi = snap;
                        if self.wifi.status_note.is_none() {
                            self.wifi.status_note = prev_note;
                        }
                    }
                }
                WorkerEvent::WifiOpDone { gen, res } => {
                    if gen == self.wifi_req_gen {
                        match res {
                            Ok(snap) => {
                                self.clear_wifi_password_state();
                                self.wifi = snap;
                            }
                            Err(err) => {
                                self.wifi.radio_busy = false;
                                self.wifi.connecting_ssid = None;
                                self.wifi.status_note = Some(err);
                            }
                        }
                    }
                }
                WorkerEvent::BtDeviceDone(cid) => {
                    self.pending_bt.remove(&cid);
                    need_device_refresh = true;
                }
                WorkerEvent::BtRadioDone => {
                    self.bt_radio_busy = false;
                    need_device_refresh = true;
                }
                WorkerEvent::BtScanUpdate(mut list) => {
                    let pairing_ids: HashSet<String> = self
                        .discovered_bt
                        .iter()
                        .filter(|d| d.pairing)
                        .map(|d| d.id.clone())
                        .collect();
                    for item in &mut list {
                        if pairing_ids.contains(&item.id) {
                            item.pairing = true;
                        }
                    }
                    self.discovered_bt = list;
                }
                WorkerEvent::BtScanDone => {
                    self.bt_scanning = false;
                }
                WorkerEvent::BtPairDone { id, result } => {
                    if result.is_ok() {
                        self.discovered_bt.retain(|d| d.id != id);
                        need_device_refresh = true;
                    } else if let Some(d) = self.discovered_bt.iter_mut().find(|d| d.id == id) {
                        d.pairing = false;
                    }
                }
                WorkerEvent::HotspotQueried { gen, snap } => {
                    if gen == self.hotspot_req_gen {
                        if self.text_focus == TextFieldFocus::None {
                            if !snap.ssid.is_empty() {
                                self.hotspot_ssid_input = snap.ssid.clone();
                            }
                            if !snap.passphrase.is_empty() {
                                self.hotspot_pass_input = snap.passphrase.clone();
                            }
                        }
                        self.hotspot = snap;
                    }
                }
                WorkerEvent::HotspotOpDone(res) => match res {
                    Ok(snap) => {
                        if self.text_focus == TextFieldFocus::None {
                            if !snap.ssid.is_empty() {
                                self.hotspot_ssid_input = snap.ssid.clone();
                            }
                            if !snap.passphrase.is_empty() {
                                self.hotspot_pass_input = snap.passphrase.clone();
                            }
                        }
                        self.hotspot = snap;
                    }
                    Err(err) => {
                        self.hotspot.busy = false;
                        self.hotspot.status_note = Some(err);
                    }
                },
                WorkerEvent::BatterySaverDone(res) => {
                    let prev_d = self.battery.designed_capacity_mwh;
                    let prev_f = self.battery.full_charged_capacity_mwh;
                    let prev_c = self.battery.cycle_count;
                    self.battery = query_battery_snapshot(false);
                    self.battery.designed_capacity_mwh = prev_d;
                    self.battery.full_charged_capacity_mwh = prev_f;
                    self.battery.cycle_count = prev_c;
                    self.battery.saver_on = res.confirmed_on;
                    self.battery.saver_note = res.blocked_reason;
                }
            }
        }
        if need_device_refresh {
            self.refresh_snapshot(true);
        }
        if self.stage == IslandStage::Expanded {
            let (tw, th, _) = self.target_geometry();
            let r = self.renderer.island_rect_for(tw, th);
            self.apply_hit_region(&r);
        }
        self.wake_vsync();
    }

    fn reset_notch_position(&mut self) {
        let (phys_w, _) = self.renderer.physical_size();
        let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let nx = (sw - phys_w) / 2;
        self.config.island_x = None;
        self.config.island_y = 0;
        self.config.save();
        self.move_window_to(nx, 0);
    }

    fn add_tray_icon(&self) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAYICON;
            nid.hIcon = self.tray_icon;
            let tip = "Nyxibel — Control Center Notch (Alt+V)";
            for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
                *dst = src;
            }
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    fn remove_tray_icon(&self) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = 1;
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn on_system_theme_change(&mut self) {
        let (apps_light, system_light) = super::d2d::query_windows_light_theme();
        unsafe {
            if system_light != self.system_light_theme {
                self.system_light_theme = system_light;
                let px = GetSystemMetrics(SM_CXSMICON).clamp(16, 64);
                let next = super::d2d::create_nyxibel_hicon(px, system_light, false);
                if !next.0.is_null() {
                    let mut nid: NOTIFYICONDATAW = zeroed();
                    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                    nid.hWnd = self.hwnd;
                    nid.uID = 1;
                    nid.uFlags = NIF_ICON;
                    nid.hIcon = next;
                    let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
                    let old = std::mem::replace(&mut self.tray_icon, next);
                    if !old.0.is_null() {
                        let _ = DestroyIcon(old);
                    }
                }
            }
            if apps_light != self.apps_light_theme {
                self.apps_light_theme = apps_light;
                let px = GetSystemMetrics(SM_CXICON).clamp(32, 64);
                let next = super::d2d::create_nyxibel_hicon(px, apps_light, true);
                if !next.0.is_null() {
                    SendMessageW(self.hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(next.0 as isize));
                    SendMessageW(self.hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(next.0 as isize));
                    let old = std::mem::replace(&mut self.window_icon, next);
                    if !old.0.is_null() {
                        let _ = DestroyIcon(old);
                    }
                }
            }
        }
    }

    fn show_context_menu(&mut self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let toggle_txt = if self.stage == IslandStage::Expanded {
                w!("Collapse Notch\tAlt+V")
            } else {
                w!("Open Control Center\tAlt+V")
            };
            let _ = AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle_txt);
            let _ = AppendMenuW(
                menu,
                MF_STRING | if self.config.pinned { MF_CHECKED } else { MF_UNCHECKED },
                MENU_PIN,
                w!("Pin Control Center Open"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if self.config.eq_enabled { MF_CHECKED } else { MF_UNCHECKED },
                MENU_EQ_TOGGLE,
                w!("5-Band Equalizer"),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING
                    | if self.autostart_enabled {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                MENU_AUTOSTART,
                w!("Launch at Windows Startup"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_RESET_POS, w!("Snap Notch to Top Center"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_WIFI_SETTINGS, w!("Windows Wi-Fi Settings..."));
            let _ = AppendMenuW(menu, MF_STRING, MENU_SOUND_SETTINGS, w!("Windows Sound Settings..."));
            let _ = AppendMenuW(menu, MF_STRING, MENU_BT_SETTINGS, w!("Windows Bluetooth Settings..."));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("Quit Nyxibel"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            self.in_context_menu = true;
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            self.in_context_menu = false;

            match cmd.0 as usize {
                MENU_TOGGLE => self.toggle_expanded(),
                MENU_PIN => {
                    self.config.pinned = !self.config.pinned;
                    self.config.save();
                    self.render_and_present();
                }
                MENU_EQ_TOGGLE => self.toggle_equalizer(),
                MENU_AUTOSTART => {
                    let next = !self.autostart_enabled;
                    if set_autostart_enabled(next) {
                        self.autostart_enabled = next;
                    }
                }
                MENU_RESET_POS => self.reset_notch_position(),
                MENU_WIFI_SETTINGS => open_settings_uri(w!("ms-settings:network-wifi"), None),
                MENU_SOUND_SETTINGS => open_settings_uri(w!("ms-settings:sound"), None),
                MENU_BT_SETTINGS => open_settings_uri(w!("ms-settings:bluetooth"), None),
                MENU_QUIT => {
                    let _ = DestroyWindow(self.hwnd);
                }
                _ => {}
            }

            if cmd.0 == 0
                && self.stage == IslandStage::Expanded
                && !self.config.pinned
                && GetForegroundWindow() != self.hwnd
            {
                self.collapse_from_external_focus();
            }
        }
    }
}

impl Drop for AppShell {
    fn drop(&mut self) {
        self.bt_scan_stop.store(true, Ordering::Relaxed);
        self.wifi_connect_cancel.store(true, Ordering::Relaxed);
        self.clear_wifi_password_state();
        self.set_esc_hotkey(false);
        self.eq.stop();
        if self.config.eq_crash_guard {
            self.config.eq_crash_guard = false;
            self.config.save();
        }
        self.remove_tray_icon();
        unsafe {
            for h in self.power_notifies.drain(..) {
                let _ = UnregisterPowerSettingNotification(h);
            }
            let _ = KillTimer(self.hwnd, TIMER_IDLE_POLL);
            let _ = KillTimer(self.hwnd, TIMER_EXPANDED_WATCH);
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_ID_TOGGLE);
            if !self.tray_icon.0.is_null() {
                let _ = DestroyIcon(self.tray_icon);
            }
            if !self.window_icon.0.is_null() {
                let _ = DestroyIcon(self.window_icon);
            }
        }
    }
}

fn post_worker_wakeup(hwnd_raw: isize) {
    unsafe {
        let _ = PostMessageW(
            HWND(hwnd_raw as *mut c_void),
            WM_WORKER_EVENT,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

fn open_settings_uri(primary: PCWSTR, fallback: Option<PCWSTR>) {
    unsafe {
        let h = ShellExecuteW(None, w!("open"), primary, None, None, SW_SHOWNORMAL);
        if (h.0 as isize) <= 32 {
            if let Some(fb) = fallback {
                let _ = ShellExecuteW(None, w!("open"), fb, None, None, SW_SHOWNORMAL);
            }
        }
    }
}

pub fn run_app() -> Result<(), String> {
    unsafe {
        let hinstance = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {}", e))?;
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(island_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: cursor,
            lpszClassName: WINDOW_CLASS_NAME,
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(String::from("Failed to register Nyxibel window class."));
        }

        let dpi = GetDpiForSystem();
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let renderer = IslandRenderer::new(scale)?;
        let (phys_w, phys_h) = renderer.physical_size();

        let config = UserConfig::load();
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let default_x = (screen_w - phys_w) / 2;
        let raw_x = config.island_x.unwrap_or(default_x);
        let raw_y = config.island_y;

        // Validate saved position against currently active monitors (handles unplugged monitors cleanly!)
        let probe_pt = POINT {
            x: raw_x + phys_w / 2,
            y: raw_y + 10,
        };
        let hmon = MonitorFromPoint(probe_pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let (win_x, win_y) = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let panel_w = ((260.0 + renderer.theme.notch_ear_r * 2.0) * scale).ceil() as i32;
            (
                clamp_notch_x_to_monitor(
                    raw_x,
                    phys_w,
                    panel_w,
                    mi.rcMonitor.left,
                    mi.rcMonitor.right,
                ),
                mi.rcMonitor.top, // Always flush Apple Notch to top bezel of active monitor
            )
        } else {
            (default_x, 0)
        };

        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            WINDOW_CLASS_NAME,
            w!("Nyxibel"),
            WS_POPUP,
            win_x,
            win_y,
            phys_w,
            phys_h,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| format!("CreateWindowExW failed: {}", e))?;

        let mut shell = Box::new(AppShell::new(hwnd, renderer, config, win_x, win_y)?);
        shell.add_tray_icon();
        shell.render_and_present();

        let ptr = Box::into_raw(shell);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);

        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = RegisterHotKey(hwnd, HOTKEY_ID_TOGGLE, MOD_ALT | MOD_NOREPEAT, 0x56); // Alt+V
        let _ = SetTimer(hwnd, TIMER_IDLE_POLL, 500, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn island_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Queue focus-loss verification asynchronously to avoid synchronous Win32 re-entrancy into `&mut AppShell`.
    if msg == WM_ACTIVATE_MSG {
        if (wparam.0 & 0xFFFF) == 0 {
            let _ = PostMessageW(hwnd, WM_FOCUS_LOST_CHECK, WPARAM(0), LPARAM(0));
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    if msg == WM_ACTIVATEAPP_MSG {
        if wparam.0 == 0 {
            let _ = PostMessageW(hwnd, WM_FOCUS_LOST_CHECK, WPARAM(0), LPARAM(0));
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppShell;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let shell = &mut *ptr;

    if msg == shell.taskbar_created_msg && shell.taskbar_created_msg != 0 {
        shell.add_tray_icon();
        return LRESULT(0);
    }

    match msg {
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let lx = (sx - shell.win_x) as f32 / shell.renderer.scale;
            let ly = (sy - shell.win_y) as f32 / shell.renderer.scale;
            let mut r = shell.current_island_rect();
            let ear = shell.renderer.theme.notch_ear_r;
            r.x -= ear;
            r.w += ear * 2.0;
            r.h += 4.0;
            if r.contains(lx, ly) {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_VSYNC_TICK => {
            shell.on_vsync_tick();
            LRESULT(0)
        }
        WM_FOCUS_LOST_CHECK => {
            shell.on_focus_lost_check();
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_IDLE_POLL {
                shell.on_idle_poll();
            } else if wparam.0 == TIMER_EXPANDED_WATCH {
                shell.on_expanded_focus_watch();
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            shell.on_power_broadcast();
            LRESULT(1)
        }
        WM_TIMECHANGE => {
            shell.on_time_change();
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            shell.handle_dpi_change(new_dpi);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as i32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            shell.on_mouse_move(px, py);
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            shell.on_mouse_leave();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as i32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            shell.on_lbutton_down(px, py);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            shell.on_lbutton_up();
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as i32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            shell.on_rbutton_down(px, py);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            shell.on_rbutton_up();
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            shell.on_mbutton_down();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            shell.on_mouse_wheel(delta, sx - shell.win_x, sy - shell.win_y);
            LRESULT(0)
        }
        WM_CHAR => {
            shell.on_char(wparam.0 as u32);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            shell.on_key_down(wparam.0 as u32);
            LRESULT(0)
        }
        WM_HOTKEY => {
            let id = wparam.0 as i32;
            if id == HOTKEY_ID_TOGGLE {
                shell.toggle_expanded();
            } else if id == HOTKEY_ID_ESC {
                if shell.text_focus != TextFieldFocus::None {
                    shell.set_text_focus(TextFieldFocus::None);
                } else {
                    shell.set_stage(IslandStage::Compact);
                }
            }
            LRESULT(0)
        }
        WM_TOGGLE_FROM_SECOND_INSTANCE => {
            shell.set_stage(IslandStage::Expanded);
            LRESULT(0)
        }
        WM_QUIT_INSTANCE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_WORKER_EVENT => {
            shell.on_worker_events();
            LRESULT(0)
        }
        WM_TRAYICON => {
            let evt = (lparam.0 & 0xFFFF) as u32;
            if evt == WM_LBUTTONUP {
                let recently_auto_collapsed = shell.stage == IslandStage::Compact
                    && shell
                        .last_external_collapse
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(350));
                if !recently_auto_collapsed {
                    shell.toggle_expanded();
                }
            } else if evt == WM_RBUTTONUP {
                shell.show_context_menu();
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            shell.on_system_theme_change();
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DISPLAYCHANGE => {
            if shell.config.island_x.is_none() {
                let (phys_w, _) = shell.renderer.physical_size();
                let sw = GetSystemMetrics(SM_CXSCREEN);
                shell.move_window_to((sw - phys_w) / 2, 0);
            } else {
                let (tw, _, _) = shell.target_geometry();
                shell.clamp_to_current_monitor(tw);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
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

fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return None;
        }
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT_FMT) {
            if !h.0.is_null() {
                let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if !ptr.is_null() {
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 && len < 256 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    out = Some(String::from_utf16_lossy(slice));
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
        }
        let _ = CloseClipboard();
        out
    }
}

fn step_exp(cur: &mut f32, target: f32, speed: f32, dt: f32, eps: f32) -> bool {
    let diff = target - *cur;
    if diff.abs() <= eps {
        *cur = target;
        false
    } else {
        *cur += diff * (1.0 - (-speed * dt).exp());
        true
    }
}

fn collect_switch_targets(
    snap: &SystemAudioSnapshot,
    wifi_radio_on: bool,
    eq_enabled: bool,
    battery_saver: bool,
    hotspot_on: bool,
) -> Vec<(String, f32)> {
    let mut out = Vec::with_capacity(10 + snap.apps.len() + snap.bluetooth_devices.len());
    out.push((
        String::from("wifi_radio"),
        if wifi_radio_on { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("master_out"),
        if !snap.master_muted { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("master_mic"),
        if !snap.mic_muted { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("eq_master"),
        if eq_enabled { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("bt_radio"),
        if snap.bt_radio_on { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("battery_saver"),
        if battery_saver { 1.0 } else { 0.0 },
    ));
    out.push((
        String::from("hotspot_on"),
        if hotspot_on { 1.0 } else { 0.0 },
    ));
    for app in &snap.apps {
        out.push((
            format!("app:{}", app.key),
            if !app.muted { 1.0 } else { 0.0 },
        ));
    }
    for bt in &snap.bluetooth_devices {
        out.push((
            format!("bt:{}", bt.container_id),
            if bt.state == BtConnectionState::Connected {
                1.0
            } else {
                0.0
            },
        ));
    }
    out
}

fn seed_switch_anims(
    map: &mut HashMap<String, f32>,
    snap: &SystemAudioSnapshot,
    wifi_radio_on: bool,
    eq_enabled: bool,
    battery_saver: bool,
    hotspot_on: bool,
) {
    for (k, v) in collect_switch_targets(snap, wifi_radio_on, eq_enabled, battery_saver, hotspot_on)
    {
        map.insert(k, v);
    }
}

fn is_foreground_fullscreen_or_maximized(self_hwnd: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == self_hwnd {
            return false;
        }
        let mut cls_buf = [0u16; 64];
        let len = GetClassNameW(fg, &mut cls_buf);
        if len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
            if matches!(
                cls.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
        }

        if IsZoomed(fg).as_bool() {
            return true;
        }

        let mut rc = RECT::default();
        if GetWindowRect(fg, &mut rc).is_err() {
            return false;
        }
        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let m = mi.rcMonitor;
            return rc.left <= m.left + 2
                && rc.top <= m.top + 2
                && rc.right >= m.right - 2
                && rc.bottom >= m.bottom - 2;
        }
        false
    }
}

fn open_windows_bt_quick_connect() {
    open_settings_uri(
        w!("ms-settings-connectabledevices:devicediscovery"),
        Some(w!("ms-settings:bluetooth")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_threshold_is_strictly_five_pixels() {
        assert!(!exceeds_drag_threshold(0, 0));
        assert!(!exceeds_drag_threshold(5, 5));
        assert!(!exceeds_drag_threshold(-5, 3));
        assert!(exceeds_drag_threshold(6, 0));
        assert!(exceeds_drag_threshold(0, -6));
    }

    #[test]
    fn multi_monitor_clamp_keeps_panel_inside_left_and_right_monitors() {
        // Primary monitor 0..1920, canvas 584, active panel 556 (inset = 14)
        assert_eq!(clamp_notch_x_to_monitor(-200, 584, 556, 0, 1920), -14);
        assert_eq!(clamp_notch_x_to_monitor(3000, 584, 556, 0, 1920), 1920 - 556 - 14);
        // Secondary monitor to the left: -1920..0
        assert_eq!(clamp_notch_x_to_monitor(-2500, 584, 556, -1920, 0), -1920 - 14);
        assert_eq!(clamp_notch_x_to_monitor(100, 584, 556, -1920, 0), -556 - 14);
    }

    #[test]
    fn expanded_auto_minimizes_on_focus_loss_unless_pinned_or_dragging() {
        // Normal case: Expanded had foreground (hwnd=100), user clicks Chrome (hwnd=200) -> minimize
        assert!(should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            false,
            false,
            false,
            true,
            100,
            100,
            200
        ));
        // Still focused on Nyxibel (hwnd=100) -> stay open
        assert!(!should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            false,
            false,
            false,
            true,
            100,
            100,
            100
        ));
        // Pinned open -> stay open even when another app is clicked
        assert!(!should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            true,
            false,
            false,
            true,
            100,
            100,
            200
        ));
        // Mid slider/header drag or in context menu -> stay open
        assert!(!should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            false,
            true,
            false,
            true,
            100,
            100,
            200
        ));
        assert!(!should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            false,
            false,
            true,
            true,
            100,
            100,
            200
        ));
        // Foreground-lock fallback: Nyxibel couldn't take foreground (initial=200), user switches to 300 -> minimize
        assert!(should_auto_minimize_on_focus_change(
            IslandStage::Expanded,
            false,
            false,
            false,
            false,
            100,
            200,
            300
        ));
    }
}
