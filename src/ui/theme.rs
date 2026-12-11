use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;

use super::d2d::ColorF;

/// Minimalist Windows 11 Fluent / Flat-Material Notch design tokens (flush top bezel, zero AI-slop).
pub struct FluentTheme {
    pub canvas_w: f32,
    pub canvas_h: f32,
    pub top_margin: f32,
    pub notch_ear_r: f32,

    pub compact_w: f32,
    pub compact_h: f32,
    pub compact_radius: f32,

    pub hover_w: f32,
    pub hover_radius: f32,

    pub long_w: f32,
    pub long_h: f32,
    pub long_radius: f32,

    // Flat neutral Win11 Flyout surfaces
    pub surface_base: ColorF,
    pub surface_subtle: ColorF,
    pub surface_hover: ColorF,
    pub surface_selected: ColorF,
    pub divider: ColorF,
    pub border_inner: ColorF,
    pub border_outer: ColorF,

    // Single flat Windows 11 Accent + neutral semantic tones
    pub accent: ColorF,
    pub accent_rgb: (u8, u8, u8),
    pub track_bg: ColorF,
    pub danger: ColorF,
    pub danger_rgb: (u8, u8, u8),

    pub text_primary: (u8, u8, u8),
    pub text_secondary: (u8, u8, u8),
    pub text_muted: (u8, u8, u8),
}

impl Default for FluentTheme {
    fn default() -> Self {
        let accent_rgb = read_win11_accent_rgb().unwrap_or((96, 205, 255));
        Self {
            canvas_w: 564.0,
            canvas_h: 396.0,
            top_margin: 0.0, // Flush to monitor top edge (true Notch!)
            notch_ear_r: 8.5,

            compact_w: 268.0,
            compact_h: 30.0,
            compact_radius: 13.0,

            hover_w: 348.0,
            hover_radius: 15.0,

            long_w: 536.0,
            long_h: 376.0,
            long_radius: 18.0,

            surface_base: rgba(24, 24, 24, 250),     // Crisp Notch matte #181818
            surface_subtle: rgba(38, 38, 38, 242),   // #262626
            surface_hover: rgba(52, 52, 52, 246),    // #343434
            surface_selected: rgba(46, 46, 46, 250), // #2E2E2E
            divider: rgba(255, 255, 255, 16),
            border_inner: rgba(255, 255, 255, 24),
            border_outer: rgba(0, 0, 0, 150),

            accent: rgba(accent_rgb.0, accent_rgb.1, accent_rgb.2, 255),
            accent_rgb,
            track_bg: rgba(70, 70, 70, 225),
            danger: rgba(255, 107, 107, 255),
            danger_rgb: (255, 107, 107),

            text_primary: (244, 244, 244),
            text_secondary: (172, 172, 172),
            text_muted: (122, 122, 122),
        }
    }
}

/// Reads Windows 10/11 user accent color via `DwmGetColorizationColor`, lifted gently for dark-mode contrast.
pub fn read_win11_accent_rgb() -> Option<(u8, u8, u8)> {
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
        let nr = (r + (255.0 - r) * lift).clamp(110.0, 248.0) as u8;
        let ng = (g + (255.0 - g) * lift).clamp(110.0, 248.0) as u8;
        let nb = (b + (255.0 - b) * lift).clamp(110.0, 248.0) as u8;
        Some((nr, ng, nb))
    }
}

#[inline]
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> ColorF {
    ColorF::from_rgba8(r, g, b, a)
}

#[inline]
pub fn with_alpha(c: ColorF, alpha_factor: f32) -> ColorF {
    c.with_alpha(alpha_factor)
}

#[inline]
pub fn lerp_color(a: ColorF, b: ColorF, t: f32) -> ColorF {
    let t = t.clamp(0.0, 1.0);
    ColorF {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}
