use std::collections::HashMap;
use std::path::Path;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1Factory1, ID2D1GeometrySink, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_LINE_JOIN_ROUND, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapCacheOnDemand, WICBitmapEncoderNoCache,
};
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_QUERY_VALUE, REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, SystemParametersInfoW, HICON, ICONINFO, NONCLIENTMETRICSW,
    SPI_GETNONCLIENTMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Shared brand geometry (also used by build.rs).
pub mod brand_math {
    include!("../brand_math.rs");
}

/// Lightweight floating-point RGBA color (`0.0..=1.0`) mapping directly to `D2D1_COLOR_F`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorF {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorF {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    #[inline]
    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    #[inline]
    pub fn with_alpha(mut self, factor: f32) -> Self {
        self.a = (self.a * factor).clamp(0.0, 1.0);
        self
    }

    #[inline]
    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

/// Shared Direct2D 1.1 & DirectWrite factory state with cached text formats and layouts.
/// Uses Windows' system-wide font cache (zero `.ttf` heap copies) with automatic Win11 -> Win10 font fallback.
pub struct D2dContext {
    pub d2d_factory: ID2D1Factory1,
    pub dwrite_factory: IDWriteFactory,
    font_family: Vec<u16>,
    formats: HashMap<(u16, bool), IDWriteTextFormat>,
    layouts: HashMap<(String, u16, bool), (IDWriteTextLayout, f32)>,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {}", e))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {}", e))?;

            let font_family = detect_windows_ui_font(&dwrite_factory);

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                font_family,
                formats: HashMap::with_capacity(16),
                layouts: HashMap::with_capacity(128),
            })
        }
    }

    fn get_or_create_format(&mut self, logical_px: f32, semibold: bool) -> Option<IDWriteTextFormat> {
        let key = ((logical_px * 10.0).round() as u16, semibold);
        if let Some(fmt) = self.formats.get(&key) {
            return Some(fmt.clone());
        }
        unsafe {
            let weight = if semibold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let fmt = self
                .dwrite_factory
                .CreateTextFormat(
                    PCWSTR(self.font_family.as_ptr()),
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    logical_px,
                    w!("en-us"),
                )
                .ok()?;
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            self.formats.insert(key, fmt.clone());
            Some(fmt)
        }
    }

    pub fn get_or_create_layout(
        &mut self,
        text: &str,
        logical_px: f32,
        semibold: bool,
    ) -> Option<(IDWriteTextLayout, f32)> {
        let size_key = (logical_px * 10.0).round() as u16;
        let cache_key = (text.to_string(), size_key, semibold);
        if let Some(hit) = self.layouts.get(&cache_key) {
            return Some(hit.clone());
        }
        // Keep cache bounded so private RAM stays tiny even over weeks of uptime
        if self.layouts.len() >= 160 {
            self.layouts.clear();
        }
        let fmt = self.get_or_create_format(logical_px, semibold)?;
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let layout = self
                .dwrite_factory
                .CreateTextLayout(&wide, &fmt, 2000.0, 200.0)
                .ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut metrics);
            let width = metrics.widthIncludingTrailingWhitespace;
            self.layouts.insert(cache_key, (layout.clone(), width));
            Some((layout, width))
        }
    }

    pub fn measure_text(&mut self, text: &str, logical_px: f32, semibold: bool) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.get_or_create_layout(text, logical_px, semibold)
            .map(|(_, w)| w)
            .unwrap_or(0.0)
    }
}

unsafe fn reg_read_sz_w(root: HKEY, sub: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut hkey = HKEY::default();
    if RegOpenKeyExW(root, sub, 0, KEY_QUERY_VALUE, &mut hkey).is_err() {
        return None;
    }
    let mut ty = REG_VALUE_TYPE::default();
    let mut buf = [0u16; 64];
    let mut bytes = (buf.len() * 2) as u32;
    let ok = RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut ty),
        Some(buf.as_mut_ptr() as *mut u8),
        Some(&mut bytes),
    )
    .is_ok();
    let _ = RegCloseKey(hkey);
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

unsafe fn reg_read_dword_w(root: HKEY, sub: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut hkey = HKEY::default();
    if RegOpenKeyExW(root, sub, 0, KEY_QUERY_VALUE, &mut hkey).is_err() {
        return None;
    }
    let mut ty = REG_VALUE_TYPE::default();
    let mut val = 0u32;
    let mut bytes = 4u32;
    let ok = RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut ty),
        Some(&mut val as *mut u32 as *mut u8),
        Some(&mut bytes),
    )
    .is_ok();
    let _ = RegCloseKey(hkey);
    if ok {
        Some(val)
    } else {
        None
    }
}

/// Returns `(apps_use_light_theme, system_uses_light_theme)`; defaults to dark when unset.
pub fn query_windows_light_theme() -> (bool, bool) {
    unsafe {
        let sub = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let apps = reg_read_dword_w(HKEY_CURRENT_USER, sub, w!("AppsUseLightTheme")).unwrap_or(0) != 0;
        let sys = reg_read_dword_w(HKEY_CURRENT_USER, sub, w!("SystemUsesLightTheme")).unwrap_or(0) != 0;
        (apps, sys)
    }
}

unsafe fn font_exists(c: &IDWriteFontCollection, name_nul: &[u16]) -> bool {
    let mut idx = 0u32;
    let mut exists = BOOL(0);
    c.FindFamilyName(PCWSTR(name_nul.as_ptr()), &mut idx, &mut exists).is_ok() && exists.as_bool()
}

/// Follows the active Windows UI font (Settings / personalised message font), preferring
/// `Segoe UI Variable Text` on stock Windows 11 and `Segoe UI` on Windows 10.
unsafe fn detect_windows_ui_font(dwrite: &IDWriteFactory) -> Vec<u16> {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

    let mut face = String::new();
    let mut ncm: NONCLIENTMETRICSW = std::mem::zeroed();
    ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
    if SystemParametersInfoW(
        SPI_GETNONCLIENTMETRICS,
        ncm.cbSize,
        Some(&mut ncm as *mut NONCLIENTMETRICSW as *mut std::ffi::c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .is_ok()
    {
        let name = ncm.lfMessageFont.lfFaceName;
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        face = String::from_utf16_lossy(&name[..end]);
    }

    let build = reg_read_sz_w(
        HKEY_LOCAL_MACHINE,
        w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
        w!("CurrentBuildNumber"),
    )
    .and_then(|s| s.trim().parse::<u32>().ok())
    .unwrap_or(0);
    let is_win11 = build >= 22000;

    let mut coll: Option<IDWriteFontCollection> = None;
    if dwrite.GetSystemFontCollection(&mut coll, false).is_ok() {
        if let Some(c) = coll {
            let custom = !face.is_empty() && !face.eq_ignore_ascii_case("Segoe UI");
            if custom && font_exists(&c, &wide(&face)) {
                return wide(&face);
            }
            if is_win11 && font_exists(&c, &wide("Segoe UI Variable Text")) {
                return wide("Segoe UI Variable Text");
            }
            if !face.is_empty() && font_exists(&c, &wide(&face)) {
                return wide(&face);
            }
        }
    }
    wide("Segoe UI")
}

/// Builds an adaptive Nyxibel `HICON` (`with_tile` = app icon, otherwise frameless tray glyph).
pub unsafe fn create_nyxibel_hicon(size: i32, light: bool, with_tile: bool) -> HICON {
    let size = size.max(16);
    let px = brand_math::sample_nyxibel_icon_rgba(size as u32, light, with_tile);
    let color = CreateBitmap(size, size, 1, 32, Some(px.as_ptr() as *const std::ffi::c_void));
    let mask_bytes = vec![0u8; ((size * size) / 8).max(1) as usize];
    let mask = CreateBitmap(size, size, 1, 1, Some(mask_bytes.as_ptr() as *const std::ffi::c_void));
    let ii = ICONINFO {
        fIcon: true.into(),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&ii).unwrap_or_default();
    let _ = DeleteObject(color);
    let _ = DeleteObject(mask);
    icon
}

impl PaintCanvas<'_> {
    /// Draws the Nyxibel mark as native vector geometry.
    #[allow(dead_code)]
    pub fn draw_nyxibel_mark(&self, x: f32, y: f32, size: f32, light: bool, with_tile: bool) {
        use brand_math::*;
        let (g0, gs) = if with_tile { GLYPH_TILE } else { GLYPH_BARE };
        let rs = if with_tile { R_TILE } else { R_BARE };
        let (ribbon_c, wing_c) = if with_tile {
            let p = tile_palette(light);
            if with_tile {
                self.fill_rrect(x, y, size, size, size * 0.225, ColorF::from_rgba8(p.0 .0, p.0 .1, p.0 .2, 255));
                self.stroke_rrect(
                    x + 0.5,
                    y + 0.5,
                    size - 1.0,
                    size - 1.0,
                    size * 0.225,
                    1.0,
                    ColorF::from_rgba8(p.1 .0, p.1 .1, p.1 .2, 255),
                );
            }
            (p.2, p.3)
        } else {
            bare_palette(light)
        };
        let map = |(u, v): (f32, f32)| (x + size * (g0 + u * gs), y + size * (g0 + v * gs));
        let w = 2.0 * rs * gs * size;
        let rc = ColorF::from_rgba8(ribbon_c.0, ribbon_c.1, ribbon_c.2, 255);
        let wc = ColorF::from_rgba8(wing_c.0, wing_c.1, wing_c.2, 255);
        let (a, b, c) = (map(RIBBON[0]), map(RIBBON[1]), map(RIBBON[2]));
        self.stroke_path(a, false, w, rc, |sink| unsafe {
            sink.AddLine(D2D_POINT_2F { x: b.0, y: b.1 });
            sink.AddLine(D2D_POINT_2F { x: c.0, y: c.1 });
        });
        let (e, f) = (map(WING[0]), map(WING[1]));
        self.stroke_path(e, false, w, wc, |sink| unsafe {
            sink.AddLine(D2D_POINT_2F { x: f.0, y: f.1 });
        });
    }
}

/// Reusable per-target Direct2D brush & stroke style (zero per-draw COM allocations!).
pub struct PaintResources {
    pub brush: ID2D1SolidColorBrush,
    pub round_stroke: ID2D1StrokeStyle,
}

impl PaintResources {
    pub fn new(rt: &ID2D1RenderTarget, factory: &ID2D1Factory1) -> Result<Self, String> {
        unsafe {
            let brush = rt
                .CreateSolidColorBrush(&ColorF::TRANSPARENT.to_d2d(), None)
                .map_err(|e| format!("CreateSolidColorBrush failed: {}", e))?;
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 4.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let round_stroke = ID2D1Factory::CreateStrokeStyle(factory, &props, None)
                .map_err(|e| format!("CreateStrokeStyle failed: {}", e))?;
            Ok(Self {
                brush,
                round_stroke,
            })
        }
    }
}

/// High-level GPU Direct2D painter operating directly in DPI-independent logical coordinates (DIPs).
pub struct PaintCanvas<'a> {
    pub ctx: &'a mut D2dContext,
    pub rt: &'a ID2D1RenderTarget,
    pub res: &'a PaintResources,
}

impl<'a> PaintCanvas<'a> {
    pub fn new(
        ctx: &'a mut D2dContext,
        rt: &'a ID2D1RenderTarget,
        res: &'a PaintResources,
    ) -> Self {
        Self { ctx, rt, res }
    }

    #[inline]
    fn set_color(&self, color: ColorF) {
        unsafe {
            self.res.brush.SetColor(&color.to_d2d());
        }
    }

    pub fn clear(&self, color: ColorF) {
        unsafe {
            self.rt.Clear(Some(&color.to_d2d()));
        }
    }

    pub fn fill_rrect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: ColorF) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.002 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };
        self.set_color(color);
        unsafe {
            self.rt.FillRoundedRectangle(&rr, &self.res.brush);
        }
    }

    pub fn stroke_rrect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        stroke_w: f32,
        color: ColorF,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.002 {
            return;
        }
        let rad = r.min(w * 0.5).min(h * 0.5).max(0.0);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rad,
            radiusY: rad,
        };
        self.set_color(color);
        unsafe {
            self.rt
                .DrawRoundedRectangle(&rr, &self.res.brush, stroke_w, &self.res.round_stroke);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: ColorF) {
        if r <= 0.0 || color.a <= 0.002 {
            return;
        }
        let ell = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        self.set_color(color);
        unsafe {
            self.rt.FillEllipse(&ell, &self.res.brush);
        }
    }

    pub fn draw_line(&self, x0: f32, y0: f32, x1: f32, y1: f32, stroke_w: f32, color: ColorF) {
        if color.a <= 0.002 {
            return;
        }
        self.set_color(color);
        unsafe {
            self.rt.DrawLine(
                D2D_POINT_2F { x: x0, y: y0 },
                D2D_POINT_2F { x: x1, y: y1 },
                &self.res.brush,
                stroke_w,
                &self.res.round_stroke,
            );
        }
    }

    pub fn fill_path<F>(&self, start: (f32, f32), color: ColorF, build: F)
    where
        F: FnOnce(&ID2D1GeometrySink),
    {
        if color.a <= 0.002 {
            return;
        }
        unsafe {
            let Ok(geo) = self.ctx.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: start.0,
                    y: start.1,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            build(&sink);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_ok() {
                self.set_color(color);
                self.rt.FillGeometry(&geo, &self.res.brush, None);
            }
        }
    }

    pub fn stroke_path<F>(&self, start: (f32, f32), closed: bool, stroke_w: f32, color: ColorF, build: F)
    where
        F: FnOnce(&ID2D1GeometrySink),
    {
        if color.a <= 0.002 {
            return;
        }
        unsafe {
            let Ok(geo) = self.ctx.d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: start.0,
                    y: start.1,
                },
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            build(&sink);
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_ok() {
                self.set_color(color);
                self.rt
                    .DrawGeometry(&geo, &self.res.brush, stroke_w, &self.res.round_stroke);
            }
        }
    }

    /// Draws a flush top-edge hardware "Notch" silhouette (`y = 0` flat top bezel, smooth concave top ears,
    /// and rounded bottom corners) with a clean open bottom/side border (no harsh line along `y = 0`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_notch_capsule(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        ear_r: f32,
        bottom_r: f32,
        fill: ColorF,
        outer_border: ColorF,
        inner_border: ColorF,
    ) {
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let ear = ear_r.min(h * 0.40).max(0.0);
        let r = bottom_r.min(w * 0.45).min((h - ear).max(2.0)).max(2.0);
        let k = r * 0.552_284_8;

        let build_notch = |sink: &ID2D1GeometrySink, inset: f32| unsafe {
            let lx = x + inset;
            let rx = x + w - inset;
            let by = y + h - inset;
            let br = (r - inset).max(1.5);
            let bk = br * 0.552_284_8;
            let er = ear;

            // Left concave shoulder ear curving down from top bezel y=0 into left wall
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: lx - er * 0.35, y },
                point2: D2D_POINT_2F { x: lx, y: y + er * 0.35 },
                point3: D2D_POINT_2F { x: lx, y: y + er },
            });
            // Left wall down to bottom-left curve
            sink.AddLine(D2D_POINT_2F { x: lx, y: by - br });
            // Bottom-left rounded corner
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: lx, y: by - br + bk },
                point2: D2D_POINT_2F { x: lx + br - bk, y: by },
                point3: D2D_POINT_2F { x: lx + br, y: by },
            });
            // Bottom edge
            sink.AddLine(D2D_POINT_2F { x: rx - br, y: by });
            // Bottom-right rounded corner
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: rx - br + bk, y: by },
                point2: D2D_POINT_2F { x: rx, y: by - br + bk },
                point3: D2D_POINT_2F { x: rx, y: by - br },
            });
            // Right wall up to right concave ear
            sink.AddLine(D2D_POINT_2F { x: rx, y: y + er });
            // Right concave shoulder ear flaring out smoothly into top bezel y=0
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: rx, y: y + er * 0.35 },
                point2: D2D_POINT_2F { x: rx + er * 0.35, y },
                point3: D2D_POINT_2F { x: rx + er, y },
            });
        };

        // 1. Subtle outer dark keyline
        let _ = k;
        self.fill_path((x - ear - 0.8, y), outer_border, |sink| {
            build_notch(sink, -0.8);
        });
        // 2. Main matte #1F1F1F Notch body
        self.fill_path((x - ear, y), fill, |sink| {
            build_notch(sink, 0.0);
        });
        // 3. Clean 1px open Fluent inner highlight strictly along sides & bottom (seamless top bezel!)
        self.stroke_path((x - ear + 0.5, y), false, 1.0, inner_border, |sink| {
            build_notch(sink, 0.5);
        });
    }

    /// Strokes a smooth cubic Bezier polyline through `points` (used for the 5-band Equalizer response curve).
    #[allow(dead_code)]
    pub fn stroke_smooth_curve(&self, points: &[(f32, f32)], stroke_w: f32, color: ColorF) {
        if points.len() < 2 || color.a <= 0.002 {
            return;
        }
        self.stroke_path(points[0], false, stroke_w, color, |sink| {
            for i in 0..points.len() - 1 {
                let (x0, y0) = points[i];
                let (x1, y1) = points[i + 1];
                let mid_x = (x0 + x1) * 0.5;
                let seg = D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: mid_x, y: y0 },
                    point2: D2D_POINT_2F { x: mid_x, y: y1 },
                    point3: D2D_POINT_2F { x: x1, y: y1 },
                };
                unsafe {
                    sink.AddBezier(&seg);
                }
            }
        });
    }

    pub fn measure_text(&mut self, text: &str, logical_px: f32, semibold: bool) -> f32 {
        self.ctx.measure_text(text, logical_px, semibold)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        text: &str,
        logical_x: f32,
        logical_y: f32,
        logical_px: f32,
        semibold: bool,
        rgb: (u8, u8, u8),
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.01 || text.is_empty() {
            return;
        }
        let Some((layout, _)) = self.ctx.get_or_create_layout(text, logical_px, semibold) else {
            return;
        };
        self.set_color(ColorF {
            r: rgb.0 as f32 / 255.0,
            g: rgb.1 as f32 / 255.0,
            b: rgb.2 as f32 / 255.0,
            a,
        });
        unsafe {
            self.rt.DrawTextLayout(
                D2D_POINT_2F {
                    x: logical_x,
                    y: logical_y,
                },
                &layout,
                &self.res.brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }
}

/// Renders any Direct2D + DirectWrite scene directly into a PNG file using built-in Windows WIC (`windowscodecs.dll`).
pub fn render_png_with_wic<F>(
    ctx: &mut D2dContext,
    logical_w: f32,
    logical_h: f32,
    scale: f32,
    out_path: &Path,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(&mut D2dContext, &ID2D1RenderTarget, &PaintResources),
{
    let phys_w = ((logical_w * scale).round() as u32).max(1);
    let phys_h = ((logical_h * scale).round() as u32).max(1);
    let dpi = 96.0 * scale;

    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance WICImagingFactory failed: {}", e))?;

        let wic_bmp = wic
            .CreateBitmap(
                phys_w,
                phys_h,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnDemand,
            )
            .map_err(|e| format!("WIC CreateBitmap failed: {}", e))?;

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
        rt.BeginDraw();
        draw_fn(ctx, &rt, &res);
        rt.EndDraw(None, None)
            .map_err(|e| format!("D2D EndDraw failed: {}", e))?;

        let stream = wic
            .CreateStream()
            .map_err(|e| format!("WIC CreateStream failed: {}", e))?;
        let wide_path: Vec<u16> = out_path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // GENERIC_WRITE = 0x4000_0000
        stream
            .InitializeFromFilename(PCWSTR(wide_path.as_ptr()), 0x4000_0000)
            .map_err(|e| format!("WIC InitializeFromFilename failed: {}", e))?;

        let encoder = wic
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .map_err(|e| format!("WIC CreateEncoder PNG failed: {}", e))?;
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .map_err(|e| format!("WIC Encoder Initialize failed: {}", e))?;

        let mut frame_opt: Option<IWICBitmapFrameEncode> = None;
        encoder
            .CreateNewFrame(&mut frame_opt, std::ptr::null_mut())
            .map_err(|e| format!("WIC CreateNewFrame failed: {}", e))?;
        let frame = frame_opt.ok_or_else(|| String::from("WIC frame was None"))?;
        frame
            .Initialize(None)
            .map_err(|e| format!("WIC Frame Initialize failed: {}", e))?;
        frame
            .SetSize(phys_w, phys_h)
            .map_err(|e| format!("WIC Frame SetSize failed: {}", e))?;
        let mut pf = GUID_WICPixelFormat32bppPBGRA;
        frame
            .SetPixelFormat(&mut pf)
            .map_err(|e| format!("WIC Frame SetPixelFormat failed: {}", e))?;
        frame
            .WriteSource(&wic_bmp, std::ptr::null())
            .map_err(|e| format!("WIC Frame WriteSource failed: {}", e))?;
        frame
            .Commit()
            .map_err(|e| format!("WIC Frame Commit failed: {}", e))?;
        encoder
            .Commit()
            .map_err(|e| format!("WIC Encoder Commit failed: {}", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::brand_math::sample_nyxibel_icon_rgba;

    #[test]
    fn adaptive_icon_has_transparent_corners_and_distinct_light_dark_palettes() {
        let dark_tile = sample_nyxibel_icon_rgba(32, false, true);
        let light_tile = sample_nyxibel_icon_rgba(32, true, true);
        assert_eq!(dark_tile[3], 0);
        assert_eq!(light_tile[3], 0);
        let idx = (16 * 32 + 4) * 4;
        assert_eq!(dark_tile[idx + 3], 255);
        assert_eq!(light_tile[idx + 3], 255);
        assert!(light_tile[idx] > dark_tile[idx]);

        let dark_tray = sample_nyxibel_icon_rgba(32, false, false);
        let light_tray = sample_nyxibel_icon_rgba(32, true, false);
        assert_eq!(dark_tray[3], 0);
        let blade_idx = (16 * 32 + 9) * 4;
        assert!(dark_tray[blade_idx + 3] > 200);
        assert!(light_tray[blade_idx + 3] > 200);
        assert_ne!(dark_tray[blade_idx + 2], light_tray[blade_idx + 2]);
    }
}
