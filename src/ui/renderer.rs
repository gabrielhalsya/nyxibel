use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::core::equalizer::{EQ_LABELS, EQ_PRESET_NAMES};
use crate::core::system::{
    days_in_month, first_weekday_sun0, month_name, prev_month, BatterySnapshot, HotspotSnapshot,
    LocalClock, PowerMode,
};
use crate::core::{BtConnectionState, DiscoveredBtDevice, SystemAudioSnapshot};

use super::d2d::{ColorF, D2dContext, PaintCanvas, PaintResources};
use super::icons::{
    app_badge_color, draw_battery_icon, draw_bluetooth_icon, draw_chevron_icon,
    draw_collapse_minus_icon, draw_device_kind_icon, draw_expand_icon, draw_eye_icon,
    draw_hotspot_icon, draw_mic_icon, draw_peripheral_icon, draw_pin_icon, draw_win11_switch,
};
use super::theme::{rgba, with_alpha, FluentTheme};
use super::{
    ActiveTab, FrameLayout, HitAction, HitZone, IslandStage, LogicalRect, TextFieldFocus,
    WheelTarget, WheelZone,
};

pub struct RenderState<'a> {
    pub stage: IslandStage,
    pub cur_w: f32,
    pub cur_h: f32,
    pub cur_r: f32,
    /// `0.42` translucent over fullscreen/maximized apps when idle -> `0.97` crisp on hover/open
    pub opacity: f32,
    pub compact_alpha: f32,
    pub hover_alpha: f32,
    pub long_alpha: f32,
    /// Gliding horizontal indicator (`0.0..=5.0`) across the 6 Long-Mode tabs
    pub tab_indicator_pos: f32,
    pub pinned: bool,
    pub active_tab: ActiveTab,
    pub scroll_offset: usize,
    pub mouse_logical: Option<(f32, f32)>,

    // Equalizer state
    pub eq_enabled: bool,
    pub eq_unsupported_os: bool,
    pub eq_active_streams: u32,
    pub eq_gains: [f32; 5],
    pub eq_preset: usize,

    // Bluetooth discovery state
    pub bt_scanning: bool,
    pub discovered_bt: &'a [DiscoveredBtDevice],

    // Calendar state
    pub clock: LocalClock,
    pub cal_view_year: i32,
    pub cal_view_month: u32,

    // Battery & Power Saver state
    pub battery: &'a BatterySnapshot,

    // Mobile Hotspot state & inline editable fields
    pub hotspot: &'a HotspotSnapshot,
    pub hotspot_ssid_input: &'a str,
    pub hotspot_pass_input: &'a str,
    pub hotspot_show_pass: bool,
    pub text_focus: TextFieldFocus,
    pub caret_visible: bool,

    pub switch_anims: &'a HashMap<String, f32>,
}

/// 100% GPU-accelerated Direct2D + DirectWrite Notch renderer.
pub struct IslandRenderer {
    pub theme: FluentTheme,
    pub ctx: D2dContext,
    pub scale: f32,
}

impl IslandRenderer {
    pub fn new(scale: f32) -> Result<Self, String> {
        let theme = FluentTheme::default();
        let ctx = D2dContext::new()?;
        Ok(Self { theme, ctx, scale })
    }

    pub fn physical_size(&self) -> (i32, i32) {
        let w = ((self.theme.canvas_w * self.scale).round() as i32).max(1);
        let h = ((self.theme.canvas_h * self.scale).round() as i32).max(1);
        (w, h)
    }

    pub fn hover_target_height(&self, app_count: usize) -> f32 {
        let visible_apps = app_count.min(3);
        if visible_apps == 0 {
            90.0
        } else {
            46.0 + (visible_apps as f32) * 38.0 + 30.0
        }
    }

    pub fn island_rect_for(&self, w: f32, h: f32) -> LogicalRect {
        let x = (self.theme.canvas_w - w) * 0.5;
        LogicalRect::new(x, self.theme.top_margin, w, h)
    }

    pub fn render(
        &mut self,
        rt: &ID2D1RenderTarget,
        res: &PaintResources,
        snap: &SystemAudioSnapshot,
        state: &RenderState,
    ) -> FrameLayout {
        render_scene(&self.theme, &mut self.ctx, rt, res, snap, state)
    }

    pub fn save_png(
        &mut self,
        snap: &SystemAudioSnapshot,
        state: &RenderState,
        out_path: &std::path::Path,
    ) -> Result<(), String> {
        let theme = &self.theme;
        let cw = theme.canvas_w;
        let ch = theme.canvas_h;
        let scale = self.scale;
        super::d2d::render_png_with_wic(&mut self.ctx, cw, ch, scale, out_path, |ctx, rt, res| {
            let _ = render_scene(theme, ctx, rt, res, snap, state);
        })
    }
}

fn render_scene(
    theme: &FluentTheme,
    ctx: &mut D2dContext,
    rt: &ID2D1RenderTarget,
    res: &PaintResources,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
) -> FrameLayout {
    let mut layout = FrameLayout::default();
    let mut canvas = PaintCanvas::new(ctx, rt, res);

    canvas.clear(ColorF::TRANSPARENT);

    let op = state.opacity.clamp(0.15, 1.0);
    let notch = LogicalRect::new(
        (theme.canvas_w - state.cur_w) * 0.5,
        theme.top_margin,
        state.cur_w,
        state.cur_h,
    );
    let radius = state.cur_r;

    // 1. Flush Top-Edge Hardware Notch Silhouette (y = 0 seamless bezel + concave top ears + rounded bottom)
    canvas.draw_notch_capsule(
        notch.x,
        notch.y,
        notch.w,
        notch.h,
        theme.notch_ear_r,
        radius,
        with_alpha(theme.surface_base, op),
        with_alpha(theme.border_outer, op),
        with_alpha(theme.border_inner, op),
    );

    // 2. Stage 0 — Compact Notch
    let c_alpha = (state.compact_alpha * op).clamp(0.0, 1.0);
    if c_alpha > 0.02 {
        render_compact_stage(theme, &mut canvas, snap, state, &notch, c_alpha, &mut layout);
    }

    // 3. Stage 1 — Hover Quick-Notch Preview
    let h_alpha = (state.hover_alpha * op).clamp(0.0, 1.0);
    if h_alpha > 0.02 {
        render_hover_mixer_stage(theme, &mut canvas, snap, state, &notch, h_alpha, &mut layout);
    }

    // 4. Stage 2 — Expanded Notch Long-Mode (6 Tabs)
    let l_alpha = (state.long_alpha * op).clamp(0.0, 1.0);
    if l_alpha > 0.02 {
        render_long_mode_stage(theme, &mut canvas, snap, state, &notch, l_alpha, &mut layout);
    }

    layout
}

fn switch_pos(state: &RenderState, key: &str, logical_on: bool) -> f32 {
    state
        .switch_anims
        .get(key)
        .copied()
        .unwrap_or(if logical_on { 1.0 } else { 0.0 })
}

/// Stage 0: Minimalist Flush Top-Edge Compact Notch (`268 × 30 DIP` at `y = 0`).
/// Shows Output/BT icon (click mute), inline WYSIWYG volume bar (scroll), %, live clock, and battery.
fn render_compact_stage(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    notch: &LogicalRect,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let cy = notch.y + notch.h * 0.5 - 0.5;
    let bt_connected = snap
        .bluetooth_devices
        .iter()
        .any(|b| b.state == BtConnectionState::Connected);

    let icon_btn = LogicalRect::new(notch.x + 6.0, notch.y + 2.0, 26.0, notch.h - 4.0);
    let right_section_w = if state.battery.has_battery { 98.0 } else { 54.0 };
    let vol_text_w = 34.0;
    let inline_bar = LogicalRect::new(
        notch.x + 34.0,
        notch.y + 5.0,
        (notch.w - 34.0 - vol_text_w - right_section_w - 14.0).max(34.0),
        notch.h - 10.0,
    );

    let icon_col = if snap.master_muted {
        with_alpha(theme.danger, alpha)
    } else if bt_connected {
        with_alpha(theme.accent, alpha)
    } else {
        rgba(235, 235, 235, (255.0 * alpha) as u8)
    };

    draw_device_kind_icon(
        canvas,
        snap.active_output_kind,
        notch.x + 19.0,
        cy,
        6.2,
        snap.master_volume,
        snap.master_muted,
        icon_col,
        with_alpha(theme.danger, alpha),
    );

    if bt_connected {
        canvas.fill_circle(notch.x + 27.5, cy - 5.0, 1.9, with_alpha(theme.accent, alpha));
    }

    // Inline WYSIWYG volume bar
    let track_h = 3.2;
    let ty = cy - track_h * 0.5;
    canvas.fill_rrect(
        inline_bar.x,
        ty,
        inline_bar.w,
        track_h,
        track_h * 0.5,
        with_alpha(theme.track_bg, alpha),
    );
    let vol = snap.master_volume.clamp(0.0, 1.0);
    if vol > 0.005 {
        let fw = (inline_bar.w * vol).max(track_h);
        let fill_col = if snap.master_muted {
            with_alpha(theme.danger, alpha * 0.65)
        } else {
            with_alpha(theme.accent, alpha)
        };
        canvas.fill_rrect(inline_bar.x, ty, fw, track_h, track_h * 0.5, fill_col);
    }

    let pct = if snap.master_muted {
        String::from("Mute")
    } else {
        format!("{}%", (snap.master_volume * 100.0).round() as i32)
    };
    let pw = canvas.measure_text(&pct, 10.8, false);
    let sep_x = notch.x + notch.w - right_section_w - 6.0;
    canvas.draw_text(
        &pct,
        sep_x - 8.0 - pw,
        cy - 7.3,
        10.8,
        false,
        if snap.master_muted {
            theme.danger_rgb
        } else {
            theme.text_primary
        },
        alpha,
    );

    // Subtle hairline separator between Audio & Clock/Battery
    canvas.fill_rrect(sep_x, cy - 5.5, 1.0, 11.0, 0.5, with_alpha(theme.divider, alpha * 1.6));

    // Compact live clock HH:MM
    let time_str = state.clock.hh_mm();
    canvas.draw_text(
        &time_str,
        sep_x + 8.0,
        cy - 7.3,
        10.8,
        true,
        theme.text_primary,
        alpha,
    );

    // Compact Battery icon + %
    if state.battery.has_battery {
        let bat_x = notch.x + notch.w - 46.0;
        draw_battery_icon(
            canvas,
            bat_x,
            cy,
            5.6,
            state.battery.percent,
            state.battery.charging,
            state.battery.saver_on,
            rgba(200, 200, 200, (235.0 * alpha) as u8),
            with_alpha(theme.accent, alpha),
        );
        let bpct = format!("{}%", state.battery.percent);
        let bpw = canvas.measure_text(&bpct, 10.2, false);
        canvas.draw_text(
            &bpct,
            notch.x + notch.w - 11.0 - bpw,
            cy - 6.9,
            10.2,
            false,
            if state.battery.saver_on {
                (116, 214, 140)
            } else {
                theme.text_secondary
            },
            alpha,
        );
    }

    if state.stage == IslandStage::Compact {
        layout.hits.push(HitZone {
            rect: notch.clone(),
            action: HitAction::CompactPillBody,
        });
        layout.hits.push(HitZone {
            rect: icon_btn,
            action: HitAction::MasterMuteToggle,
        });
        layout.wheels.push(WheelZone {
            rect: notch.clone(),
            target: WheelTarget::MasterOutput,
        });
    }
}

/// Stage 1: Hover Quick-Notch (`348 × auto DIP` dropping from `y = 0`).
fn render_hover_mixer_stage(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    notch: &LogicalRect,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let pad = 14.0;
    let inner_x = notch.x + pad;
    let inner_w = (notch.w - pad * 2.0).max(160.0);

    let top_y = notch.y + 8.0;
    let mute_btn = LogicalRect::new(inner_x, top_y + 2.0, 28.0, 28.0);
    let expand_btn = LogicalRect::new(inner_x + inner_w - 26.0, top_y + 3.0, 26.0, 26.0);
    let master_track = LogicalRect::new(
        inner_x + 34.0,
        top_y + 6.0,
        (inner_w - 102.0).max(60.0),
        20.0,
    );
    let exp_hov = is_hovered(&expand_btn, state.mouse_logical);

    if is_hovered(&mute_btn, state.mouse_logical) {
        canvas.fill_rrect(
            mute_btn.x,
            mute_btn.y,
            mute_btn.w,
            mute_btn.h,
            6.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    draw_device_kind_icon(
        canvas,
        snap.active_output_kind,
        mute_btn.x + 14.0,
        mute_btn.y + 14.0,
        7.2,
        snap.master_volume,
        snap.master_muted,
        with_alpha(theme.accent, alpha),
        with_alpha(theme.danger, alpha),
    );

    draw_win11_slider(
        canvas,
        &master_track,
        snap.master_volume,
        snap.master_muted,
        is_hovered(&master_track, state.mouse_logical),
        alpha,
        theme,
    );

    if exp_hov {
        canvas.fill_rrect(
            expand_btn.x,
            expand_btn.y,
            expand_btn.w,
            expand_btn.h,
            6.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    draw_expand_icon(
        canvas,
        expand_btn.x + 13.0,
        expand_btn.y + 13.0,
        6.2,
        rgba(215, 215, 215, (235.0 * alpha) as u8),
    );

    canvas.fill_rrect(
        inner_x,
        top_y + 36.0,
        inner_w,
        1.0,
        0.5,
        with_alpha(theme.divider, alpha),
    );

    let mpct = if snap.master_muted {
        String::from("Off")
    } else {
        format!("{}%", (snap.master_volume * 100.0).round() as i32)
    };
    let mpw = canvas.measure_text(&mpct, 11.4, false);
    canvas.draw_text(
        &mpct,
        expand_btn.x - 6.0 - mpw,
        top_y + 8.0,
        11.4,
        false,
        if snap.master_muted {
            theme.danger_rgb
        } else {
            theme.text_primary
        },
        alpha,
    );

    if state.stage == IslandStage::HoverMixer && alpha > 0.5 {
        layout.hits.push(HitZone {
            rect: mute_btn,
            action: HitAction::MasterMuteToggle,
        });
        layout.hits.push(HitZone {
            rect: master_track.clone(),
            action: HitAction::MasterSlider(master_track),
        });
        layout.hits.push(HitZone {
            rect: expand_btn,
            action: HitAction::ExpandToLongMode,
        });
        layout.wheels.push(WheelZone {
            rect: LogicalRect::new(inner_x, top_y, inner_w, 34.0),
            target: WheelTarget::MasterOutput,
        });
    }

    let mut y = top_y + 42.0;
    for app in snap.apps.iter().take(3) {
        let row_rect = LogicalRect::new(inner_x, y, inner_w, 34.0);
        let badge_btn = LogicalRect::new(inner_x + 2.0, y + 6.0, 22.0, 22.0);
        let app_track = LogicalRect::new(
            inner_x + 116.0,
            y + 7.0,
            (inner_w - 156.0).max(56.0),
            20.0,
        );

        canvas.fill_rrect(
            badge_btn.x,
            badge_btn.y,
            badge_btn.w,
            badge_btn.h,
            6.0,
            with_alpha(
                if app.muted {
                    theme.surface_subtle
                } else {
                    app_badge_color(&app.key)
                },
                alpha,
            ),
        );
        draw_win11_slider(
            canvas,
            &app_track,
            app.volume,
            app.muted,
            is_hovered(&app_track, state.mouse_logical),
            alpha,
            theme,
        );

        let init = app
            .display_name
            .chars()
            .next()
            .unwrap_or('A')
            .to_uppercase()
            .to_string();
        let iw = canvas.measure_text(&init, 10.5, true);
        canvas.draw_text(
            &init,
            badge_btn.x + (badge_btn.w - iw) * 0.5,
            badge_btn.y + 3.8,
            10.5,
            true,
            (245, 245, 245),
            alpha,
        );

        let short_name = truncate_text(&app.display_name, 13);
        canvas.draw_text(
            &short_name,
            inner_x + 30.0,
            y + 8.8,
            11.4,
            false,
            if app.muted {
                theme.text_muted
            } else {
                theme.text_primary
            },
            alpha,
        );

        let apct = if app.muted {
            String::from("Off")
        } else {
            format!("{}%", (app.volume * 100.0).round() as i32)
        };
        let apw = canvas.measure_text(&apct, 10.8, false);
        canvas.draw_text(
            &apct,
            inner_x + inner_w - 2.0 - apw,
            y + 9.2,
            10.8,
            false,
            if app.muted {
                theme.danger_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );

        if state.stage == IslandStage::HoverMixer && alpha > 0.5 {
            layout.hits.push(HitZone {
                rect: badge_btn,
                action: HitAction::AppMuteToggle(app.key.clone()),
            });
            layout.hits.push(HitZone {
                rect: app_track.clone(),
                action: HitAction::AppSlider {
                    key: app.key.clone(),
                    track: app_track,
                },
            });
            layout.wheels.push(WheelZone {
                rect: row_rect,
                target: WheelTarget::App(app.key.clone()),
            });
        }
        y += 38.0;
    }

    let footer = LogicalRect::new(inner_x, notch.y + notch.h - 26.0, inner_w, 22.0);
    let f_hov = is_hovered(&footer, state.mouse_logical);
    if f_hov {
        canvas.fill_rrect(
            footer.x,
            footer.y,
            footer.w,
            footer.h,
            6.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    let hint = format!(
        "{}  ·  Tap to expand (EQ · BT · Calendar · Hotspot)",
        state.clock.short_date()
    );
    let hw = canvas.measure_text(&hint, 10.3, false);
    canvas.draw_text(
        &hint,
        footer.x + (footer.w - hw) * 0.5,
        footer.y + 3.6,
        10.3,
        false,
        if f_hov {
            theme.text_primary
        } else {
            theme.text_muted
        },
        alpha,
    );

    if state.stage == IslandStage::HoverMixer && alpha > 0.5 {
        layout.hits.push(HitZone {
            rect: footer,
            action: HitAction::ExpandToLongMode,
        });
    }
}

/// Stage 2: Expanded Long-Mode Notch (`536 × 376 DIP` at `y = 0`) — 6 Minimalist Fluent Tabs.
fn render_long_mode_stage(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    notch: &LogicalRect,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let pad = 16.0;
    let inner_x = notch.x + pad;
    let inner_w = (notch.w - pad * 2.0).max(260.0);

    let nav_y = notch.y + 8.0;
    let nav_h = 30.0;
    let tab_labels = [
        (ActiveTab::Mixer, "Mixer"),
        (ActiveTab::Devices, "Devices"),
        (ActiveTab::Equalizer, "EQ"),
        (ActiveTab::Bluetooth, "Bluetooth"),
        (ActiveTab::Calendar, "Calendar"),
        (ActiveTab::System, "System"),
    ];
    let tab_w = 68.0;
    let collapse_btn = LogicalRect::new(inner_x + inner_w - 26.0, nav_y + 2.0, 26.0, 24.0);
    let pin_btn = LogicalRect::new(collapse_btn.x - 30.0, nav_y + 2.0, 26.0, 24.0);

    let drag_x = inner_x + tab_w * (tab_labels.len() as f32) + 4.0;
    let drag_w = (pin_btn.x - drag_x - 4.0).max(12.0);
    if state.stage == IslandStage::LongFull && alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: LogicalRect::new(drag_x, nav_y, drag_w, nav_h),
            action: HitAction::IslandDragHeader,
        });
    }

    // Gliding Windows 11 accent indicator bar under active tab
    let ind_w = 28.0;
    let ind_cx = inner_x + (state.tab_indicator_pos + 0.5) * tab_w;
    canvas.fill_rrect(
        ind_cx - ind_w * 0.5,
        nav_y + nav_h - 2.5,
        ind_w,
        2.5,
        1.25,
        with_alpha(theme.accent, alpha),
    );

    if state.pinned || is_hovered(&pin_btn, state.mouse_logical) {
        canvas.fill_rrect(
            pin_btn.x,
            pin_btn.y,
            pin_btn.w,
            pin_btn.h,
            6.0,
            with_alpha(
                if state.pinned {
                    theme.surface_selected
                } else {
                    theme.surface_hover
                },
                alpha,
            ),
        );
    }
    draw_pin_icon(
        canvas,
        pin_btn.x + 13.0,
        pin_btn.y + 12.0,
        5.4,
        state.pinned,
        if state.pinned {
            with_alpha(theme.accent, alpha)
        } else {
            rgba(176, 176, 176, (230.0 * alpha) as u8)
        },
    );

    if is_hovered(&collapse_btn, state.mouse_logical) {
        canvas.fill_rrect(
            collapse_btn.x,
            collapse_btn.y,
            collapse_btn.w,
            collapse_btn.h,
            6.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    draw_collapse_minus_icon(
        canvas,
        collapse_btn.x + 13.0,
        collapse_btn.y + 12.0,
        6.2,
        rgba(195, 195, 195, (235.0 * alpha) as u8),
    );

    canvas.fill_rrect(
        notch.x,
        nav_y + nav_h + 2.0,
        notch.w,
        1.0,
        0.0,
        with_alpha(theme.divider, alpha),
    );

    for (idx, (tab, label)) in tab_labels.iter().enumerate() {
        let trect = LogicalRect::new(inner_x + idx as f32 * tab_w, nav_y, tab_w, nav_h);
        let selected = state.active_tab == *tab;
        let hov = is_hovered(&trect, state.mouse_logical);
        let lw = canvas.measure_text(label, 11.8, selected);
        canvas.draw_text(
            label,
            trect.x + (trect.w - lw) * 0.5,
            trect.y + 6.0,
            11.8,
            selected,
            if selected || hov {
                theme.text_primary
            } else {
                theme.text_secondary
            },
            alpha,
        );
        if state.stage == IslandStage::LongFull && alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: trect,
                action: HitAction::SelectTab(*tab),
            });
        }
    }

    if state.stage == IslandStage::LongFull && alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: pin_btn,
            action: HitAction::TogglePin,
        });
        layout.hits.push(HitZone {
            rect: collapse_btn,
            action: HitAction::CollapseToCompact,
        });
    }

    let body_y = nav_y + nav_h + 12.0;
    let body_h = (notch.y + notch.h - body_y - 14.0).max(80.0);

    match state.active_tab {
        ActiveTab::Mixer => {
            render_long_mixer(theme, canvas, snap, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
        ActiveTab::Devices => {
            render_long_devices(theme, canvas, snap, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
        ActiveTab::Equalizer => {
            render_long_equalizer(theme, canvas, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
        ActiveTab::Bluetooth => {
            render_long_bluetooth(theme, canvas, snap, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
        ActiveTab::Calendar => {
            render_long_calendar(theme, canvas, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
        ActiveTab::System => {
            render_long_system(theme, canvas, state, inner_x, body_y, inner_w, body_h, alpha, layout)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_long_mixer(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let out_row = LogicalRect::new(x, y, w, 34.0);
    let out_sw = LogicalRect::new(x + w - 38.0, y + 8.0, 38.0, 18.0);
    let out_track = LogicalRect::new(x + 92.0, y + 7.0, w - 182.0, 20.0);
    let out_sw_pos = switch_pos(state, "master_out", !snap.master_muted);

    draw_device_kind_icon(
        canvas,
        snap.active_output_kind,
        x + 12.0,
        y + 17.0,
        7.2,
        snap.master_volume,
        snap.master_muted,
        with_alpha(theme.accent, alpha),
        with_alpha(theme.danger, alpha),
    );
    draw_win11_slider(
        canvas,
        &out_track,
        snap.master_volume,
        snap.master_muted,
        is_hovered(&out_track, state.mouse_logical),
        alpha,
        theme,
    );
    draw_win11_switch(
        canvas,
        &out_sw,
        out_sw_pos,
        false,
        theme.accent,
        is_hovered(&out_sw, state.mouse_logical),
        alpha,
    );

    canvas.draw_text("Output", x + 28.0, y + 8.5, 12.0, true, theme.text_primary, alpha);
    let opct = if snap.master_muted {
        String::from("Off")
    } else {
        format!("{}%", (snap.master_volume * 100.0).round() as i32)
    };
    let opw = canvas.measure_text(&opct, 11.4, false);
    canvas.draw_text(
        &opct,
        out_sw.x - 10.0 - opw,
        y + 9.0,
        11.4,
        false,
        if snap.master_muted {
            theme.danger_rgb
        } else {
            theme.text_secondary
        },
        alpha,
    );

    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: out_sw,
            action: HitAction::MasterMuteToggle,
        });
        layout.hits.push(HitZone {
            rect: LogicalRect::new(x, y, 26.0, 34.0),
            action: HitAction::MasterMuteToggle,
        });
        layout.hits.push(HitZone {
            rect: out_track.clone(),
            action: HitAction::MasterSlider(out_track),
        });
        layout.wheels.push(WheelZone {
            rect: out_row,
            target: WheelTarget::MasterOutput,
        });
    }

    let mut cursor_y = y + 38.0;
    if snap.mic_present {
        let mic_row = LogicalRect::new(x, cursor_y, w, 34.0);
        let mic_sw = LogicalRect::new(x + w - 38.0, cursor_y + 8.0, 38.0, 18.0);
        let mic_track = LogicalRect::new(x + 92.0, cursor_y + 7.0, w - 182.0, 20.0);
        let mic_sw_pos = switch_pos(state, "master_mic", !snap.mic_muted);

        draw_mic_icon(
            canvas,
            x + 12.0,
            cursor_y + 17.0,
            6.8,
            snap.mic_muted,
            rgba(220, 220, 220, (240.0 * alpha) as u8),
            with_alpha(theme.danger, alpha),
        );
        draw_win11_slider(
            canvas,
            &mic_track,
            snap.mic_volume,
            snap.mic_muted,
            is_hovered(&mic_track, state.mouse_logical),
            alpha,
            theme,
        );
        draw_win11_switch(
            canvas,
            &mic_sw,
            mic_sw_pos,
            false,
            theme.accent,
            is_hovered(&mic_sw, state.mouse_logical),
            alpha,
        );
        canvas.draw_text("Mic", x + 28.0, cursor_y + 8.5, 12.0, true, theme.text_primary, alpha);
        let mpct = if snap.mic_muted {
            String::from("Off")
        } else {
            format!("{}%", (snap.mic_volume * 100.0).round() as i32)
        };
        let mpw = canvas.measure_text(&mpct, 11.4, false);
        canvas.draw_text(
            &mpct,
            mic_sw.x - 10.0 - mpw,
            cursor_y + 9.0,
            11.4,
            false,
            if snap.mic_muted {
                theme.danger_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );

        if alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: mic_sw,
                action: HitAction::MicMuteToggle,
            });
            layout.hits.push(HitZone {
                rect: LogicalRect::new(x, cursor_y, 26.0, 34.0),
                action: HitAction::MicMuteToggle,
            });
            layout.hits.push(HitZone {
                rect: mic_track.clone(),
                action: HitAction::MicSlider(mic_track),
            });
            layout.wheels.push(WheelZone {
                rect: mic_row,
                target: WheelTarget::MasterMic,
            });
        }
        cursor_y += 40.0;
    }

    canvas.fill_rrect(x, cursor_y, w, 1.0, 0.0, with_alpha(theme.divider, alpha));
    cursor_y += 10.0;

    if snap.apps.is_empty() {
        canvas.draw_text(
            "No active app streams",
            x + 4.0,
            cursor_y + 18.0,
            11.8,
            false,
            theme.text_muted,
            alpha,
        );
        return;
    }

    let row_h = 40.0;
    let avail_h = (y + max_h - cursor_y).max(40.0);
    let max_rows = ((avail_h / row_h).floor() as usize).max(1);
    let start = state
        .scroll_offset
        .min(snap.apps.len().saturating_sub(max_rows));

    for (vis_idx, app) in snap.apps.iter().skip(start).take(max_rows).enumerate() {
        let ry = cursor_y + vis_idx as f32 * row_h;
        let row_rect = LogicalRect::new(x, ry, w, 36.0);
        let badge = LogicalRect::new(x + 2.0, ry + 7.0, 22.0, 22.0);
        let sw = LogicalRect::new(x + w - 38.0, ry + 9.0, 38.0, 18.0);
        let track = LogicalRect::new(x + 158.0, ry + 8.0, w - 248.0, 20.0);
        let sw_pos = switch_pos(state, &format!("app_{}", app.key), !app.muted);

        if is_hovered(&row_rect, state.mouse_logical) {
            canvas.fill_rrect(
                row_rect.x - 4.0,
                row_rect.y,
                row_rect.w + 8.0,
                row_rect.h,
                8.0,
                with_alpha(theme.surface_subtle, alpha * 0.55),
            );
        }
        canvas.fill_rrect(
            badge.x,
            badge.y,
            badge.w,
            badge.h,
            6.0,
            with_alpha(
                if app.muted {
                    theme.surface_subtle
                } else {
                    app_badge_color(&app.key)
                },
                alpha,
            ),
        );
        draw_win11_slider(
            canvas,
            &track,
            app.volume,
            app.muted,
            is_hovered(&track, state.mouse_logical),
            alpha,
            theme,
        );
        draw_win11_switch(
            canvas,
            &sw,
            sw_pos,
            false,
            theme.accent,
            is_hovered(&sw, state.mouse_logical),
            alpha,
        );

        let init = app
            .display_name
            .chars()
            .next()
            .unwrap_or('A')
            .to_uppercase()
            .to_string();
        let iw = canvas.measure_text(&init, 10.5, true);
        canvas.draw_text(
            &init,
            badge.x + (badge.w - iw) * 0.5,
            badge.y + 3.8,
            10.5,
            true,
            (245, 245, 245),
            alpha,
        );

        let label = truncate_text(&app.display_name, 17);
        canvas.draw_text(
            &label,
            x + 32.0,
            ry + 9.6,
            11.8,
            false,
            if app.muted {
                theme.text_muted
            } else {
                theme.text_primary
            },
            alpha,
        );

        let apct = if app.muted {
            String::from("Off")
        } else {
            format!("{}%", (app.volume * 100.0).round() as i32)
        };
        let apw = canvas.measure_text(&apct, 11.2, false);
        canvas.draw_text(
            &apct,
            sw.x - 10.0 - apw,
            ry + 10.2,
            11.2,
            false,
            if app.muted {
                theme.danger_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );

        if alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: sw,
                action: HitAction::AppMuteToggle(app.key.clone()),
            });
            layout.hits.push(HitZone {
                rect: track.clone(),
                action: HitAction::AppSlider {
                    key: app.key.clone(),
                    track,
                },
            });
            layout.wheels.push(WheelZone {
                rect: row_rect,
                target: WheelTarget::App(app.key.clone()),
            });
        }
    }
}

/// 2-Column Side-by-Side WYSIWYG Device Switcher (Playback Outputs | Microphones).
#[allow(clippy::too_many_arguments)]
fn render_long_devices(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let col_gap = 18.0;
    let col_w = (w - col_gap) * 0.5;
    let right_x = x + col_w + col_gap;

    canvas.draw_text("Outputs", x + 2.0, y, 11.4, true, theme.text_muted, alpha);
    canvas.draw_text("Microphones", right_x + 2.0, y, 11.4, true, theme.text_muted, alpha);

    canvas.fill_rrect(
        x + col_w + col_gap * 0.5,
        y,
        1.0,
        max_h,
        0.0,
        with_alpha(theme.divider, alpha),
    );

    let list_y = y + 22.0;
    let row_h = 44.0;
    let max_rows = (((max_h - 22.0) / row_h).floor() as usize).max(1);

    for (idx, out) in snap.outputs.iter().take(max_rows).enumerate() {
        let ry = list_y + idx as f32 * row_h;
        let row = LogicalRect::new(x, ry, col_w, 38.0);
        let hov = is_hovered(&row, state.mouse_logical);

        if out.is_default || hov {
            canvas.fill_rrect(
                row.x,
                row.y,
                row.w,
                row.h,
                7.0,
                with_alpha(
                    if out.is_default {
                        theme.surface_selected
                    } else {
                        theme.surface_hover
                    },
                    alpha,
                ),
            );
        }
        if out.is_default {
            canvas.fill_rrect(
                row.x + 2.0,
                row.y + 10.0,
                3.0,
                18.0,
                1.5,
                with_alpha(theme.accent, alpha),
            );
        }
        draw_device_kind_icon(
            canvas,
            out.kind,
            row.x + 18.0,
            row.y + 19.0,
            6.8,
            1.0,
            false,
            if out.is_default {
                with_alpha(theme.accent, alpha)
            } else {
                rgba(182, 182, 182, (235.0 * alpha) as u8)
            },
            theme.danger,
        );

        let title = truncate_text(&out.name, 23);
        canvas.draw_text(
            &title,
            row.x + 34.0,
            row.y + if out.adapter.is_empty() { 11.0 } else { 4.6 },
            11.6,
            out.is_default,
            theme.text_primary,
            alpha,
        );
        if !out.adapter.is_empty() {
            let sub = truncate_text(&out.adapter, 26);
            canvas.draw_text(
                &sub,
                row.x + 34.0,
                row.y + 20.0,
                10.2,
                false,
                theme.text_muted,
                alpha,
            );
        }

        if alpha > 0.6 && !out.is_default {
            layout.hits.push(HitZone {
                rect: row,
                action: HitAction::SelectOutput(out.id.clone()),
            });
        }
    }

    for (idx, inp) in snap.inputs.iter().take(max_rows).enumerate() {
        let ry = list_y + idx as f32 * row_h;
        let row = LogicalRect::new(right_x, ry, col_w, 38.0);
        let hov = is_hovered(&row, state.mouse_logical);

        if inp.is_default || hov {
            canvas.fill_rrect(
                row.x,
                row.y,
                row.w,
                row.h,
                7.0,
                with_alpha(
                    if inp.is_default {
                        theme.surface_selected
                    } else {
                        theme.surface_hover
                    },
                    alpha,
                ),
            );
        }
        if inp.is_default {
            canvas.fill_rrect(
                row.x + 2.0,
                row.y + 10.0,
                3.0,
                18.0,
                1.5,
                with_alpha(theme.accent, alpha),
            );
        }
        draw_mic_icon(
            canvas,
            row.x + 18.0,
            row.y + 19.0,
            6.6,
            false,
            if inp.is_default {
                with_alpha(theme.accent, alpha)
            } else {
                rgba(182, 182, 182, (235.0 * alpha) as u8)
            },
            theme.danger,
        );

        let title = truncate_text(&inp.name, 23);
        canvas.draw_text(
            &title,
            row.x + 34.0,
            row.y + if inp.adapter.is_empty() { 11.0 } else { 4.6 },
            11.6,
            inp.is_default,
            theme.text_primary,
            alpha,
        );
        if !inp.adapter.is_empty() {
            let sub = truncate_text(&inp.adapter, 26);
            canvas.draw_text(
                &sub,
                row.x + 34.0,
                row.y + 20.0,
                10.2,
                false,
                theme.text_muted,
                alpha,
            );
        }

        if alpha > 0.6 && !inp.is_default {
            layout.hits.push(HitZone {
                rect: row,
                action: HitAction::SelectInput(inp.id.clone()),
            });
        }
    }
}

/// 5-Band Studio Biquad Equalizer with Live GPU Cubic Frequency Curve + Presets.
#[allow(clippy::too_many_arguments)]
fn render_long_equalizer(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let eq_sw = LogicalRect::new(x, y + 3.0, 38.0, 18.0);
    let eq_sw_pos = switch_pos(state, "eq_enabled", state.eq_enabled);
    draw_win11_switch(
        canvas,
        &eq_sw,
        eq_sw_pos,
        false,
        theme.accent,
        is_hovered(&eq_sw, state.mouse_logical),
        alpha,
    );

    let eq_label = if state.eq_unsupported_os && state.eq_enabled {
        String::from("Win10 21H2+")
    } else if state.eq_enabled && state.eq_active_streams > 0 {
        format!("On · {}", state.eq_active_streams)
    } else if state.eq_enabled {
        String::from("On")
    } else {
        String::from("Off")
    };
    canvas.draw_text(
        &eq_label,
        x + 46.0,
        y + 4.0,
        if state.eq_unsupported_os { 10.4 } else { 11.4 },
        true,
        if state.eq_unsupported_os {
            theme.danger_rgb
        } else if state.eq_enabled {
            theme.text_primary
        } else {
            theme.text_muted
        },
        alpha,
    );

    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: eq_sw,
            action: HitAction::EqToggle,
        });
    }

    let preset_w = 60.0;
    let preset_gap = 6.0;
    let presets_total = preset_w * 5.0 + preset_gap * 4.0;
    let p_start_x = x + w - presets_total;

    for (idx, name) in EQ_PRESET_NAMES.iter().enumerate() {
        let pr = LogicalRect::new(
            p_start_x + idx as f32 * (preset_w + preset_gap),
            y,
            preset_w,
            24.0,
        );
        let active = state.eq_preset == idx;
        let hov = is_hovered(&pr, state.mouse_logical);
        canvas.fill_rrect(
            pr.x,
            pr.y,
            pr.w,
            pr.h,
            6.0,
            with_alpha(
                if active {
                    theme.surface_selected
                } else if hov {
                    theme.surface_hover
                } else {
                    theme.surface_subtle
                },
                alpha,
            ),
        );
        if active {
            canvas.stroke_rrect(
                pr.x + 0.5,
                pr.y + 0.5,
                pr.w - 1.0,
                pr.h - 1.0,
                6.0,
                1.0,
                with_alpha(theme.accent, alpha * 0.85),
            );
        }
        let nw = canvas.measure_text(name, 10.8, active);
        canvas.draw_text(
            name,
            pr.x + (pr.w - nw) * 0.5,
            pr.y + 4.4,
            10.8,
            active,
            if active {
                theme.accent_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );
        if alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: pr,
                action: HitAction::EqSelectPreset(idx),
            });
        }
    }

    let graph_y = y + 36.0;
    let graph_h = (max_h - 42.0).clamp(150.0, 248.0);
    let track_top = graph_y + 24.0;
    let track_h = graph_h - 52.0;
    let mid_y = track_top + track_h * 0.5;
    let band_span = w / 5.0;

    let mut pts = [(0.0f32, 0.0f32); 5];
    for i in 0..5 {
        let cx = x + band_span * (i as f32 + 0.5);
        let norm = (state.eq_gains[i].clamp(-12.0, 12.0) + 12.0) / 24.0;
        let cy = track_top + (1.0 - norm) * track_h;
        pts[i] = (cx, cy);
    }

    canvas.fill_rrect(
        x,
        graph_y,
        w,
        graph_h,
        10.0,
        with_alpha(theme.surface_subtle, alpha * 0.55),
    );
    canvas.fill_rrect(
        x + 14.0,
        mid_y,
        w - 28.0,
        1.0,
        0.0,
        with_alpha(theme.divider, alpha * 1.4),
    );

    canvas.stroke_smooth_curve(
        &pts,
        2.0,
        with_alpha(
            if state.eq_enabled {
                theme.accent
            } else {
                rgba(140, 140, 140, 255)
            },
            alpha * 0.45,
        ),
    );

    for i in 0..5 {
        let (cx, cy) = pts[i];
        let hit = LogicalRect::new(cx - 22.0, track_top - 6.0, 44.0, track_h + 12.0);
        let hov = is_hovered(&hit, state.mouse_logical);

        canvas.fill_rrect(
            cx - 1.8,
            track_top,
            3.6,
            track_h,
            1.8,
            with_alpha(theme.track_bg, alpha),
        );

        let bar_y = cy.min(mid_y);
        let bar_h = (cy - mid_y).abs();
        if bar_h > 1.0 {
            canvas.fill_rrect(
                cx - 1.8,
                bar_y,
                3.6,
                bar_h,
                1.8,
                with_alpha(
                    if state.eq_enabled {
                        theme.accent
                    } else {
                        rgba(130, 130, 130, 255)
                    },
                    alpha,
                ),
            );
        }

        let tr = if hov { 7.4 } else { 6.2 };
        canvas.fill_circle(cx, cy, tr, rgba(244, 244, 244, (250.0 * alpha) as u8));
        let ir = if hov { 3.8 } else { 3.0 };
        canvas.fill_circle(
            cx,
            cy,
            ir,
            with_alpha(
                if state.eq_enabled {
                    theme.accent
                } else {
                    rgba(120, 120, 120, 255)
                },
                alpha,
            ),
        );

        let db = state.eq_gains[i];
        let db_str = if db.abs() < 0.1 {
            String::from("0")
        } else if ((db * 2.0).round() as i32) % 2 != 0 {
            format!("{:+.1}", db)
        } else {
            format!("{:+.0}", db)
        };
        let dw = canvas.measure_text(&db_str, 10.2, false);
        canvas.draw_text(
            &db_str,
            cx - dw * 0.5,
            graph_y + 5.0,
            10.2,
            false,
            if db.abs() > 0.1 && state.eq_enabled {
                theme.accent_rgb
            } else {
                theme.text_muted
            },
            alpha,
        );

        let flbl = EQ_LABELS[i];
        let fw = canvas.measure_text(flbl, 10.6, false);
        canvas.draw_text(
            flbl,
            cx - fw * 0.5,
            track_top + track_h + 9.0,
            10.6,
            false,
            theme.text_secondary,
            alpha,
        );

        if alpha > 0.6 {
            let track = LogicalRect::new(cx - 24.0, track_top, 48.0, track_h);
            layout.hits.push(HitZone {
                rect: LogicalRect::new(cx - 24.0, track_top - 8.0, 48.0, track_h + 16.0),
                action: HitAction::EqBandSlider { band: i, track },
            });
            layout.wheels.push(WheelZone {
                rect: LogicalRect::new(cx - band_span * 0.5, graph_y, band_span, graph_h),
                target: WheelTarget::EqBand(i),
            });
        }
    }
}

/// Bluetooth Tab: Master Radio Switch + Native Scan & Pair New Device + Paired Audio & Peripherals.
#[allow(clippy::too_many_arguments)]
fn render_long_bluetooth(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let radio_sw = LogicalRect::new(x, y + 4.0, 38.0, 18.0);
    let radio_pos = switch_pos(state, "bt_radio", snap.bt_radio_on);
    let flyout_btn = LogicalRect::new(x + w - 92.0, y, 92.0, 26.0);
    let scan_btn = LogicalRect::new(flyout_btn.x - 98.0, y, 90.0, 26.0);

    if snap.bt_radio_present {
        draw_win11_switch(
            canvas,
            &radio_sw,
            radio_pos,
            snap.bt_radio_busy,
            theme.accent,
            is_hovered(&radio_sw, state.mouse_logical),
            alpha,
        );
    }

    let scan_hov = is_hovered(&scan_btn, state.mouse_logical);
    canvas.fill_rrect(
        scan_btn.x,
        scan_btn.y,
        scan_btn.w,
        scan_btn.h,
        6.0,
        with_alpha(
            if state.bt_scanning {
                theme.surface_selected
            } else if scan_hov {
                theme.surface_hover
            } else {
                theme.surface_subtle
            },
            alpha,
        ),
    );
    if state.bt_scanning {
        canvas.stroke_rrect(
            scan_btn.x + 0.5,
            scan_btn.y + 0.5,
            scan_btn.w - 1.0,
            scan_btn.h - 1.0,
            6.0,
            1.0,
            with_alpha(theme.accent, alpha * 0.85),
        );
    }

    canvas.fill_rrect(
        flyout_btn.x,
        flyout_btn.y,
        flyout_btn.w,
        flyout_btn.h,
        6.0,
        with_alpha(
            if is_hovered(&flyout_btn, state.mouse_logical) {
                theme.surface_hover
            } else {
                theme.surface_subtle
            },
            alpha,
        ),
    );

    canvas.fill_rrect(x, y + 34.0, w, 1.0, 0.0, with_alpha(theme.divider, alpha));

    let radio_lbl = if !snap.bt_radio_present {
        "No Bluetooth"
    } else if snap.bt_radio_busy {
        "Switching..."
    } else if snap.bt_radio_on {
        "Bluetooth On"
    } else {
        "Bluetooth Off"
    };
    canvas.draw_text(
        radio_lbl,
        x + 46.0,
        y + 5.0,
        11.8,
        true,
        if snap.bt_radio_on {
            theme.text_primary
        } else {
            theme.text_muted
        },
        alpha,
    );

    let scan_lbl = if state.bt_scanning {
        "Scanning..."
    } else {
        "Scan New"
    };
    let slw = canvas.measure_text(scan_lbl, 11.0, state.bt_scanning);
    canvas.draw_text(
        scan_lbl,
        scan_btn.x + (scan_btn.w - slw) * 0.5,
        scan_btn.y + 5.2,
        11.0,
        state.bt_scanning,
        if state.bt_scanning {
            theme.accent_rgb
        } else {
            theme.text_primary
        },
        alpha,
    );

    let flw = canvas.measure_text("Win Connect", 10.8, false);
    canvas.draw_text(
        "Win Connect",
        flyout_btn.x + (flyout_btn.w - flw) * 0.5,
        flyout_btn.y + 5.4,
        10.8,
        false,
        theme.text_secondary,
        alpha,
    );

    if alpha > 0.6 {
        if snap.bt_radio_present && !snap.bt_radio_busy {
            layout.hits.push(HitZone {
                rect: radio_sw,
                action: HitAction::ToggleBtRadio,
            });
        }
        layout.hits.push(HitZone {
            rect: scan_btn,
            action: HitAction::StartOrStopBtScan,
        });
        layout.hits.push(HitZone {
            rect: flyout_btn,
            action: HitAction::OpenWinQuickConnect,
        });
    }

    let list_y = y + 44.0;
    let row_h = 44.0;
    let avail_h = (max_h - 44.0).max(44.0);
    let max_rows = ((avail_h / row_h).floor() as usize).max(1);

    let disc_len = state.discovered_bt.len();
    let audio_len = snap.bluetooth_devices.len();
    let periph_len = snap.bluetooth_peripherals.len();
    let total = disc_len + audio_len + periph_len;

    if total == 0 {
        let msg = if state.bt_scanning {
            "Scanning nearby Bluetooth devices..."
        } else {
            "No paired devices  ·  Click 'Scan New' to pair a Bluetooth device"
        };
        canvas.draw_text(msg, x + 2.0, list_y + 20.0, 11.4, false, theme.text_muted, alpha);
        return;
    }

    let start = state.scroll_offset.min(total.saturating_sub(max_rows));
    for vis_idx in 0..max_rows {
        let idx = start + vis_idx;
        if idx >= total {
            break;
        }
        let ry = list_y + vis_idx as f32 * row_h;
        let row = LogicalRect::new(x, ry, w, 38.0);

        if idx < disc_len {
            let dev = &state.discovered_bt[idx];
            let pair_btn = LogicalRect::new(x + w - 70.0, ry + 7.0, 68.0, 24.0);
            let p_hov = is_hovered(&pair_btn, state.mouse_logical);

            canvas.fill_rrect(
                row.x,
                row.y,
                row.w,
                row.h,
                7.0,
                with_alpha(theme.surface_subtle, alpha * 0.65),
            );
            draw_bluetooth_icon(canvas, x + 16.0, ry + 19.0, 6.8, with_alpha(theme.accent, alpha));
            canvas.fill_rrect(
                pair_btn.x,
                pair_btn.y,
                pair_btn.w,
                pair_btn.h,
                6.0,
                with_alpha(
                    if dev.pairing {
                        theme.surface_hover
                    } else if p_hov {
                        with_alpha(theme.accent, 0.90)
                    } else {
                        theme.accent
                    },
                    alpha,
                ),
            );

            canvas.draw_text(
                &truncate_text(&dev.name, 36),
                x + 32.0,
                ry + 4.4,
                11.8,
                true,
                theme.text_primary,
                alpha,
            );
            canvas.draw_text(
                if dev.pairing {
                    "Pairing via Windows..."
                } else {
                    "Nearby · Ready to pair"
                },
                x + 32.0,
                ry + 20.0,
                10.2,
                false,
                theme.accent_rgb,
                alpha,
            );
            let plbl = if dev.pairing { "..." } else { "Pair" };
            let pw = canvas.measure_text(plbl, 11.0, true);
            canvas.draw_text(
                plbl,
                pair_btn.x + (pair_btn.w - pw) * 0.5,
                pair_btn.y + 4.4,
                11.0,
                true,
                if dev.pairing {
                    theme.text_secondary
                } else {
                    (18, 18, 18)
                },
                alpha,
            );
            if alpha > 0.6 && !dev.pairing {
                layout.hits.push(HitZone {
                    rect: pair_btn,
                    action: HitAction::PairNewBtDevice(dev.id.clone()),
                });
            }
        } else if idx < disc_len + audio_len {
            let bt = &snap.bluetooth_devices[idx - disc_len];
            let sw = LogicalRect::new(x + w - 40.0, ry + 10.0, 38.0, 18.0);
            let is_conn = bt.state == BtConnectionState::Connected;
            let is_busy = matches!(
                bt.state,
                BtConnectionState::Connecting | BtConnectionState::Disconnecting
            );
            let sw_pos = switch_pos(state, &format!("bt_{}", bt.container_id), is_conn);

            if is_conn || is_hovered(&row, state.mouse_logical) {
                canvas.fill_rrect(
                    row.x,
                    row.y,
                    row.w,
                    row.h,
                    7.0,
                    with_alpha(
                        if is_conn {
                            theme.surface_selected
                        } else {
                            theme.surface_hover
                        },
                        alpha,
                    ),
                );
            }
            draw_bluetooth_icon(
                canvas,
                x + 16.0,
                ry + 19.0,
                6.8,
                if is_conn {
                    with_alpha(theme.accent, alpha)
                } else {
                    rgba(165, 165, 165, (230.0 * alpha) as u8)
                },
            );
            draw_win11_switch(
                canvas,
                &sw,
                sw_pos,
                is_busy,
                theme.accent,
                is_hovered(&sw, state.mouse_logical),
                alpha,
            );

            canvas.draw_text(
                &truncate_text(&bt.name, 36),
                x + 32.0,
                ry + 4.4,
                11.8,
                is_conn,
                theme.text_primary,
                alpha,
            );
            let status = match bt.state {
                BtConnectionState::Connected => match bt.battery {
                    Some(b) => format!("Connected  ·  {}%", b),
                    None => String::from("Connected"),
                },
                BtConnectionState::Connecting => String::from("Connecting..."),
                BtConnectionState::Disconnecting => String::from("Disconnecting..."),
                BtConnectionState::Disconnected => match bt.battery {
                    Some(b) => format!("Paired  ·  {}%", b),
                    None => String::from("Paired"),
                },
            };
            canvas.draw_text(
                &status,
                x + 32.0,
                ry + 20.0,
                10.2,
                false,
                if is_conn {
                    theme.accent_rgb
                } else {
                    theme.text_muted
                },
                alpha,
            );

            if alpha > 0.6 && !is_busy {
                layout.hits.push(HitZone {
                    rect: row,
                    action: HitAction::ToggleBluetooth(bt.container_id.clone()),
                });
            }
        } else {
            let p = &snap.bluetooth_peripherals[idx - disc_len - audio_len];
            draw_peripheral_icon(
                canvas,
                p.kind,
                x + 16.0,
                ry + 19.0,
                6.8,
                if p.connected {
                    with_alpha(theme.accent, alpha)
                } else {
                    rgba(155, 155, 155, (220.0 * alpha) as u8)
                },
            );
            canvas.draw_text(
                &truncate_text(&p.name, 34),
                x + 32.0,
                ry + 4.4,
                11.8,
                false,
                theme.text_primary,
                alpha,
            );
            let sub = match p.battery {
                Some(b) => format!("{:?}  ·  {}%", p.kind, b),
                None => format!("{:?}", p.kind),
            };
            canvas.draw_text(&sub, x + 32.0, ry + 20.0, 10.2, false, theme.text_muted, alpha);
            let st = if p.connected { "Connected" } else { "Standby" };
            let stw = canvas.measure_text(st, 10.6, false);
            canvas.draw_text(
                st,
                x + w - 4.0 - stw,
                ry + 11.4,
                10.6,
                false,
                if p.connected {
                    theme.accent_rgb
                } else {
                    theme.text_muted
                },
                alpha,
            );
        }
    }
}

/// Calendar Tab: Live Digital Clock + Today Card on left, Interactive Monthly Calendar Grid on right.
#[allow(clippy::too_many_arguments)]
fn render_long_calendar(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let left_w = 176.0;
    let gap = 16.0;
    let right_x = x + left_w + gap;
    let right_w = (w - left_w - gap).max(240.0);

    // Left panel: Live clock & Today info
    canvas.fill_rrect(
        x,
        y,
        left_w,
        max_h - 4.0,
        10.0,
        with_alpha(theme.surface_subtle, alpha * 0.55),
    );
    let clock_str = state.clock.hh_mm_ss();
    canvas.draw_text(&clock_str, x + 16.0, y + 20.0, 26.0, true, theme.text_primary, alpha);
    canvas.draw_text(
        state.clock.weekday_name(),
        x + 16.0,
        y + 62.0,
        14.0,
        true,
        theme.accent_rgb,
        alpha,
    );
    canvas.draw_text(
        &state.clock.full_date(),
        x + 16.0,
        y + 84.0,
        11.8,
        false,
        theme.text_secondary,
        alpha,
    );

    canvas.fill_rrect(
        x + 16.0,
        y + 116.0,
        left_w - 32.0,
        1.0,
        0.0,
        with_alpha(theme.divider, alpha),
    );

    // Quick battery summary inside Calendar left card
    let bat_y = y + 132.0;
    draw_battery_icon(
        canvas,
        x + 26.0,
        bat_y + 7.0,
        6.2,
        state.battery.percent,
        state.battery.charging,
        state.battery.saver_on,
        rgba(205, 205, 205, (235.0 * alpha) as u8),
        with_alpha(theme.accent, alpha),
    );
    let bat_lbl = if state.battery.has_battery {
        format!("Battery  {}%", state.battery.percent)
    } else {
        String::from("AC Power")
    };
    canvas.draw_text(&bat_lbl, x + 44.0, bat_y, 11.4, false, theme.text_primary, alpha);

    // Jump to Today button
    let is_cur_month =
        state.cal_view_year == state.clock.year && state.cal_view_month == state.clock.month;
    let today_btn = LogicalRect::new(x + 16.0, y + max_h - 42.0, left_w - 32.0, 26.0);
    let t_hov = is_hovered(&today_btn, state.mouse_logical);
    canvas.fill_rrect(
        today_btn.x,
        today_btn.y,
        today_btn.w,
        today_btn.h,
        6.0,
        with_alpha(
            if t_hov {
                theme.surface_hover
            } else {
                theme.surface_selected
            },
            alpha,
        ),
    );
    let t_lbl = if is_cur_month { "Today" } else { "Jump to Today" };
    let tw = canvas.measure_text(t_lbl, 11.0, true);
    canvas.draw_text(
        t_lbl,
        today_btn.x + (today_btn.w - tw) * 0.5,
        today_btn.y + 5.2,
        11.0,
        true,
        if is_cur_month {
            theme.text_secondary
        } else {
            theme.accent_rgb
        },
        alpha,
    );
    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: today_btn,
            action: HitAction::CalendarJumpToday,
        });
    }

    // Right panel: Interactive Monthly Calendar Grid
    let header_y = y + 2.0;
    let month_title = format!("{} {}", month_name(state.cal_view_month), state.cal_view_year);
    canvas.draw_text(&month_title, right_x + 6.0, header_y + 3.0, 13.6, true, theme.text_primary, alpha);

    let next_btn = LogicalRect::new(right_x + right_w - 28.0, header_y, 26.0, 26.0);
    let prev_btn = LogicalRect::new(next_btn.x - 30.0, header_y, 26.0, 26.0);

    for (btn, right, action) in [
        (&prev_btn, false, HitAction::CalendarPrevMonth),
        (&next_btn, true, HitAction::CalendarNextMonth),
    ] {
        if is_hovered(btn, state.mouse_logical) {
            canvas.fill_rrect(
                btn.x,
                btn.y,
                btn.w,
                btn.h,
                6.0,
                with_alpha(theme.surface_hover, alpha),
            );
        }
        draw_chevron_icon(
            canvas,
            btn.x + 13.0,
            btn.y + 13.0,
            6.0,
            right,
            rgba(215, 215, 215, (235.0 * alpha) as u8),
        );
        if alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: btn.clone(),
                action,
            });
        }
    }

    let col_w = right_w / 7.0;
    let dow_y = y + 38.0;
    let days_hdr = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    for (i, d) in days_hdr.iter().enumerate() {
        let dw = canvas.measure_text(d, 10.6, true);
        canvas.draw_text(
            d,
            right_x + i as f32 * col_w + (col_w - dw) * 0.5,
            dow_y,
            10.6,
            true,
            theme.text_muted,
            alpha,
        );
    }

    let first_dow = first_weekday_sun0(state.cal_view_year, state.cal_view_month);
    let cur_days = days_in_month(state.cal_view_year, state.cal_view_month);
    let (py, pm) = prev_month(state.cal_view_year, state.cal_view_month);
    let prev_days = days_in_month(py, pm);

    let grid_y = dow_y + 24.0;
    let cell_h = ((max_h - 68.0) / 6.0).clamp(30.0, 38.0);

    for cell in 0..42usize {
        let row = cell / 7;
        let col = cell % 7;
        let cx = right_x + col as f32 * col_w + col_w * 0.5;
        let cy = grid_y + row as f32 * cell_h + cell_h * 0.5;

        let (day_num, in_month) = if cell < first_dow {
            (prev_days - (first_dow - cell) as u32 + 1, false)
        } else if cell < first_dow + cur_days as usize {
            ((cell - first_dow + 1) as u32, true)
        } else {
            ((cell - first_dow - cur_days as usize + 1) as u32, false)
        };

        let is_today = in_month
            && state.cal_view_year == state.clock.year
            && state.cal_view_month == state.clock.month
            && day_num == state.clock.day;

        let cell_rect = LogicalRect::new(
            right_x + col as f32 * col_w + 2.0,
            grid_y + row as f32 * cell_h + 1.0,
            col_w - 4.0,
            cell_h - 2.0,
        );
        let hov = is_hovered(&cell_rect, state.mouse_logical);

        if is_today {
            canvas.fill_circle(cx, cy, 13.5, with_alpha(theme.accent, alpha));
        } else if hov {
            canvas.fill_circle(cx, cy, 13.5, with_alpha(theme.surface_hover, alpha));
        }

        let lbl = day_num.to_string();
        let lw = canvas.measure_text(&lbl, 11.2, is_today);
        let txt_col = if is_today {
            (18, 18, 18)
        } else if in_month {
            theme.text_primary
        } else {
            theme.text_muted
        };
        canvas.draw_text(
            &lbl,
            cx - lw * 0.5,
            cy - 7.4,
            11.2,
            is_today,
            txt_col,
            if in_month || is_today { alpha } else { alpha * 0.55 },
        );
    }
}

/// System Tab: Top Card = Battery & Power Saver toggle + Power Mode; Bottom Card = Mobile Hotspot Name/Password setup.
#[allow(clippy::too_many_arguments)]
fn render_long_system(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    _max_h: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    // --- CARD 1: BATTERY & POWER SAVER ---
    let bat_h = 104.0;
    canvas.fill_rrect(
        x,
        y,
        w,
        bat_h,
        10.0,
        with_alpha(theme.surface_subtle, alpha * 0.55),
    );

    draw_battery_icon(
        canvas,
        x + 24.0,
        y + 26.0,
        8.2,
        state.battery.percent,
        state.battery.charging,
        state.battery.saver_on,
        rgba(220, 220, 220, (240.0 * alpha) as u8),
        with_alpha(theme.accent, alpha),
    );

    let bat_title = if state.battery.has_battery {
        format!("Battery  {}%", state.battery.percent)
    } else {
        String::from("Power & Energy Saver")
    };
    canvas.draw_text(&bat_title, x + 46.0, y + 11.0, 12.6, true, theme.text_primary, alpha);
    canvas.draw_text(
        &state.battery.status_line(),
        x + 46.0,
        y + 29.0,
        10.6,
        false,
        if state.battery.saver_on {
            (116, 214, 140)
        } else {
            theme.text_secondary
        },
        alpha,
    );

    // Battery Saver switch on right of top row
    let saver_sw = LogicalRect::new(x + w - 52.0, y + 17.0, 38.0, 18.0);
    let saver_pos = switch_pos(state, "battery_saver", state.battery.saver_on);
    let slbl = "Saver";
    let slw = canvas.measure_text(slbl, 11.0, false);
    canvas.draw_text(
        slbl,
        saver_sw.x - 8.0 - slw,
        y + 18.5,
        11.0,
        false,
        theme.text_secondary,
        alpha,
    );
    draw_win11_switch(
        canvas,
        &saver_sw,
        saver_pos,
        false,
        theme.accent,
        is_hovered(&saver_sw, state.mouse_logical),
        alpha,
    );
    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: saver_sw,
            action: HitAction::ToggleBatterySaver,
        });
    }

    // 3-Segment Power Mode Selector (Efficiency | Balanced | Performance)
    let seg_y = y + 58.0;
    let seg_pad = 14.0;
    let seg_gap = 8.0;
    let seg_w = (w - seg_pad * 2.0 - seg_gap * 2.0) / 3.0;
    let modes = [
        (PowerMode::Efficiency, "Efficiency"),
        (PowerMode::Balanced, "Balanced"),
        (PowerMode::Performance, "Performance"),
    ];
    for (idx, (mode, label)) in modes.iter().enumerate() {
        let sr = LogicalRect::new(
            x + seg_pad + idx as f32 * (seg_w + seg_gap),
            seg_y,
            seg_w,
            30.0,
        );
        let active = state.battery.power_mode == *mode;
        let hov = is_hovered(&sr, state.mouse_logical);
        canvas.fill_rrect(
            sr.x,
            sr.y,
            sr.w,
            sr.h,
            6.0,
            with_alpha(
                if active {
                    theme.surface_selected
                } else if hov {
                    theme.surface_hover
                } else {
                    rgba(32, 32, 32, 220)
                },
                alpha,
            ),
        );
        if active {
            canvas.stroke_rrect(
                sr.x + 0.5,
                sr.y + 0.5,
                sr.w - 1.0,
                sr.h - 1.0,
                6.0,
                1.0,
                with_alpha(theme.accent, alpha * 0.85),
            );
        }
        let lw = canvas.measure_text(label, 11.0, active);
        canvas.draw_text(
            label,
            sr.x + (sr.w - lw) * 0.5,
            sr.y + 7.2,
            11.0,
            active,
            if active {
                theme.accent_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );
        if alpha > 0.6 {
            layout.hits.push(HitZone {
                rect: sr,
                action: HitAction::SelectPowerMode(*mode),
            });
        }
    }

    // --- CARD 2: MOBILE HOTSPOT (ON/OFF + NAME & PASSWORD SETUP) ---
    let hs_y = y + bat_h + 12.0;
    let hs_h = 186.0;
    canvas.fill_rrect(
        x,
        hs_y,
        w,
        hs_h,
        10.0,
        with_alpha(theme.surface_subtle, alpha * 0.55),
    );

    draw_hotspot_icon(
        canvas,
        x + 24.0,
        hs_y + 26.0,
        7.8,
        if state.hotspot.is_on {
            with_alpha(theme.accent, alpha)
        } else {
            rgba(175, 175, 175, (230.0 * alpha) as u8)
        },
    );
    canvas.draw_text(
        "Mobile Hotspot",
        x + 46.0,
        hs_y + 11.0,
        12.6,
        true,
        theme.text_primary,
        alpha,
    );
    let hs_sub = if !state.hotspot.available {
        state
            .hotspot
            .status_note
            .clone()
            .unwrap_or_else(|| String::from("Unavailable"))
    } else if state.hotspot.busy {
        String::from("Applying...")
    } else if state.hotspot.is_on {
        format!(
            "Active  ·  {}/{} devices connected",
            state.hotspot.client_count, state.hotspot.max_clients
        )
    } else {
        String::from("Off  ·  Ready to share connection")
    };
    canvas.draw_text(
        &truncate_text(&hs_sub, 44),
        x + 46.0,
        hs_y + 29.0,
        10.5,
        false,
        if state.hotspot.is_on {
            theme.accent_rgb
        } else {
            theme.text_secondary
        },
        alpha,
    );

    let hs_sw = LogicalRect::new(x + w - 52.0, hs_y + 17.0, 38.0, 18.0);
    let hs_pos = switch_pos(state, "hotspot_on", state.hotspot.is_on);
    draw_win11_switch(
        canvas,
        &hs_sw,
        hs_pos,
        state.hotspot.busy,
        theme.accent,
        is_hovered(&hs_sw, state.mouse_logical),
        alpha,
    );
    if alpha > 0.6 && state.hotspot.available && !state.hotspot.busy {
        layout.hits.push(HitZone {
            rect: hs_sw,
            action: HitAction::ToggleHotspot,
        });
    }

    // Inline Network Name (SSID) & Password Inputs
    let field_pad = 14.0;
    let field_gap = 12.0;
    let field_w = (w - field_pad * 2.0 - field_gap) * 0.5;
    let field_y = hs_y + 68.0;
    let field_h = 32.0;

    let ssid_rect = LogicalRect::new(x + field_pad, field_y, field_w, field_h);
    let pass_rect = LogicalRect::new(x + field_pad + field_w + field_gap, field_y, field_w, field_h);
    let eye_btn = LogicalRect::new(pass_rect.x + pass_rect.w - 28.0, pass_rect.y + 3.0, 24.0, 26.0);

    canvas.draw_text("Network name (SSID)", ssid_rect.x + 2.0, field_y - 16.0, 10.4, false, theme.text_muted, alpha);
    canvas.draw_text("Password (min 8 chars)", pass_rect.x + 2.0, field_y - 16.0, 10.4, false, theme.text_muted, alpha);

    // Draw SSID box
    let ssid_focused = state.text_focus == TextFieldFocus::HotspotSsid;
    draw_fluent_input_box(
        canvas,
        &ssid_rect,
        state.hotspot_ssid_input,
        "Enter hotspot name...",
        ssid_focused,
        state.caret_visible,
        false,
        0.0,
        theme,
        alpha,
    );

    // Draw Password box
    let pass_focused = state.text_focus == TextFieldFocus::HotspotPass;
    let pass_display = if state.hotspot_show_pass {
        state.hotspot_pass_input.to_string()
    } else {
        "•".repeat(state.hotspot_pass_input.chars().count())
    };
    draw_fluent_input_box(
        canvas,
        &pass_rect,
        &pass_display,
        "Enter password...",
        pass_focused,
        state.caret_visible,
        false,
        28.0,
        theme,
        alpha,
    );

    // Eye button inside password box
    if is_hovered(&eye_btn, state.mouse_logical) {
        canvas.fill_rrect(
            eye_btn.x,
            eye_btn.y,
            eye_btn.w,
            eye_btn.h,
            5.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    draw_eye_icon(
        canvas,
        eye_btn.x + 12.0,
        eye_btn.y + 13.0,
        5.8,
        state.hotspot_show_pass,
        rgba(185, 185, 185, (235.0 * alpha) as u8),
    );

    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: ssid_rect,
            action: HitAction::FocusHotspotSsid,
        });
        layout.hits.push(HitZone {
            rect: pass_rect,
            action: HitAction::FocusHotspotPass,
        });
        layout.hits.push(HitZone {
            rect: eye_btn,
            action: HitAction::ToggleShowHotspotPass,
        });
    }

    // Bottom row inside Hotspot Card: Status note + Win Settings + Apply button
    let act_y = hs_y + 118.0;
    let apply_btn = LogicalRect::new(x + w - field_pad - 92.0, act_y, 92.0, 28.0);
    let win_hs_btn = LogicalRect::new(apply_btn.x - 102.0, act_y, 94.0, 28.0);

    if let Some(ref note) = state.hotspot.status_note {
        let is_err = note.contains("fail")
            || note.contains("error")
            || note.contains("empty")
            || note.contains("8 char")
            || note.contains("returned");
        canvas.draw_text(
            &truncate_text(note, 34),
            x + field_pad + 2.0,
            act_y + 6.5,
            10.5,
            false,
            if is_err {
                theme.danger_rgb
            } else {
                theme.accent_rgb
            },
            alpha,
        );
    } else if state.text_focus != TextFieldFocus::None {
        canvas.draw_text(
            "Type directly · Enter to save · Ctrl+V paste",
            x + field_pad + 2.0,
            act_y + 6.5,
            10.2,
            false,
            theme.text_muted,
            alpha,
        );
    }

    canvas.fill_rrect(
        win_hs_btn.x,
        win_hs_btn.y,
        win_hs_btn.w,
        win_hs_btn.h,
        6.0,
        with_alpha(
            if is_hovered(&win_hs_btn, state.mouse_logical) {
                theme.surface_hover
            } else {
                theme.surface_selected
            },
            alpha,
        ),
    );
    let wlbl = "Win Settings";
    let wlw = canvas.measure_text(wlbl, 10.6, false);
    canvas.draw_text(
        wlbl,
        win_hs_btn.x + (win_hs_btn.w - wlw) * 0.5,
        win_hs_btn.y + 6.5,
        10.6,
        false,
        theme.text_secondary,
        alpha,
    );

    let can_apply = state.hotspot.available && !state.hotspot.busy;
    let app_hov = can_apply && is_hovered(&apply_btn, state.mouse_logical);
    canvas.fill_rrect(
        apply_btn.x,
        apply_btn.y,
        apply_btn.w,
        apply_btn.h,
        6.0,
        with_alpha(
            if !can_apply {
                theme.surface_selected
            } else if app_hov {
                with_alpha(theme.accent, 0.90)
            } else {
                theme.accent
            },
            alpha,
        ),
    );
    let albl = if state.hotspot.busy { "Saving..." } else { "Apply" };
    let alw = canvas.measure_text(albl, 11.2, true);
    canvas.draw_text(
        albl,
        apply_btn.x + (apply_btn.w - alw) * 0.5,
        apply_btn.y + 6.0,
        11.2,
        true,
        if can_apply {
            (18, 18, 18)
        } else {
            theme.text_muted
        },
        alpha,
    );

    if alpha > 0.6 {
        layout.hits.push(HitZone {
            rect: win_hs_btn,
            action: HitAction::OpenWinHotspotSettings,
        });
        if can_apply {
            layout.hits.push(HitZone {
                rect: apply_btn,
                action: HitAction::ApplyHotspotConfig,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fluent_input_box(
    canvas: &mut PaintCanvas,
    rect: &LogicalRect,
    text: &str,
    placeholder: &str,
    focused: bool,
    caret_visible: bool,
    _readonly: bool,
    right_inset: f32,
    theme: &FluentTheme,
    alpha: f32,
) {
    canvas.fill_rrect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        6.0,
        with_alpha(
            if focused {
                rgba(22, 22, 22, 250)
            } else {
                rgba(30, 30, 30, 235)
            },
            alpha,
        ),
    );
    canvas.stroke_rrect(
        rect.x + 0.5,
        rect.y + 0.5,
        rect.w - 1.0,
        rect.h - 1.0,
        6.0,
        1.0,
        with_alpha(
            if focused {
                theme.accent
            } else {
                rgba(82, 82, 82, 220)
            },
            alpha,
        ),
    );
    if focused {
        // Authentic WinUI 3 bottom accent underline inside focused TextBox
        canvas.fill_rrect(
            rect.x + 2.0,
            rect.y + rect.h - 2.0,
            rect.w - 4.0,
            2.0,
            1.0,
            with_alpha(theme.accent, alpha),
        );
    }

    let max_chars = (((rect.w - 20.0 - right_inset) / 6.6).floor() as usize).max(6);
    let shown = if text.is_empty() {
        placeholder.to_string()
    } else if text.chars().count() > max_chars {
        let skip = text.chars().count() - max_chars;
        text.chars().skip(skip).collect()
    } else {
        text.to_string()
    };

    let tx = rect.x + 9.0;
    let ty = rect.y + 8.0;
    canvas.draw_text(
        &shown,
        tx,
        ty,
        11.4,
        false,
        if text.is_empty() {
            theme.text_muted
        } else {
            theme.text_primary
        },
        alpha,
    );

    if focused && caret_visible {
        let cw = if text.is_empty() {
            0.0
        } else {
            canvas.measure_text(&shown, 11.4, false)
        };
        let cx = (tx + cw + 1.0).min(rect.x + rect.w - right_inset - 6.0);
        canvas.fill_rrect(
            cx,
            rect.y + 7.5,
            1.4,
            16.5,
            0.7,
            with_alpha(theme.accent, alpha),
        );
    }
}

fn draw_win11_slider(
    canvas: &PaintCanvas,
    hit_rect: &LogicalRect,
    value: f32,
    muted: bool,
    hovered: bool,
    alpha: f32,
    theme: &FluentTheme,
) {
    let track_h = 4.0;
    let cy = hit_rect.y + hit_rect.h * 0.5;
    let ty = cy - track_h * 0.5;
    let r = track_h * 0.5;

    canvas.fill_rrect(
        hit_rect.x,
        ty,
        hit_rect.w,
        track_h,
        r,
        with_alpha(theme.track_bg, alpha),
    );

    let clamped = value.clamp(0.0, 1.0);
    if clamped > 0.005 {
        let fill_w = (hit_rect.w * clamped).max(track_h);
        let fill_col = if muted {
            with_alpha(theme.danger, alpha * 0.55)
        } else {
            with_alpha(theme.accent, alpha)
        };
        canvas.fill_rrect(hit_rect.x, ty, fill_w, track_h, r, fill_col);
    }

    let thumb_cx = hit_rect.x + hit_rect.w * clamped;
    let outer_r = if hovered { 7.6 } else { 6.6 };
    let inner_r = if hovered { 4.2 } else { 3.1 };
    canvas.fill_circle(thumb_cx, cy, outer_r, rgba(64, 64, 64, (250.0 * alpha) as u8));
    canvas.fill_circle(thumb_cx, cy, outer_r - 0.8, rgba(244, 244, 244, (252.0 * alpha) as u8));
    canvas.fill_circle(
        thumb_cx,
        cy,
        inner_r,
        with_alpha(if muted { theme.danger } else { theme.accent }, alpha),
    );
}

fn is_hovered(rect: &LogicalRect, mouse: Option<(f32, f32)>) -> bool {
    mouse.is_some_and(|(mx, my)| rect.contains(mx, my))
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}
