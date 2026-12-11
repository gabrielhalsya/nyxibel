use windows::Win32::Graphics::Direct2D::Common::{D2D1_BEZIER_SEGMENT, D2D_POINT_2F};

use crate::core::{BtPeripheralKind, DeviceKind, WiredPeripheralKind};

use super::d2d::{ColorF, PaintCanvas};
use super::theme::{lerp_color, rgba, with_alpha};
use super::LogicalRect;

/// Authentic Windows 11 WinUI 3 ToggleSwitch rendered on GPU Direct2D with smooth `anim_t` (`0.0` OFF -> `1.0` ON).
#[allow(clippy::too_many_arguments)]
pub fn draw_win11_switch(
    canvas: &PaintCanvas,
    rect: &LogicalRect,
    anim_t: f32,
    is_busy: bool,
    accent: ColorF,
    hovered: bool,
    alpha: f32,
) {
    let t = anim_t.clamp(0.0, 1.0);
    let r = rect.h * 0.5;

    let off_fill = if hovered {
        rgba(52, 52, 52, 240)
    } else {
        rgba(38, 38, 38, 240)
    };
    let on_fill = if is_busy {
        with_alpha(accent, 0.55)
    } else {
        accent
    };
    let track_col = lerp_color(off_fill, on_fill, t);

    canvas.fill_rrect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        r,
        with_alpha(track_col, alpha),
    );

    if t < 0.96 {
        let border_col = rgba(154, 154, 154, ((1.0 - t) * 210.0 * alpha) as u8);
        canvas.stroke_rrect(
            rect.x + 0.6,
            rect.y + 0.6,
            rect.w - 1.2,
            rect.h - 1.2,
            (r - 0.6).max(1.0),
            1.1,
            border_col,
        );
    }

    let knob_d = if hovered { 13.0 } else { 11.5 };
    let pad = (rect.h - knob_d) * 0.5;
    let travel = (rect.w - pad * 2.0 - knob_d).max(0.0);
    let pos_t = if is_busy { 0.5 } else { t };
    let knob_cx = rect.x + pad + travel * pos_t + knob_d * 0.5;
    let knob_cy = rect.y + rect.h * 0.5;

    let knob_col = lerp_color(rgba(210, 210, 210, 255), rgba(18, 18, 18, 255), t);
    canvas.fill_circle(knob_cx, knob_cy, knob_d * 0.5, with_alpha(knob_col, alpha));
}

#[allow(clippy::too_many_arguments)]
pub fn draw_speaker_icon(
    canvas: &PaintCanvas,
    cx: f32,
    cy: f32,
    s: f32,
    volume: f32,
    muted: bool,
    color: ColorF,
    slash_color: ColorF,
) {
    let col = if muted { slash_color } else { color };

    canvas.fill_path((cx - s * 0.72, cy - s * 0.26), col, |sink| unsafe {
        sink.AddLine(D2D_POINT_2F { x: cx - s * 0.36, y: cy - s * 0.26 });
        sink.AddLine(D2D_POINT_2F { x: cx + s * 0.04, y: cy - s * 0.64 });
        sink.AddLine(D2D_POINT_2F { x: cx + s * 0.04, y: cy + s * 0.64 });
        sink.AddLine(D2D_POINT_2F { x: cx - s * 0.36, y: cy + s * 0.26 });
        sink.AddLine(D2D_POINT_2F { x: cx - s * 0.72, y: cy + s * 0.26 });
    });

    if muted {
        let sw = (s * 0.19).max(1.3);
        canvas.draw_line(cx + s * 0.28, cy - s * 0.34, cx + s * 0.78, cy + s * 0.34, sw, col);
        canvas.draw_line(cx + s * 0.78, cy - s * 0.34, cx + s * 0.28, cy + s * 0.34, sw, col);
    } else {
        let sw = (s * 0.17).max(1.2);
        if volume > 0.02 {
            canvas.stroke_path((cx + s * 0.30, cy - s * 0.30), false, sw, col, |sink| unsafe {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: cx + s * 0.50, y: cy - s * 0.10 },
                    point2: D2D_POINT_2F { x: cx + s * 0.50, y: cy + s * 0.10 },
                    point3: D2D_POINT_2F { x: cx + s * 0.30, y: cy + s * 0.30 },
                });
            });
        }
        if volume > 0.48 {
            canvas.stroke_path((cx + s * 0.54, cy - s * 0.54), false, sw, col, |sink| unsafe {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: cx + s * 0.84, y: cy - s * 0.18 },
                    point2: D2D_POINT_2F { x: cx + s * 0.84, y: cy + s * 0.18 },
                    point3: D2D_POINT_2F { x: cx + s * 0.54, y: cy + s * 0.54 },
                });
            });
        }
    }
}

pub fn draw_mic_icon(
    canvas: &PaintCanvas,
    cx: f32,
    cy: f32,
    s: f32,
    muted: bool,
    color: ColorF,
    slash_color: ColorF,
) {
    let col = if muted { slash_color } else { color };

    canvas.fill_rrect(cx - s * 0.26, cy - s * 0.70, s * 0.52, s * 0.84, s * 0.26, col);

    let sw = (s * 0.17).max(1.2);
    canvas.stroke_path((cx - s * 0.52, cy - s * 0.04), false, sw, col, |sink| unsafe {
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: cx - s * 0.52, y: cy + s * 0.54 },
            point2: D2D_POINT_2F { x: cx + s * 0.52, y: cy + s * 0.54 },
            point3: D2D_POINT_2F { x: cx + s * 0.52, y: cy - s * 0.04 },
        });
    });
    canvas.draw_line(cx, cy + s * 0.36, cx, cy + s * 0.72, sw, col);
    canvas.draw_line(cx - s * 0.34, cy + s * 0.72, cx + s * 0.34, cy + s * 0.72, sw, col);

    if muted {
        canvas.draw_line(
            cx - s * 0.64,
            cy - s * 0.60,
            cx + s * 0.64,
            cy + s * 0.60,
            (s * 0.20).max(1.4),
            col,
        );
    }
}

pub fn draw_headphones_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    canvas.stroke_path(
        (cx - s * 0.66, cy + s * 0.14),
        false,
        (s * 0.19).max(1.4),
        color,
        |sink| unsafe {
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: cx - s * 0.66, y: cy - s * 0.74 },
                point2: D2D_POINT_2F { x: cx + s * 0.66, y: cy - s * 0.74 },
                point3: D2D_POINT_2F { x: cx + s * 0.66, y: cy + s * 0.14 },
            });
        },
    );

    for sign in [-1.0f32, 1.0f32] {
        let ex = cx + sign * s * 0.60;
        canvas.fill_rrect(ex - s * 0.17, cy + s * 0.02, s * 0.34, s * 0.56, s * 0.13, color);
    }
}

pub fn draw_bluetooth_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    canvas.stroke_path(
        (cx - s * 0.40, cy - s * 0.36),
        false,
        (s * 0.18).max(1.3),
        color,
        |sink| unsafe {
            sink.AddLine(D2D_POINT_2F { x: cx + s * 0.40, y: cy + s * 0.36 });
            sink.AddLine(D2D_POINT_2F { x: cx, y: cy + s * 0.74 });
            sink.AddLine(D2D_POINT_2F { x: cx, y: cy - s * 0.74 });
            sink.AddLine(D2D_POINT_2F { x: cx + s * 0.40, y: cy - s * 0.36 });
            sink.AddLine(D2D_POINT_2F { x: cx - s * 0.40, y: cy + s * 0.36 });
        },
    );
}

pub fn draw_display_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    let sw = (s * 0.17).max(1.3);
    canvas.stroke_rrect(cx - s * 0.70, cy - s * 0.50, s * 1.40, s * 0.80, s * 0.10, sw, color);
    canvas.draw_line(cx - s * 0.30, cy + s * 0.62, cx + s * 0.30, cy + s * 0.62, sw, color);
    canvas.draw_line(cx, cy + s * 0.30, cx, cy + s * 0.62, sw, color);
}

pub fn draw_mouse_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    canvas.stroke_rrect(
        cx - s * 0.46,
        cy - s * 0.70,
        s * 0.92,
        s * 1.40,
        s * 0.46,
        (s * 0.16).max(1.2),
        color,
    );
    canvas.draw_line(cx, cy - s * 0.42, cx, cy - s * 0.14, (s * 0.18).max(1.3), color);
}

pub fn draw_keyboard_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    canvas.stroke_rrect(
        cx - s * 0.72,
        cy - s * 0.44,
        s * 1.44,
        s * 0.88,
        s * 0.16,
        (s * 0.16).max(1.2),
        color,
    );
    for dx in [-0.40f32, -0.14, 0.14, 0.40] {
        canvas.fill_rrect(
            cx + dx * s - s * 0.07,
            cy - s * 0.16,
            s * 0.14,
            s * 0.14,
            s * 0.03,
            color,
        );
    }
    canvas.fill_rrect(cx - s * 0.34, cy + s * 0.14, s * 0.68, s * 0.12, s * 0.04, color);
}

pub fn draw_peripheral_icon(
    canvas: &PaintCanvas,
    kind: BtPeripheralKind,
    cx: f32,
    cy: f32,
    s: f32,
    color: ColorF,
) {
    match kind {
        BtPeripheralKind::Mouse => draw_mouse_icon(canvas, cx, cy, s, color),
        BtPeripheralKind::Keyboard => draw_keyboard_icon(canvas, cx, cy, s, color),
        BtPeripheralKind::Wearable => {
            canvas.stroke_rrect(
                cx - s * 0.42,
                cy - s * 0.48,
                s * 0.84,
                s * 0.96,
                s * 0.22,
                (s * 0.16).max(1.2),
                color,
            );
            canvas.fill_rrect(cx - s * 0.22, cy - s * 0.72, s * 0.44, s * 0.20, s * 0.05, color);
            canvas.fill_rrect(cx - s * 0.22, cy + s * 0.52, s * 0.44, s * 0.20, s * 0.05, color);
        }
        BtPeripheralKind::Gamepad | BtPeripheralKind::Other => {
            draw_bluetooth_icon(canvas, cx, cy, s, color)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_device_kind_icon(
    canvas: &PaintCanvas,
    kind: DeviceKind,
    cx: f32,
    cy: f32,
    s: f32,
    volume: f32,
    muted: bool,
    color: ColorF,
    muted_color: ColorF,
) {
    if muted && kind != DeviceKind::Microphone {
        draw_speaker_icon(canvas, cx, cy, s, volume, true, muted_color, muted_color);
        return;
    }
    match kind {
        DeviceKind::Bluetooth => draw_bluetooth_icon(canvas, cx, cy, s, color),
        DeviceKind::Headphones => draw_headphones_icon(canvas, cx, cy, s, color),
        DeviceKind::DisplayAudio => draw_display_icon(canvas, cx, cy, s, color),
        DeviceKind::Microphone => draw_mic_icon(canvas, cx, cy, s, muted, color, muted_color),
        DeviceKind::Speakers => draw_speaker_icon(canvas, cx, cy, s, volume, false, color, muted_color),
    }
}

/// Minimalist horizontal collapse line (`−`) icon.
pub fn draw_collapse_minus_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    canvas.draw_line(cx - s * 0.54, cy, cx + s * 0.54, cy, (s * 0.20).max(1.3), color);
}

/// Crisp horizontal battery icon with live charge fill + subtle leaf/bolt accent when Saver/Charging is active.
#[allow(clippy::too_many_arguments)]
pub fn draw_battery_icon(
    canvas: &PaintCanvas,
    cx: f32,
    cy: f32,
    s: f32,
    percent: u8,
    charging: bool,
    saver_on: bool,
    color: ColorF,
    fill_color: ColorF,
) {
    let bw = s * 2.15;
    let bh = s * 1.15;
    let bx = cx - bw * 0.5 - s * 0.12;
    let by = cy - bh * 0.5;
    let sw = (s * 0.16).max(1.1);

    canvas.stroke_rrect(bx, by, bw, bh, s * 0.22, sw, color);
    // Positive battery terminal cap on right
    canvas.fill_rrect(
        bx + bw + sw * 0.4,
        cy - bh * 0.22,
        s * 0.22,
        bh * 0.44,
        s * 0.08,
        color,
    );

    // Inner charge level bar
    let pad = sw + 0.9;
    let max_fw = (bw - pad * 2.0).max(1.0);
    let fw = (max_fw * (percent.min(100) as f32 / 100.0)).max(1.5);
    let fh = (bh - pad * 2.0).max(1.5);
    let bar_col = if saver_on {
        rgba(110, 212, 138, (fill_color.a * 255.0) as u8)
    } else if charging {
        rgba(110, 212, 138, (fill_color.a * 255.0) as u8)
    } else if percent <= 18 {
        rgba(255, 107, 107, (fill_color.a * 255.0) as u8)
    } else {
        fill_color
    };
    canvas.fill_rrect(bx + pad, by + pad, fw, fh, s * 0.10, bar_col);

    // Subtle crisp lightning bolt overlay when actively charging
    if charging {
        let bolt_col = rgba(20, 20, 22, (color.a * 240.0) as u8);
        canvas.stroke_path(
            (bx + bw * 0.56, by + bh * 0.14),
            false,
            (s * 0.18).max(1.1),
            bolt_col,
            |sink| unsafe {
                sink.AddLine(D2D_POINT_2F {
                    x: bx + bw * 0.36,
                    y: by + bh * 0.52,
                });
                sink.AddLine(D2D_POINT_2F {
                    x: bx + bw * 0.54,
                    y: by + bh * 0.52,
                });
                sink.AddLine(D2D_POINT_2F {
                    x: bx + bw * 0.40,
                    y: by + bh * 0.88,
                });
            },
        );
    }
}

/// Crisp Wi-Fi signal arcs icon (`signal_pct`: 0..=100; shows slash when `!enabled`).
#[allow(clippy::too_many_arguments)]
pub fn draw_wifi_icon(
    canvas: &PaintCanvas,
    cx: f32,
    cy: f32,
    s: f32,
    signal_pct: u8,
    enabled: bool,
    active_col: ColorF,
    dim_col: ColorF,
) {
    let sw = (s * 0.18).max(1.2);
    let base_y = cy + s * 0.52;
    let dot_col = if enabled && signal_pct > 0 {
        active_col
    } else {
        dim_col
    };
    canvas.fill_circle(cx, base_y, (s * 0.17).max(1.1), dot_col);

    let tiers: [(f32, u8); 3] = [(0.42, 20), (0.72, 50), (1.02, 78)];
    for (r_frac, threshold) in tiers {
        let col = if enabled && signal_pct >= threshold {
            active_col
        } else {
            dim_col
        };
        let r = s * r_frac;
        let dx = r * 0.72;
        let y_end = base_y - r * 0.55;
        let y_ctrl = base_y - r * 1.05;
        canvas.stroke_path((cx - dx, y_end), false, sw, col, |sink| unsafe {
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: cx - dx * 0.45, y: y_ctrl },
                point2: D2D_POINT_2F { x: cx + dx * 0.45, y: y_ctrl },
                point3: D2D_POINT_2F { x: cx + dx, y: y_end },
            });
        });
    }

    if !enabled {
        canvas.draw_line(
            cx - s * 0.68,
            cy + s * 0.52,
            cx + s * 0.68,
            cy - s * 0.62,
            (s * 0.19).max(1.3),
            dim_col,
        );
    }
}

/// Minimalist padlock icon for secured Wi-Fi networks.
pub fn draw_lock_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    let sw = (s * 0.20).max(1.1);
    canvas.stroke_path(
        (cx - s * 0.34, cy - s * 0.10),
        false,
        sw,
        color,
        |sink| unsafe {
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: D2D_POINT_2F { x: cx - s * 0.34, y: cy - s * 0.78 },
                point2: D2D_POINT_2F { x: cx + s * 0.34, y: cy - s * 0.78 },
                point3: D2D_POINT_2F { x: cx + s * 0.34, y: cy - s * 0.10 },
            });
        },
    );
    canvas.fill_rrect(
        cx - s * 0.52,
        cy - s * 0.12,
        s * 1.04,
        s * 0.78,
        s * 0.18,
        color,
    );
}

/// Crisp Sun icon for Screen Brightness controls.
pub fn draw_sun_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    let sw = (s * 0.17).max(1.15);
    canvas.fill_circle(cx, cy, s * 0.36, color);
    for i in 0..8 {
        let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
        let (sin_a, cos_a) = ang.sin_cos();
        canvas.draw_line(
            cx + cos_a * s * 0.56,
            cy + sin_a * s * 0.56,
            cx + cos_a * s * 0.84,
            cy + sin_a * s * 0.84,
            sw,
            color,
        );
    }
}

/// Vertical chevron (`down = true` -> `v`, `down = false` -> `^`) for collapsible EQ drawer.
pub fn draw_chevron_vertical_icon(
    canvas: &PaintCanvas,
    cx: f32,
    cy: f32,
    s: f32,
    down: bool,
    color: ColorF,
) {
    let dir = if down { 1.0f32 } else { -1.0f32 };
    let sw = (s * 0.22).max(1.3);
    canvas.stroke_path(
        (cx - s * 0.48, cy - dir * s * 0.24),
        false,
        sw,
        color,
        |sink| unsafe {
            sink.AddLine(D2D_POINT_2F {
                x: cx,
                y: cy + dir * s * 0.28,
            });
            sink.AddLine(D2D_POINT_2F {
                x: cx + s * 0.48,
                y: cy - dir * s * 0.24,
            });
        },
    );
}

/// Crisp USB plug / cable icon for Wired / Cable peripherals.
pub fn draw_usb_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    let sw = (s * 0.17).max(1.2);
    canvas.stroke_rrect(
        cx - s * 0.36,
        cy - s * 0.58,
        s * 0.72,
        s * 0.68,
        s * 0.10,
        sw,
        color,
    );
    canvas.fill_rrect(cx - s * 0.24, cy + s * 0.10, s * 0.48, s * 0.34, s * 0.08, color);
    canvas.draw_line(cx, cy + s * 0.44, cx, cy + s * 0.76, sw, color);
}

pub fn draw_wired_peripheral_icon(
    canvas: &PaintCanvas,
    kind: WiredPeripheralKind,
    cx: f32,
    cy: f32,
    s: f32,
    color: ColorF,
) {
    match kind {
        WiredPeripheralKind::Mouse => draw_mouse_icon(canvas, cx, cy, s, color),
        WiredPeripheralKind::Keyboard => draw_keyboard_icon(canvas, cx, cy, s, color),
        WiredPeripheralKind::Gamepad | WiredPeripheralKind::UsbDevice => {
            draw_usb_icon(canvas, cx, cy, s, color)
        }
    }
}

/// Minimalist Mobile Hotspot broadcast waves icon.
pub fn draw_hotspot_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, color: ColorF) {
    let sw = (s * 0.18).max(1.2);
    canvas.fill_circle(cx, cy + s * 0.12, s * 0.20, color);
    // Inner arcs
    for sign in [-1.0f32, 1.0f32] {
        canvas.stroke_path(
            (cx + sign * s * 0.42, cy - s * 0.28),
            false,
            sw,
            color,
            |sink| unsafe {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: cx + sign * s * 0.68, y: cy - s * 0.06 },
                    point2: D2D_POINT_2F { x: cx + sign * s * 0.68, y: cy + s * 0.28 },
                    point3: D2D_POINT_2F { x: cx + sign * s * 0.42, y: cy + s * 0.48 },
                });
            },
        );
        // Outer arcs
        canvas.stroke_path(
            (cx + sign * s * 0.68, cy - s * 0.56),
            false,
            sw,
            with_alpha(color, 0.72),
            |sink| unsafe {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: cx + sign * s * 1.06, y: cy - s * 0.20 },
                    point2: D2D_POINT_2F { x: cx + sign * s * 1.06, y: cy + s * 0.42 },
                    point3: D2D_POINT_2F { x: cx + sign * s * 0.68, y: cy + s * 0.72 },
                });
            },
        );
    }
}

/// Left / Right chevron icon for Calendar month navigation.
pub fn draw_chevron_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, right: bool, color: ColorF) {
    let dir = if right { 1.0f32 } else { -1.0f32 };
    let sw = (s * 0.22).max(1.3);
    canvas.stroke_path(
        (cx - dir * s * 0.28, cy - s * 0.48),
        false,
        sw,
        color,
        |sink| unsafe {
            sink.AddLine(D2D_POINT_2F { x: cx + dir * s * 0.28, y: cy });
            sink.AddLine(D2D_POINT_2F { x: cx - dir * s * 0.28, y: cy + s * 0.48 });
        },
    );
}

/// Minimalist Show/Hide Password eye icon.
pub fn draw_eye_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, visible: bool, color: ColorF) {
    let sw = (s * 0.17).max(1.2);
    canvas.stroke_path((cx - s * 0.78, cy), false, sw, color, |sink| unsafe {
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: cx - s * 0.36, y: cy - s * 0.56 },
            point2: D2D_POINT_2F { x: cx + s * 0.36, y: cy - s * 0.56 },
            point3: D2D_POINT_2F { x: cx + s * 0.78, y: cy },
        });
    });
    canvas.stroke_path((cx - s * 0.78, cy), false, sw, color, |sink| unsafe {
        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
            point1: D2D_POINT_2F { x: cx - s * 0.36, y: cy + s * 0.56 },
            point2: D2D_POINT_2F { x: cx + s * 0.36, y: cy + s * 0.56 },
            point3: D2D_POINT_2F { x: cx + s * 0.78, y: cy },
        });
    });
    canvas.fill_circle(cx, cy, s * 0.24, color);
    if !visible {
        canvas.draw_line(cx - s * 0.62, cy + s * 0.54, cx + s * 0.62, cy - s * 0.54, sw, color);
    }
}

pub fn draw_pin_icon(canvas: &PaintCanvas, cx: f32, cy: f32, s: f32, pinned: bool, color: ColorF) {
    let sw = (s * 0.17).max(1.1);
    let build = |sink: &windows::Win32::Graphics::Direct2D::ID2D1GeometrySink| unsafe {
        sink.AddLine(D2D_POINT_2F { x: cx + s * 0.34, y: cy - s * 0.52 });
        sink.AddLine(D2D_POINT_2F { x: cx + s * 0.22, y: cy + s * 0.04 });
        sink.AddLine(D2D_POINT_2F { x: cx + s * 0.46, y: cy + s * 0.20 });
        sink.AddLine(D2D_POINT_2F { x: cx - s * 0.46, y: cy + s * 0.20 });
        sink.AddLine(D2D_POINT_2F { x: cx - s * 0.22, y: cy + s * 0.04 });
    };
    if pinned {
        canvas.fill_path((cx - s * 0.34, cy - s * 0.52), color, build);
    } else {
        canvas.stroke_path((cx - s * 0.34, cy - s * 0.52), true, sw, color, build);
    }
    canvas.draw_line(cx, cy + s * 0.20, cx, cy + s * 0.68, sw, color);
}

/// Subtle neutral-modern app monogram tint (flat material, never neon).
pub fn app_badge_color(key: &str) -> ColorF {
    match key {
        "spotify" => rgba(46, 160, 92, 255),
        "discord" => rgba(98, 114, 212, 255),
        "chrome" => rgba(212, 152, 54, 255),
        "msedge" | "msedgewebview2" => rgba(48, 146, 198, 255),
        "firefox" => rgba(216, 112, 54, 255),
        "code" => rgba(52, 128, 206, 255),
        "system" => rgba(88, 88, 94, 255),
        _ => rgba(72, 74, 82, 255),
    }
}
