use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::core::brightness::BrightnessSnapshot;
use crate::core::equalizer::{EQ_LABELS, EQ_PRESET_NAMES};
use crate::core::system::{
    days_in_month, first_weekday_sun0, month_name, prev_month, BatterySnapshot,
    HotspotAvailability, HotspotSnapshot, LocalClock, PowerMode,
};
use crate::core::wifi::{WifiIssue, WifiSnapshot};
use crate::core::{BtConnectionState, DiscoveredBtDevice, SystemAudioSnapshot};

use super::d2d::{ColorF, D2dContext, PaintCanvas, PaintResources};
use super::icons::{
    app_badge_color, draw_battery_icon, draw_bluetooth_icon, draw_chevron_icon,
    draw_chevron_vertical_icon, draw_collapse_minus_icon, draw_device_kind_icon, draw_eye_icon,
    draw_hotspot_icon, draw_lock_icon, draw_mic_icon, draw_peripheral_icon, draw_pin_icon,
    draw_sun_icon, draw_wifi_icon, draw_win11_switch, draw_wired_peripheral_icon,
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
    pub opacity: f32,
    pub compact_alpha: f32,
    pub expanded_alpha: f32,
    /// Gliding horizontal indicator (`0.0..=5.0`) across the 6 main tabs
    pub tab_indicator_pos: f32,
    pub pinned: bool,
    pub active_tab: ActiveTab,
    pub scroll_offset: usize,
    pub mouse_logical: Option<(f32, f32)>,

    // Tab 1: Wi-Fi state
    pub wifi: &'a WifiSnapshot,
    pub wifi_selected_ssid: Option<&'a str>,
    pub wifi_pass_input: &'a str,
    pub wifi_show_pass: bool,

    // Tab 2: Mixer & EQ state
    pub eq_drawer_open: bool,
    pub eq_enabled: bool,
    pub eq_unsupported_os: bool,
    pub eq_active_streams: u32,
    pub eq_gains: [f32; 5],
    pub eq_preset: usize,

    // Tab 3: Devices & Bluetooth discovery state
    pub bt_scanning: bool,
    pub discovered_bt: &'a [DiscoveredBtDevice],

    // Tab 4: Mobile Hotspot state & inline editable fields
    pub hotspot: &'a HotspotSnapshot,
    pub hotspot_ssid_input: &'a str,
    pub hotspot_pass_input: &'a str,
    pub hotspot_show_pass: bool,

    // Tab 5: Time & Calendar state
    pub clock: LocalClock,
    pub cal_view_year: i32,
    pub cal_view_month: u32,

    // Tab 6: Battery, Power & Screen Brightness
    pub battery: &'a BatterySnapshot,
    pub brightness: &'a BrightnessSnapshot,

    // Shared text input & switch spring states
    pub text_focus: TextFieldFocus,
    pub caret_visible: bool,
    pub switch_anims: &'a HashMap<String, f32>,
}

/// 100% GPU-accelerated Direct2D + DirectWrite Apple-Style Notch renderer.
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

    /// Computes minimal balanced width for the collapsed Apple Notch based on actual regional time/date & battery presence.
    pub fn compact_target_width(&mut self, clock: &LocalClock, has_battery: bool) -> f32 {
        let time_str = clock.regional_time_short();
        let date_str = clock.regional_notch_date();
        let tw = self.ctx.measure_text(&time_str, 11.2, true);
        let dw = self.ctx.measure_text(&date_str, 10.6, false);
        let left_audio = 34.0;
        let center_w = tw + 11.0 + dw;
        let right_bat = if has_battery { 66.0 } else { 14.0 };
        (left_audio + center_w + right_bat).clamp(168.0, 310.0)
    }

    /// Computes dynamic width & height tailored to the active Control Center tab and its live content.
    pub fn expanded_target_size(
        &self,
        tab: ActiveTab,
        snap: &SystemAudioSnapshot,
        wifi: &WifiSnapshot,
        wifi_pass_open: bool,
        eq_drawer_open: bool,
        hotspot: &HotspotSnapshot,
        battery: &BatterySnapshot,
        brightness: &BrightnessSnapshot,
    ) -> (f32, f32) {
        let (w, h): (f32, f32) = match tab {
            ActiveTab::Wifi => {
                let mut bh = 42.0 + 70.0 + 30.0 + 38.0; // header + status card + subheader + footer
                if !wifi.hardware_present || !wifi.radio_on {
                    bh += 72.0;
                } else if wifi.issue == WifiIssue::LocationPermissionDenied {
                    bh += 108.0;
                } else {
                    if wifi_pass_open {
                        bh += 98.0;
                    }
                    let vis_nets = wifi.networks.len().clamp(1, if wifi_pass_open { 3 } else { 5 });
                    bh += (vis_nets as f32) * 38.0 + 10.0;
                }
                (488.0, bh.clamp(288.0, 448.0))
            }
            ActiveTab::MixerEq => {
                let mut bh = 42.0 + 44.0; // header + master output row
                if snap.mic_present {
                    bh += 36.0;
                }
                let max_apps = if eq_drawer_open { 2 } else { 4 };
                let vis_apps = snap.apps.len().min(max_apps);
                bh += if vis_apps == 0 {
                    36.0
                } else {
                    (vis_apps as f32) * 36.0 + 8.0
                };
                // Collapsible Equalizer drawer
                bh += if eq_drawer_open { 216.0 } else { 48.0 };
                // Slim Screen Brightness footer strip (when supported)
                if brightness.available {
                    bh += 38.0;
                }
                bh += 38.0; // More Sound Settings + Volume Mixer footer
                (516.0, bh.clamp(312.0, 520.0))
            }
            ActiveTab::DevicesBluetooth => {
                let left_rows = snap.bluetooth_devices.len() + snap.bluetooth_peripherals.len();
                let right_rows =
                    snap.outputs.len() + snap.inputs.len().min(2) + snap.wired_peripherals.len();
                let content_rows = left_rows.max(right_rows).clamp(3, 6);
                let bh = 42.0 + 48.0 + 24.0 + (content_rows as f32) * 44.0 + 56.0;
                (556.0, bh.clamp(362.0, 456.0))
            }
            ActiveTab::Hotspot => {
                let mut bh = 42.0 + 68.0 + 38.0; // header + status card + footer
                if hotspot.available {
                    bh += 126.0; // SSID & Password config card
                    let client_h = if hotspot.is_on {
                        44.0 + (hotspot.clients.len().clamp(1, 3) as f32) * 30.0
                    } else {
                        44.0
                    };
                    bh += client_h + 12.0;
                } else {
                    bh += 68.0;
                }
                (492.0, bh.clamp(256.0, 442.0))
            }
            ActiveTab::Calendar => (496.0, 348.0),
            ActiveTab::BatteryPower => {
                let mut bh: f32 = 42.0 + 54.0; // header + breathing room + footer
                // Battery info card (compact if desktop without battery)
                if battery.has_battery {
                    bh += if battery.health_percent().is_some() {
                        92.0
                    } else {
                        72.0
                    };
                } else {
                    bh += 58.0;
                }
                // Genuine Energy/Battery Saver card
                bh += if battery.saver_note.is_some() { 84.0 } else { 62.0 };
                // Screen Brightness card
                bh += if brightness.available { 64.0 } else { 44.0 };
                // Separate Windows Power Mode card
                bh += 74.0;
                (492.0, bh.clamp(336.0, 466.0))
            }
        };
        (
            w.min(self.theme.canvas_w - 22.0),
            h.min(self.theme.canvas_h - 8.0),
        )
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

    let op = state.opacity.clamp(0.18, 1.0);
    let notch = LogicalRect::new(
        (theme.canvas_w - state.cur_w) * 0.5,
        theme.top_margin,
        state.cur_w,
        state.cur_h,
    );

    // 1. Flush Top-Edge Apple Notch Silhouette (y = 0 seamless bezel + concave top ears + rounded bottom)
    canvas.draw_notch_capsule(
        notch.x,
        notch.y,
        notch.w,
        notch.h,
        theme.notch_ear_r,
        state.cur_r,
        with_alpha(theme.surface_base, op),
        with_alpha(theme.border_outer, op),
        with_alpha(theme.border_inner, op),
    );

    // 2. Collapsed Apple Notch (Strictly 4 minimal items — zero hover triggers!)
    let c_alpha = (state.compact_alpha * op).clamp(0.0, 1.0);
    if c_alpha > 0.02 {
        render_compact_stage(theme, &mut canvas, snap, state, &notch, c_alpha, &mut layout);
    }

    // 3. Expanded 6-Tab System Control Center
    let e_alpha = (state.expanded_alpha * op).clamp(0.0, 1.0);
    if e_alpha > 0.02 {
        render_expanded_stage(theme, &mut canvas, snap, state, &notch, e_alpha, &mut layout);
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

fn is_hovered(rect: &LogicalRect, mouse: Option<(f32, f32)>) -> bool {
    mouse.is_some_and(|(mx, my)| rect.contains(mx, my))
}

/// Stage 0 — Ultra-Minimal Collapsed Apple Notch.
/// Displays ONLY:
///   1. Active audio output device icon (reflects actual default endpoint)
///   2. Regional current time & short date (clicking opens Time & Calendar)
///   3. Battery icon + real percentage (hidden cleanly on desktops without battery)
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

    // 1. Active Audio Output Device Icon (strictly active default output endpoint)
    let audio_col = if snap.master_muted {
        with_alpha(theme.danger, alpha)
    } else {
        rgba(232, 232, 236, (255.0 * alpha) as u8)
    };
    draw_device_kind_icon(
        canvas,
        snap.active_output_kind,
        notch.x + 18.0,
        cy,
        5.8,
        snap.master_volume,
        snap.master_muted,
        audio_col,
        with_alpha(theme.danger, alpha),
    );

    // 2. Regional Time & Short Date
    let time_str = state.clock.regional_time_short();
    let date_str = state.clock.regional_notch_date();
    let tw = canvas.measure_text(&time_str, 11.2, true);
    let dw = canvas.measure_text(&date_str, 10.6, false);

    let time_x = notch.x + 33.0;
    canvas.draw_text(
        &time_str,
        time_x,
        cy - 7.5,
        11.2,
        true,
        theme.text_primary,
        alpha,
    );

    // Subtle separator dot between time and date
    canvas.fill_circle(
        time_x + tw + 5.5,
        cy + 0.3,
        1.25,
        rgba(140, 142, 150, (200.0 * alpha) as u8),
    );

    let date_x = time_x + tw + 11.0;
    canvas.draw_text(
        &date_str,
        date_x,
        cy - 7.1,
        10.6,
        false,
        theme.text_secondary,
        alpha,
    );

    let time_date_rect = LogicalRect::new(time_x - 3.0, notch.y, (tw + 11.0 + dw + 6.0).max(40.0), notch.h);

    // 3. Battery icon + real percentage (hidden cleanly on desktop PCs without a battery)
    if state.battery.has_battery {
        let sep_x = notch.x + notch.w - 60.0;
        canvas.fill_rrect(
            sep_x,
            cy - 5.5,
            1.0,
            11.0,
            0.5,
            with_alpha(theme.divider, alpha * 1.5),
        );

        let bat_cx = sep_x + 14.0;
        draw_battery_icon(
            canvas,
            bat_cx,
            cy,
            5.4,
            state.battery.percent,
            state.battery.charging,
            state.battery.saver_on,
            rgba(210, 212, 218, (235.0 * alpha) as u8),
            with_alpha(theme.accent, alpha),
        );

        let bpct = format!("{}%", state.battery.percent);
        let bpw = canvas.measure_text(&bpct, 10.4, false);
        canvas.draw_text(
            &bpct,
            notch.x + notch.w - 10.0 - bpw,
            cy - 7.0,
            10.4,
            false,
            if state.battery.saver_on || state.battery.charging {
                theme.success_rgb
            } else if state.battery.percent <= 18 {
                theme.danger_rgb
            } else {
                theme.text_primary
            },
            alpha,
        );
    }

    // Strict Click-Only Hit Zones (NO scroll/wheel, NO extra controls, NO hover expansion)
    if state.stage == IslandStage::Compact {
        layout.hits.push(HitZone {
            rect: notch.clone(),
            action: HitAction::CompactNotchBody,
        });
        layout.hits.push(HitZone {
            rect: time_date_rect,
            action: HitAction::CompactTimeDateClick,
        });
    }
}

/// Stage 1 — Expanded 6-Tab Windows System Control Center.
fn render_expanded_stage(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    notch: &LogicalRect,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let header_h = 40.0;
    let body_x = notch.x + 14.0;
    let body_w = (notch.w - 28.0).max(200.0);

    // Header drag zone (bottom layer; tabs & buttons sit on top)
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: LogicalRect::new(notch.x, notch.y, notch.w, header_h),
            action: HitAction::IslandDragHeader,
        });
    }

    // 6 Main Tabs proportionally spaced across header bar
    let tabs = ActiveTab::all();
    let tabs_left = notch.x + 12.0;
    let tabs_right = notch.x + notch.w - 64.0;
    let avail_w = (tabs_right - tabs_left).max(240.0);

    let mut label_ws = [0.0f32; 6];
    let mut sum_w = 0.0f32;
    for (i, tab) in tabs.iter().enumerate() {
        let w = canvas.measure_text(tab.label(), 11.4, true);
        label_ws[i] = w;
        sum_w += w;
    }
    let extra_each = ((avail_w - sum_w) / 6.0).max(6.0);
    let mut tab_centers = [0.0f32; 6];
    let mut cur_x = tabs_left;

    for (i, tab) in tabs.iter().enumerate() {
        let slot_w = label_ws[i] + extra_each;
        let tab_rect = LogicalRect::new(cur_x, notch.y + 4.0, slot_w, header_h - 6.0);
        let active = state.active_tab == *tab;
        let hov = state.stage == IslandStage::Expanded && is_hovered(&tab_rect, state.mouse_logical);

        if hov && !active {
            canvas.fill_rrect(
                tab_rect.x + 2.0,
                tab_rect.y + 4.0,
                tab_rect.w - 4.0,
                tab_rect.h - 8.0,
                6.0,
                with_alpha(theme.surface_subtle, alpha * 0.8),
            );
        }

        let tw = canvas.measure_text(tab.label(), 11.4, active);
        let cx = tab_rect.x + tab_rect.w * 0.5;
        tab_centers[i] = cx;
        canvas.draw_text(
            tab.label(),
            cx - tw * 0.5,
            notch.y + 12.5,
            11.4,
            active,
            if active {
                theme.text_primary
            } else if hov {
                (218, 220, 226)
            } else {
                theme.text_secondary
            },
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: tab_rect,
                action: HitAction::SelectTab(*tab),
            });
        }
        cur_x += slot_w;
    }

    // Gliding accent underline under active tab
    let idx_f = state.tab_indicator_pos.clamp(0.0, 5.0);
    let i0 = (idx_f.floor() as usize).min(5);
    let i1 = (i0 + 1).min(5);
    let frac = idx_f - i0 as f32;
    let ind_cx = tab_centers[i0] + (tab_centers[i1] - tab_centers[i0]) * frac;
    let ind_w = 24.0;
    canvas.fill_rrect(
        ind_cx - ind_w * 0.5,
        notch.y + header_h - 3.0,
        ind_w,
        2.5,
        1.25,
        with_alpha(theme.accent, alpha),
    );

    // Pin & Collapse buttons on top-right
    let close_btn = LogicalRect::new(notch.x + notch.w - 34.0, notch.y + 9.0, 24.0, 22.0);
    let pin_btn = LogicalRect::new(close_btn.x - 26.0, notch.y + 9.0, 24.0, 22.0);

    let pin_hov = state.stage == IslandStage::Expanded && is_hovered(&pin_btn, state.mouse_logical);
    if pin_hov || state.pinned {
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
        pin_btn.x + pin_btn.w * 0.5,
        pin_btn.y + pin_btn.h * 0.5,
        5.0,
        state.pinned,
        if state.pinned {
            with_alpha(theme.accent, alpha)
        } else {
            rgba(182, 184, 192, (235.0 * alpha) as u8)
        },
    );

    let close_hov =
        state.stage == IslandStage::Expanded && is_hovered(&close_btn, state.mouse_logical);
    if close_hov {
        canvas.fill_rrect(
            close_btn.x,
            close_btn.y,
            close_btn.w,
            close_btn.h,
            6.0,
            with_alpha(theme.surface_hover, alpha),
        );
    }
    draw_collapse_minus_icon(
        canvas,
        close_btn.x + close_btn.w * 0.5,
        close_btn.y + close_btn.h * 0.5,
        5.4,
        rgba(202, 204, 212, (240.0 * alpha) as u8),
    );

    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: pin_btn,
            action: HitAction::TogglePin,
        });
        layout.hits.push(HitZone {
            rect: close_btn,
            action: HitAction::CollapseToCompact,
        });
    }

    // Header separator
    canvas.fill_rrect(
        notch.x + 12.0,
        notch.y + header_h,
        notch.w - 24.0,
        1.0,
        0.0,
        with_alpha(theme.divider, alpha),
    );

    let content_top = notch.y + header_h + 10.0;
    let footer_y = notch.y + notch.h - 36.0;

    match state.active_tab {
        ActiveTab::Wifi => {
            render_tab_wifi(theme, canvas, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
        ActiveTab::MixerEq => {
            render_tab_mixer_eq(theme, canvas, snap, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
        ActiveTab::DevicesBluetooth => {
            render_tab_devices_bt(theme, canvas, snap, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
        ActiveTab::Hotspot => {
            render_tab_hotspot(theme, canvas, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
        ActiveTab::Calendar => {
            render_tab_calendar(theme, canvas, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
        ActiveTab::BatteryPower => {
            render_tab_battery_power(theme, canvas, state, body_x, content_top, body_w, footer_y, alpha, layout);
        }
    }
}

/// Reusable subtle pill/settings button.
#[allow(clippy::too_many_arguments)]
fn draw_action_button(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    rect: &LogicalRect,
    label: &str,
    primary: bool,
    disabled: bool,
    hovered: bool,
    alpha: f32,
) {
    let fill = if disabled {
        with_alpha(theme.surface_subtle, alpha * 0.55)
    } else if primary {
        with_alpha(theme.accent, if hovered { alpha } else { alpha * 0.90 })
    } else if hovered {
        with_alpha(theme.surface_hover, alpha)
    } else {
        with_alpha(theme.surface_subtle, alpha)
    };
    canvas.fill_rrect(rect.x, rect.y, rect.w, rect.h, 7.0, fill);
    if !primary {
        canvas.stroke_rrect(
            rect.x + 0.5,
            rect.y + 0.5,
            rect.w - 1.0,
            rect.h - 1.0,
            7.0,
            1.0,
            with_alpha(theme.border_inner, alpha * 0.8),
        );
    }
    let tw = canvas.measure_text(label, 10.6, primary);
    canvas.draw_text(
        label,
        rect.x + (rect.w - tw) * 0.5,
        rect.y + (rect.h - 14.5) * 0.5,
        10.6,
        primary,
        if disabled {
            theme.text_muted
        } else if primary {
            (18, 18, 20)
        } else {
            theme.text_primary
        },
        alpha,
    );
}

/// Reusable horizontal slider bar with smooth fill & knob.
#[allow(clippy::too_many_arguments)]
fn draw_slider_bar(
    theme: &FluentTheme,
    canvas: &PaintCanvas,
    track: &LogicalRect,
    frac: f32,
    muted: bool,
    hovered: bool,
    alpha: f32,
) {
    let f = frac.clamp(0.0, 1.0);
    let cy = track.y + track.h * 0.5;
    let th = 4.0;
    canvas.fill_rrect(
        track.x,
        cy - th * 0.5,
        track.w,
        th,
        th * 0.5,
        with_alpha(theme.track_bg, alpha),
    );
    if f > 0.004 {
        let fw = (track.w * f).max(th);
        let fill = if muted {
            with_alpha(theme.danger, alpha * 0.6)
        } else {
            with_alpha(theme.accent, alpha)
        };
        canvas.fill_rrect(track.x, cy - th * 0.5, fw, th, th * 0.5, fill);
    }
    let kx = track.x + track.w * f;
    let outer_r = if hovered { 6.6 } else { 5.8 };
    canvas.fill_circle(kx, cy, outer_r, rgba(240, 240, 244, (255.0 * alpha) as u8));
    canvas.fill_circle(
        kx,
        cy,
        outer_r * 0.45,
        if muted {
            with_alpha(theme.danger, alpha)
        } else {
            with_alpha(theme.accent, alpha)
        },
    );
}

// ============================================================================
// TAB 1: WI-FI
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_wifi(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let wifi = state.wifi;

    // 1. Connection Status & Master Wi-Fi Toggle Card
    let card_h = 62.0;
    canvas.fill_rrect(x, y, w, card_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    canvas.stroke_rrect(
        x + 0.5,
        y + 0.5,
        w - 1.0,
        card_h - 1.0,
        10.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.8),
    );

    let sig = wifi.connected_signal.unwrap_or(if wifi.connected { 80 } else { 0 });
    draw_wifi_icon(
        canvas,
        x + 24.0,
        y + card_h * 0.5,
        9.0,
        if wifi.radio_on { sig.max(30) } else { 0 },
        wifi.hardware_present && wifi.radio_on,
        if wifi.connected {
            with_alpha(theme.accent, alpha)
        } else {
            rgba(220, 222, 228, (240.0 * alpha) as u8)
        },
        rgba(96, 98, 106, (210.0 * alpha) as u8),
    );

    let (badge, subtitle, badge_col) = if !wifi.hardware_present {
        ("UNAVAILABLE", String::from("Wi-Fi adapter not detected on this PC"), theme.text_muted)
    } else if !wifi.radio_on {
        ("WI-FI OFF", String::from("Turn on Wi-Fi to view and join networks"), theme.text_secondary)
    } else if wifi.connected {
        let net_name = wifi
            .connected_ssid
            .as_deref()
            .unwrap_or("Connected Network");
        let sig_txt = wifi
            .connected_signal
            .map(|s| format!("  ·  {}% signal", s))
            .unwrap_or_default();
        (
            "CONNECTED",
            format!("Network: {}{}", truncate_text(net_name, 26), sig_txt),
            theme.success_rgb,
        )
    } else {
        (
            "NOT CONNECTED",
            if wifi.networks.is_empty() {
                String::from("No active Wi-Fi connection")
            } else {
                format!("{} available networks detected", wifi.networks.len())
            },
            theme.warning_rgb,
        )
    };

    canvas.draw_text(badge, x + 46.0, y + 12.0, 9.8, true, badge_col, alpha);
    canvas.draw_text(&subtitle, x + 46.0, y + 30.0, 11.4, false, theme.text_primary, alpha);

    // Master Wi-Fi Toggle Switch + optional Disconnect button
    let sw_rect = LogicalRect::new(x + w - 48.0, y + (card_h - 20.0) * 0.5, 36.0, 20.0);
    if wifi.hardware_present {
        draw_win11_switch(
            canvas,
            &sw_rect,
            switch_pos(state, "wifi_radio", wifi.radio_on),
            wifi.radio_busy,
            theme.accent,
            is_hovered(&sw_rect, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: sw_rect.clone(),
                action: HitAction::ToggleWifiRadio,
            });
        }
    }

    if wifi.connected && wifi.radio_on {
        let disc_btn = LogicalRect::new(sw_rect.x - 78.0, y + (card_h - 24.0) * 0.5, 70.0, 24.0);
        draw_action_button(
            theme,
            canvas,
            &disc_btn,
            "Disconnect",
            false,
            false,
            is_hovered(&disc_btn, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: disc_btn,
                action: HitAction::DisconnectWifi,
            });
        }
    }

    // 2. Available Networks Header & Refresh Button
    let mut cur_y = y + card_h + 10.0;
    canvas.draw_text(
        if wifi.scanning {
            "Scanning Wi-Fi networks..."
        } else {
            "Available networks"
        },
        x + 2.0,
        cur_y + 3.0,
        10.6,
        true,
        theme.text_secondary,
        alpha,
    );

    if wifi.hardware_present && wifi.radio_on {
        let ref_btn = LogicalRect::new(x + w - 70.0, cur_y, 70.0, 22.0);
        draw_action_button(
            theme,
            canvas,
            &ref_btn,
            if wifi.scanning { "Scanning" } else { "Refresh" },
            false,
            wifi.scanning,
            is_hovered(&ref_btn, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded && !wifi.scanning {
            layout.hits.push(HitZone {
                rect: ref_btn,
                action: HitAction::RefreshWifi,
            });
        }
    }
    cur_y += 28.0;

    // 3. Body: Location Permission fallback / Disabled / Inline Password Prompt / Network List
    if !wifi.hardware_present {
        draw_info_banner(
            theme,
            canvas,
            x,
            cur_y,
            w,
            56.0,
            "No Wi-Fi hardware detected on this computer.",
            "Ethernet or other network connections can be managed in Windows Settings.",
            alpha,
        );
    } else if !wifi.radio_on {
        draw_info_banner(
            theme,
            canvas,
            x,
            cur_y,
            w,
            56.0,
            "Wi-Fi adapter is turned off.",
            "Toggle the switch above to enable Wi-Fi and scan nearby networks.",
            alpha,
        );
    } else if wifi.issue == WifiIssue::LocationPermissionDenied {
        let box_h = 92.0;
        canvas.fill_rrect(x, cur_y, w, box_h, 9.0, with_alpha(theme.surface_subtle, alpha));
        canvas.draw_text(
            "Windows Location permission required for Wi-Fi scan",
            x + 14.0,
            cur_y + 12.0,
            11.2,
            true,
            theme.warning_rgb,
            alpha,
        );
        canvas.draw_text(
            "Windows 11 requires Location Services to list nearby networks. Turn it on or use Windows Settings.",
            x + 14.0,
            cur_y + 31.0,
            10.0,
            false,
            theme.text_secondary,
            alpha,
        );
        let loc_btn = LogicalRect::new(x + 14.0, cur_y + 56.0, 152.0, 26.0);
        draw_action_button(
            theme,
            canvas,
            &loc_btn,
            "Open Location Settings",
            true,
            false,
            is_hovered(&loc_btn, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: loc_btn,
                action: HitAction::OpenWinLocationSettings,
            });
        }
    } else {
        // Inline Password Prompt Drawer (when user clicked an unsaved secured network)
        if let Some(target_ssid) = state.wifi_selected_ssid {
            let prompt_h = 88.0;
            canvas.fill_rrect(
                x,
                cur_y,
                w,
                prompt_h,
                9.0,
                with_alpha(theme.surface_selected, alpha),
            );
            canvas.stroke_rrect(
                x + 0.5,
                cur_y + 0.5,
                w - 1.0,
                prompt_h - 1.0,
                9.0,
                1.0,
                with_alpha(theme.accent, alpha * 0.55),
            );
            canvas.draw_text(
                &format!("Connect to \"{}\"", truncate_text(target_ssid, 34)),
                x + 12.0,
                cur_y + 9.0,
                11.0,
                true,
                theme.text_primary,
                alpha,
            );

            let input_rect = LogicalRect::new(x + 12.0, cur_y + 31.0, w - 166.0, 28.0);
            let focused = state.text_focus == TextFieldFocus::WifiPassword;
            draw_text_input_box(
                theme,
                canvas,
                &input_rect,
                state.wifi_pass_input,
                "Enter network password",
                !state.wifi_show_pass,
                focused,
                state.caret_visible,
                alpha,
            );

            let eye_btn = LogicalRect::new(input_rect.x + input_rect.w - 28.0, input_rect.y + 3.0, 24.0, 22.0);
            draw_eye_icon(
                canvas,
                eye_btn.x + eye_btn.w * 0.5,
                eye_btn.y + eye_btn.h * 0.5,
                5.4,
                state.wifi_show_pass,
                rgba(190, 192, 200, (235.0 * alpha) as u8),
            );

            let cancel_btn = LogicalRect::new(input_rect.x + input_rect.w + 8.0, cur_y + 31.0, 64.0, 28.0);
            let conn_btn = LogicalRect::new(cancel_btn.x + 70.0, cur_y + 31.0, 72.0, 28.0);
            let busy_conn = wifi.connecting_ssid.is_some();

            draw_action_button(
                theme,
                canvas,
                &cancel_btn,
                "Cancel",
                false,
                false,
                is_hovered(&cancel_btn, state.mouse_logical),
                alpha,
            );
            draw_action_button(
                theme,
                canvas,
                &conn_btn,
                if busy_conn { "Joining..." } else { "Connect" },
                true,
                busy_conn,
                is_hovered(&conn_btn, state.mouse_logical),
                alpha,
            );
            canvas.draw_text(
                "Password is passed directly to Windows WLAN and never logged or stored by Nyxibel.",
                x + 12.0,
                cur_y + 66.0,
                9.4,
                false,
                theme.text_muted,
                alpha,
            );

            if state.stage == IslandStage::Expanded {
                layout.hits.push(HitZone {
                    rect: input_rect,
                    action: HitAction::FocusWifiPassword,
                });
                layout.hits.push(HitZone {
                    rect: eye_btn,
                    action: HitAction::ToggleShowWifiPass,
                });
                layout.hits.push(HitZone {
                    rect: cancel_btn,
                    action: HitAction::CancelWifiConnect,
                });
                if !busy_conn {
                    layout.hits.push(HitZone {
                        rect: conn_btn,
                        action: HitAction::ConnectWifiSubmit,
                    });
                }
            }
            cur_y += prompt_h + 8.0;
        }

        // Scrollable available networks list
        let list_avail_h = (footer_y - 8.0 - cur_y).max(38.0);
        let row_h = 36.0;
        let max_rows = (list_avail_h / row_h).floor().max(1.0) as usize;
        if wifi.networks.is_empty() {
            let empty_msg = match &wifi.issue {
                WifiIssue::OperationError(e) => e.as_str(),
                _ if wifi.scanning => "Searching for nearby Wi-Fi access points...",
                _ => "No Wi-Fi networks found. Click Refresh to scan again.",
            };
            canvas.draw_text(empty_msg, x + 6.0, cur_y + 10.0, 10.8, false, theme.text_secondary, alpha);
        } else {
            let start = state.scroll_offset.min(wifi.networks.len().saturating_sub(max_rows));
            let list_rect = LogicalRect::new(x, cur_y, w, (max_rows as f32) * row_h);
            if state.stage == IslandStage::Expanded && wifi.networks.len() > max_rows {
                layout.wheels.push(WheelZone {
                    rect: list_rect,
                    target: WheelTarget::ScrollList,
                });
            }
            for (idx, net) in wifi.networks.iter().skip(start).take(max_rows).enumerate() {
                let ry = cur_y + (idx as f32) * row_h;
                let row = LogicalRect::new(x, ry, w, row_h - 3.0);
                let hov = is_hovered(&row, state.mouse_logical);
                let is_connecting = wifi.connecting_ssid.as_deref() == Some(net.ssid.as_str());

                if net.connected || hov || is_connecting {
                    canvas.fill_rrect(
                        row.x,
                        row.y,
                        row.w,
                        row.h,
                        7.0,
                        with_alpha(
                            if net.connected {
                                theme.surface_selected
                            } else {
                                theme.surface_hover
                            },
                            alpha * 0.9,
                        ),
                    );
                }

                draw_wifi_icon(
                    canvas,
                    row.x + 17.0,
                    row.y + row.h * 0.5,
                    6.8,
                    net.signal_pct,
                    true,
                    if net.connected {
                        with_alpha(theme.accent, alpha)
                    } else {
                        rgba(218, 220, 226, (235.0 * alpha) as u8)
                    },
                    rgba(90, 92, 98, (180.0 * alpha) as u8),
                );
                if net.security.needs_passphrase() {
                    draw_lock_icon(
                        canvas,
                        row.x + 31.0,
                        row.y + row.h * 0.5 + 1.0,
                        3.6,
                        rgba(162, 164, 172, (220.0 * alpha) as u8),
                    );
                }

                canvas.draw_text(
                    &truncate_text(&net.ssid, 28),
                    row.x + 42.0,
                    row.y + 8.5,
                    11.2,
                    net.connected,
                    theme.text_primary,
                    alpha,
                );

                let right_tag = if is_connecting {
                    String::from("Connecting...")
                } else if net.connected {
                    format!("Connected · {}%", net.signal_pct)
                } else if net.saved_profile.is_some() {
                    format!("Saved · {} · {}%", net.security.label(), net.signal_pct)
                } else {
                    format!("{} · {}%", net.security.label(), net.signal_pct)
                };
                let rtw = canvas.measure_text(&right_tag, 10.0, net.connected);
                canvas.draw_text(
                    &right_tag,
                    row.x + row.w - 10.0 - rtw,
                    row.y + 9.5,
                    10.0,
                    net.connected,
                    if net.connected {
                        theme.success_rgb
                    } else if is_connecting {
                        theme.accent_rgb
                    } else {
                        theme.text_secondary
                    },
                    alpha,
                );

                if state.stage == IslandStage::Expanded && !net.connected && !is_connecting {
                    layout.hits.push(HitZone {
                        rect: row,
                        action: HitAction::SelectWifiNetwork(net.ssid.clone()),
                    });
                }
            }
        }
    }

    // 4. Footer: Status note + More Wi-Fi Settings
    if let Some(ref note) = wifi.status_note {
        canvas.draw_text(
            &truncate_text(note, 40),
            x + 2.0,
            footer_y + 6.0,
            10.0,
            false,
            theme.accent_rgb,
            alpha,
        );
    }
    let more_btn = LogicalRect::new(x + w - 126.0, footer_y, 126.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &more_btn,
        "More Wi-Fi Settings",
        false,
        false,
        is_hovered(&more_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: more_btn,
            action: HitAction::OpenWinWifiSettings,
        });
    }
}

// ============================================================================
// TAB 2: MIXER & EQ (+ COLLAPSIBLE EQ DRAWER + BRIGHTNESS QUICK STRIP)
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_mixer_eq(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let mut cur_y = y;

    // 1. Master Output Row (with active output quick cycle badge)
    let out_row = LogicalRect::new(x, cur_y, w, 34.0);
    let out_icon_btn = LogicalRect::new(x, cur_y + 2.0, 28.0, 30.0);
    draw_device_kind_icon(
        canvas,
        snap.active_output_kind,
        x + 14.0,
        cur_y + 17.0,
        6.5,
        snap.master_volume,
        snap.master_muted,
        rgba(232, 234, 240, (245.0 * alpha) as u8),
        with_alpha(theme.danger, alpha),
    );

    let out_lbl_rect = LogicalRect::new(x + 30.0, cur_y + 4.0, 108.0, 26.0);
    let out_lbl_hov = snap.outputs.len() > 1 && is_hovered(&out_lbl_rect, state.mouse_logical);
    if out_lbl_hov {
        canvas.fill_rrect(
            out_lbl_rect.x - 3.0,
            out_lbl_rect.y,
            out_lbl_rect.w + 4.0,
            out_lbl_rect.h,
            6.0,
            with_alpha(theme.surface_hover, alpha * 0.8),
        );
    }
    canvas.draw_text(
        &truncate_text(&snap.active_output_name, 15),
        x + 32.0,
        cur_y + 9.0,
        11.2,
        true,
        theme.text_primary,
        alpha,
    );

    let out_track = LogicalRect::new(x + 146.0, cur_y + 6.0, w - 234.0, 22.0);
    draw_slider_bar(
        theme,
        canvas,
        &out_track,
        snap.master_volume,
        snap.master_muted,
        is_hovered(&out_track, state.mouse_logical),
        alpha,
    );

    let pct = format!("{}%", (snap.master_volume * 100.0).round() as i32);
    let pw = canvas.measure_text(&pct, 10.6, false);
    canvas.draw_text(
        &pct,
        x + w - 48.0 - pw,
        cur_y + 9.5,
        10.6,
        false,
        if snap.master_muted {
            theme.danger_rgb
        } else {
            theme.text_secondary
        },
        alpha,
    );

    let out_sw = LogicalRect::new(x + w - 38.0, cur_y + 7.0, 36.0, 20.0);
    draw_win11_switch(
        canvas,
        &out_sw,
        switch_pos(state, "master_out", !snap.master_muted),
        false,
        theme.accent,
        is_hovered(&out_sw, state.mouse_logical),
        alpha,
    );

    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: out_icon_btn,
            action: HitAction::MasterMuteToggle,
        });
        if snap.outputs.len() > 1 {
            layout.hits.push(HitZone {
                rect: out_lbl_rect,
                action: HitAction::CycleNextOutput,
            });
        }
        layout.hits.push(HitZone {
            rect: out_track.clone(),
            action: HitAction::MasterSlider(out_track),
        });
        layout.hits.push(HitZone {
            rect: out_sw,
            action: HitAction::MasterMuteToggle,
        });
        layout.wheels.push(WheelZone {
            rect: out_row,
            target: WheelTarget::MasterOutput,
        });
    }
    cur_y += 38.0;

    // 2. Master Microphone Row (when mic present)
    if snap.mic_present {
        let mic_row = LogicalRect::new(x, cur_y, w, 32.0);
        let mic_icon_btn = LogicalRect::new(x, cur_y + 1.0, 28.0, 30.0);
        draw_mic_icon(
            canvas,
            x + 14.0,
            cur_y + 16.0,
            6.2,
            snap.mic_muted,
            rgba(218, 220, 226, (235.0 * alpha) as u8),
            with_alpha(theme.danger, alpha),
        );
        canvas.draw_text("Microphone", x + 32.0, cur_y + 8.5, 11.0, false, theme.text_secondary, alpha);

        let mic_track = LogicalRect::new(x + 146.0, cur_y + 5.0, w - 234.0, 22.0);
        draw_slider_bar(
            theme,
            canvas,
            &mic_track,
            snap.mic_volume,
            snap.mic_muted,
            is_hovered(&mic_track, state.mouse_logical),
            alpha,
        );

        let mpct = format!("{}%", (snap.mic_volume * 100.0).round() as i32);
        let mpw = canvas.measure_text(&mpct, 10.4, false);
        canvas.draw_text(
            &mpct,
            x + w - 48.0 - mpw,
            cur_y + 9.0,
            10.4,
            false,
            if snap.mic_muted {
                theme.danger_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );

        let mic_sw = LogicalRect::new(x + w - 38.0, cur_y + 6.0, 36.0, 20.0);
        draw_win11_switch(
            canvas,
            &mic_sw,
            switch_pos(state, "master_mic", !snap.mic_muted),
            false,
            theme.accent,
            is_hovered(&mic_sw, state.mouse_logical),
            alpha,
        );

        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: mic_icon_btn,
                action: HitAction::MicMuteToggle,
            });
            layout.hits.push(HitZone {
                rect: mic_track.clone(),
                action: HitAction::MicSlider(mic_track),
            });
            layout.hits.push(HitZone {
                rect: mic_sw,
                action: HitAction::MicMuteToggle,
            });
            layout.wheels.push(WheelZone {
                rect: mic_row,
                target: WheelTarget::MasterMic,
            });
        }
        cur_y += 35.0;
    }

    // Hairline divider before Per-App Mixer
    canvas.fill_rrect(x, cur_y, w, 1.0, 0.0, with_alpha(theme.divider, alpha));
    cur_y += 7.0;

    // 3. Per-App Audio Sessions
    let max_apps = if state.eq_drawer_open { 2 } else { 4 };
    if snap.apps.is_empty() {
        canvas.draw_text(
            "No apps currently playing audio",
            x + 4.0,
            cur_y + 5.0,
            10.6,
            false,
            theme.text_muted,
            alpha,
        );
        cur_y += 28.0;
    } else {
        let start = state.scroll_offset.min(snap.apps.len().saturating_sub(max_apps));
        let vis = snap.apps.len().min(max_apps);
        for (i, app) in snap.apps.iter().skip(start).take(vis).enumerate() {
            let ry = cur_y + (i as f32) * 35.0;
            let badge_rect = LogicalRect::new(x + 2.0, ry + 4.0, 24.0, 24.0);
            canvas.fill_rrect(
                badge_rect.x,
                badge_rect.y,
                badge_rect.w,
                badge_rect.h,
                6.0,
                with_alpha(app_badge_color(&app.key), alpha * 0.9),
            );
            let ch = app.display_name.chars().next().unwrap_or('A').to_ascii_uppercase().to_string();
            let cw = canvas.measure_text(&ch, 10.6, true);
            canvas.draw_text(
                &ch,
                badge_rect.x + (badge_rect.w - cw) * 0.5,
                badge_rect.y + 4.8,
                10.6,
                true,
                (248, 248, 250),
                alpha,
            );

            canvas.draw_text(
                &truncate_text(&app.display_name, 15),
                x + 33.0,
                ry + 9.0,
                11.0,
                false,
                theme.text_primary,
                alpha,
            );

            let tr = LogicalRect::new(x + 146.0, ry + 5.0, w - 234.0, 22.0);
            draw_slider_bar(
                theme,
                canvas,
                &tr,
                app.volume,
                app.muted,
                is_hovered(&tr, state.mouse_logical),
                alpha,
            );

            let apct = format!("{}%", (app.volume * 100.0).round() as i32);
            let apw = canvas.measure_text(&apct, 10.2, false);
            canvas.draw_text(
                &apct,
                x + w - 48.0 - apw,
                ry + 9.2,
                10.2,
                false,
                if app.muted {
                    theme.danger_rgb
                } else {
                    theme.text_secondary
                },
                alpha,
            );

            let sw = LogicalRect::new(x + w - 38.0, ry + 6.0, 36.0, 20.0);
            let sw_key = format!("app:{}", app.key);
            draw_win11_switch(
                canvas,
                &sw,
                switch_pos(state, &sw_key, !app.muted),
                false,
                theme.accent,
                is_hovered(&sw, state.mouse_logical),
                alpha,
            );

            if state.stage == IslandStage::Expanded {
                layout.hits.push(HitZone {
                    rect: badge_rect,
                    action: HitAction::AppMuteToggle(app.key.clone()),
                });
                layout.hits.push(HitZone {
                    rect: tr.clone(),
                    action: HitAction::AppSlider {
                        key: app.key.clone(),
                        track: tr,
                    },
                });
                layout.hits.push(HitZone {
                    rect: sw,
                    action: HitAction::AppMuteToggle(app.key.clone()),
                });
                layout.wheels.push(WheelZone {
                    rect: LogicalRect::new(x, ry, w, 34.0),
                    target: WheelTarget::App(app.key.clone()),
                });
            }
        }
        cur_y += (vis as f32) * 35.0 + 4.0;
    }

    // 4. Collapsible Equalizer Drawer (reuses existing 5-band Equalizer DSP & presets!)
    let eq_h = if state.eq_drawer_open { 208.0 } else { 40.0 };
    let eq_card = LogicalRect::new(x, cur_y, w, eq_h);
    canvas.fill_rrect(
        eq_card.x,
        eq_card.y,
        eq_card.w,
        eq_card.h,
        10.0,
        with_alpha(theme.surface_subtle, alpha),
    );
    canvas.stroke_rrect(
        eq_card.x + 0.5,
        eq_card.y + 0.5,
        eq_card.w - 1.0,
        eq_card.h - 1.0,
        10.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.8),
    );

    let eq_header = LogicalRect::new(eq_card.x, eq_card.y, eq_card.w, 40.0);
    let eq_sw = LogicalRect::new(eq_card.x + 12.0, eq_card.y + 10.0, 36.0, 20.0);
    draw_win11_switch(
        canvas,
        &eq_sw,
        switch_pos(state, "eq_master", state.eq_enabled),
        false,
        theme.accent,
        is_hovered(&eq_sw, state.mouse_logical),
        alpha,
    );

    let eq_status = if state.eq_unsupported_os {
        String::from("Equalizer  ·  Requires Win10 21H2+ / Win11")
    } else if state.eq_enabled {
        let pname = EQ_PRESET_NAMES.get(state.eq_preset).copied().unwrap_or("Custom");
        if state.eq_active_streams > 0 {
            format!("Equalizer  ·  {} ({} active)", pname, state.eq_active_streams)
        } else {
            format!("Equalizer  ·  On ({})", pname)
        }
    } else {
        String::from("Equalizer  ·  Off")
    };
    canvas.draw_text(
        &eq_status,
        eq_card.x + 56.0,
        eq_card.y + 12.5,
        11.0,
        state.eq_enabled,
        if state.eq_enabled {
            theme.text_primary
        } else {
            theme.text_secondary
        },
        alpha,
    );

    // Drawer chevron toggle on right
    let chev_btn = LogicalRect::new(eq_card.x + eq_card.w - 34.0, eq_card.y + 8.0, 24.0, 24.0);
    draw_chevron_vertical_icon(
        canvas,
        chev_btn.x + chev_btn.w * 0.5,
        chev_btn.y + chev_btn.h * 0.5,
        5.0,
        !state.eq_drawer_open,
        rgba(196, 198, 206, (235.0 * alpha) as u8),
    );

    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: eq_header,
            action: HitAction::ToggleEqDrawer,
        });
        layout.hits.push(HitZone {
            rect: eq_sw,
            action: HitAction::EqToggle,
        });
    }

    if state.eq_drawer_open {
        // 5 Preset chips
        let py = eq_card.y + 44.0;
        let chip_gap = 6.0;
        let chip_w = (eq_card.w - 24.0 - chip_gap * 4.0) / 5.0;
        for (idx, name) in EQ_PRESET_NAMES.iter().enumerate() {
            let cx = eq_card.x + 12.0 + (idx as f32) * (chip_w + chip_gap);
            let chip = LogicalRect::new(cx, py, chip_w, 22.0);
            let sel = state.eq_preset == idx;
            let hov = is_hovered(&chip, state.mouse_logical);
            canvas.fill_rrect(
                chip.x,
                chip.y,
                chip.w,
                chip.h,
                6.0,
                with_alpha(
                    if sel {
                        theme.surface_selected
                    } else if hov {
                        theme.surface_hover
                    } else {
                        rgba(26, 26, 29, 240)
                    },
                    alpha,
                ),
            );
            if sel {
                canvas.stroke_rrect(
                    chip.x + 0.5,
                    chip.y + 0.5,
                    chip.w - 1.0,
                    chip.h - 1.0,
                    6.0,
                    1.0,
                    with_alpha(theme.accent, alpha * 0.85),
                );
            }
            let nw = canvas.measure_text(name, 10.0, sel);
            canvas.draw_text(
                name,
                chip.x + (chip.w - nw) * 0.5,
                chip.y + 4.2,
                10.0,
                sel,
                if sel {
                    theme.accent_rgb
                } else {
                    theme.text_secondary
                },
                alpha,
            );
            if state.stage == IslandStage::Expanded {
                layout.hits.push(HitZone {
                    rect: chip,
                    action: HitAction::EqSelectPreset(idx),
                });
            }
        }

        // 5-Band vertical curve & faders
        let plot_y = eq_card.y + 84.0;
        let plot_h = 94.0;
        let mid_y = plot_y + plot_h * 0.5;
        canvas.fill_rrect(
            eq_card.x + 18.0,
            mid_y,
            eq_card.w - 36.0,
            1.0,
            0.0,
            with_alpha(theme.divider, alpha * 1.4),
        );

        let mut pts = [(0.0f32, 0.0f32); 5];
        let col_w = (eq_card.w - 28.0) / 5.0;
        for b in 0..5 {
            let bx = eq_card.x + 14.0 + col_w * (b as f32 + 0.5);
            let gain = state.eq_gains[b].clamp(-12.0, 12.0);
            let norm = (gain + 12.0) / 24.0;
            let ky = plot_y + (1.0 - norm) * plot_h;
            pts[b] = (bx, ky);
        }

        // Smooth curve connecting bands
        let curve_col = if state.eq_enabled {
            with_alpha(theme.accent, alpha * 0.65)
        } else {
            rgba(120, 122, 130, (140.0 * alpha) as u8)
        };
        canvas.stroke_path(pts[0], false, 2.0, curve_col, |sink| unsafe {
            for b in 0..4 {
                let (x0, y0) = pts[b];
                let (x1, y1) = pts[b + 1];
                let mx = (x0 + x1) * 0.5;
                sink.AddBezier(&windows::Win32::Graphics::Direct2D::Common::D2D1_BEZIER_SEGMENT {
                    point1: D2D_POINT_2F { x: mx, y: y0 },
                    point2: D2D_POINT_2F { x: mx, y: y1 },
                    point3: D2D_POINT_2F { x: x1, y: y1 },
                });
            }
        });

        for b in 0..5 {
            let (bx, ky) = pts[b];
            let gain = state.eq_gains[b].clamp(-12.0, 12.0);
            // Vertical track
            canvas.fill_rrect(
                bx - 1.5,
                plot_y,
                3.0,
                plot_h,
                1.5,
                with_alpha(theme.track_bg, alpha),
            );
            // Gain fill from 0 dB center
            let fy = ky.min(mid_y);
            let fh = (ky - mid_y).abs();
            if fh > 1.0 {
                canvas.fill_rrect(
                    bx - 1.5,
                    fy,
                    3.0,
                    fh,
                    1.5,
                    if state.eq_enabled {
                        with_alpha(theme.accent, alpha)
                    } else {
                        rgba(140, 142, 150, (180.0 * alpha) as u8)
                    },
                );
            }
            // Knob
            canvas.fill_circle(bx, ky, 5.2, rgba(242, 242, 246, (255.0 * alpha) as u8));
            canvas.fill_circle(
                bx,
                ky,
                2.3,
                if state.eq_enabled {
                    with_alpha(theme.accent, alpha)
                } else {
                    rgba(110, 112, 118, (255.0 * alpha) as u8)
                },
            );

            // Gain dB readout above track
            let glbl = if gain.abs() < 0.05 {
                String::from("0")
            } else if (gain.fract()).abs() < 0.05 {
                format!("{:+.0}", gain)
            } else {
                format!("{:+.1}", gain)
            };
            let gw = canvas.measure_text(&glbl, 9.2, false);
            canvas.draw_text(
                &glbl,
                bx - gw * 0.5,
                plot_y - 14.0,
                9.2,
                false,
                theme.text_muted,
                alpha,
            );

            // Frequency label below track
            let fw = canvas.measure_text(EQ_LABELS[b], 9.4, false);
            canvas.draw_text(
                EQ_LABELS[b],
                bx - fw * 0.5,
                plot_y + plot_h + 6.0,
                9.4,
                false,
                theme.text_secondary,
                alpha,
            );

            let hit_track = LogicalRect::new(bx - col_w * 0.42, plot_y - 4.0, col_w * 0.84, plot_h + 8.0);
            if state.stage == IslandStage::Expanded {
                layout.hits.push(HitZone {
                    rect: hit_track.clone(),
                    action: HitAction::EqBandSlider {
                        band: b,
                        track: LogicalRect::new(bx - 12.0, plot_y, 24.0, plot_h),
                    },
                });
                layout.wheels.push(WheelZone {
                    rect: hit_track,
                    target: WheelTarget::EqBand(b),
                });
            }
        }
    }
    cur_y += eq_h + 8.0;

    // 5. Slim Screen Brightness Quick-Slider Strip (when hardware/DDC supports brightness)
    if state.brightness.available {
        let brow = LogicalRect::new(x, cur_y, w, 30.0);
        draw_sun_icon(
            canvas,
            x + 14.0,
            cur_y + 15.0,
            6.6,
            rgba(232, 234, 240, (240.0 * alpha) as u8),
        );
        canvas.draw_text("Brightness", x + 32.0, cur_y + 7.5, 10.8, false, theme.text_secondary, alpha);

        let btrack = LogicalRect::new(x + 146.0, cur_y + 4.0, w - 196.0, 22.0);
        draw_slider_bar(
            theme,
            canvas,
            &btrack,
            state.brightness.percent as f32 / 100.0,
            false,
            is_hovered(&btrack, state.mouse_logical),
            alpha,
        );
        let bpct = format!("{}%", state.brightness.percent);
        let bpw = canvas.measure_text(&bpct, 10.4, false);
        canvas.draw_text(&bpct, x + w - 4.0 - bpw, cur_y + 8.0, 10.4, false, theme.text_secondary, alpha);

        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: btrack.clone(),
                action: HitAction::BrightnessSlider(btrack),
            });
            layout.wheels.push(WheelZone {
                rect: brow,
                target: WheelTarget::Brightness,
            });
        }
    }

    // 6. Footer: More Sound Settings & Volume Mixer
    let vm_btn = LogicalRect::new(x + w - 98.0, footer_y, 98.0, 26.0);
    let snd_btn = LogicalRect::new(vm_btn.x - 134.0, footer_y, 126.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &snd_btn,
        "More Sound Settings",
        false,
        false,
        is_hovered(&snd_btn, state.mouse_logical),
        alpha,
    );
    draw_action_button(
        theme,
        canvas,
        &vm_btn,
        "Volume Mixer",
        false,
        false,
        is_hovered(&vm_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: snd_btn,
            action: HitAction::OpenWinSoundSettings,
        });
        layout.hits.push(HitZone {
            rect: vm_btn,
            action: HitAction::OpenWinVolumeMixer,
        });
    }
}

// ============================================================================
// TAB 3: DEVICES & BLUETOOTH (CONSOLIDATED WIRELESS + WIRED/CABLE)
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_devices_bt(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    snap: &SystemAudioSnapshot,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    // 1. Bluetooth Master Radio & Add/Pair Action Bar
    let bar_h = 40.0;
    canvas.fill_rrect(x, y, w, bar_h, 9.0, with_alpha(theme.surface_subtle, alpha));
    canvas.stroke_rrect(
        x + 0.5,
        y + 0.5,
        w - 1.0,
        bar_h - 1.0,
        9.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.8),
    );

    let bt_sw = LogicalRect::new(x + 10.0, y + 10.0, 36.0, 20.0);
    if snap.bt_radio_present {
        draw_win11_switch(
            canvas,
            &bt_sw,
            switch_pos(state, "bt_radio", snap.bt_radio_on),
            snap.bt_radio_busy,
            theme.accent,
            is_hovered(&bt_sw, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: bt_sw,
                action: HitAction::ToggleBtRadio,
            });
        }
    } else {
        draw_bluetooth_icon(
            canvas,
            x + 24.0,
            y + 20.0,
            6.5,
            rgba(110, 112, 120, (200.0 * alpha) as u8),
        );
    }

    let bt_lbl = if !snap.bt_radio_present {
        "Bluetooth unavailable on this device"
    } else if snap.bt_radio_busy {
        "Updating Bluetooth..."
    } else if snap.bt_radio_on {
        "Bluetooth On"
    } else {
        "Bluetooth Off"
    };
    canvas.draw_text(
        bt_lbl,
        x + 54.0,
        y + 12.5,
        11.2,
        snap.bt_radio_on,
        if snap.bt_radio_on {
            theme.text_primary
        } else {
            theme.text_secondary
        },
        alpha,
    );

    let win_conn_btn = LogicalRect::new(x + w - 92.0, y + 7.0, 84.0, 26.0);
    let scan_btn = LogicalRect::new(win_conn_btn.x - 98.0, y + 7.0, 90.0, 26.0);

    if snap.bt_radio_present {
        let actively_scanning = state.bt_scanning && snap.bt_radio_on;
        draw_action_button(
            theme,
            canvas,
            &scan_btn,
            if actively_scanning { "Stop Scan" } else { "Pair Device" },
            actively_scanning,
            !snap.bt_radio_on,
            is_hovered(&scan_btn, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded && snap.bt_radio_on {
            layout.hits.push(HitZone {
                rect: scan_btn,
                action: HitAction::StartOrStopBtScan,
            });
        }
    }

    draw_action_button(
        theme,
        canvas,
        &win_conn_btn,
        "Win Connect",
        false,
        false,
        is_hovered(&win_conn_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: win_conn_btn,
            action: HitAction::OpenWinQuickConnect,
        });
    }

    // 2. Two Categorized Columns: Left = Bluetooth / Wireless, Right = Wired / Cable
    let col_top = y + bar_h + 12.0;
    let col_gap = 14.0;
    let col_w = (w - col_gap) * 0.5;
    let left_x = x;
    let right_x = x + col_w + col_gap;
    let col_bottom = footer_y - 8.0;

    // Vertical divider
    canvas.fill_rrect(
        x + col_w + col_gap * 0.5,
        col_top,
        1.0,
        (col_bottom - col_top).max(40.0),
        0.0,
        with_alpha(theme.divider, alpha),
    );

    // --- LEFT COLUMN: Bluetooth / Wireless ---
    canvas.draw_text("Bluetooth / Wireless", left_x + 2.0, col_top, 10.6, true, theme.text_secondary, alpha);
    let mut ly = col_top + 22.0;

    if !snap.bt_radio_present {
        canvas.draw_text(
            "Bluetooth hardware not detected.",
            left_x + 2.0,
            ly + 6.0,
            10.4,
            false,
            theme.text_muted,
            alpha,
        );
    } else if !snap.bt_radio_on {
        canvas.draw_text(
            "Turn on Bluetooth above to view or pair wireless devices.",
            left_x + 2.0,
            ly + 6.0,
            10.2,
            false,
            theme.text_muted,
            alpha,
        );
    } else {
        let mut any_left = false;

        // Nearby discovered devices while scanning
        if state.bt_scanning && !state.discovered_bt.is_empty() {
            for dev in state.discovered_bt.iter().take(2) {
                if ly + 40.0 > col_bottom {
                    break;
                }
                any_left = true;
                let card = LogicalRect::new(left_x, ly, col_w, 38.0);
                canvas.fill_rrect(card.x, card.y, card.w, card.h, 8.0, with_alpha(theme.surface_selected, alpha));
                draw_bluetooth_icon(canvas, card.x + 15.0, card.y + 19.0, 5.8, with_alpha(theme.accent, alpha));
                canvas.draw_text(&truncate_text(&dev.name, 18), card.x + 28.0, card.y + 5.5, 10.6, true, theme.text_primary, alpha);
                canvas.draw_text("Nearby · Ready to pair", card.x + 28.0, card.y + 21.0, 9.2, false, theme.text_muted, alpha);

                let pair_btn = LogicalRect::new(card.x + card.w - 58.0, card.y + 7.0, 52.0, 24.0);
                draw_action_button(
                    theme,
                    canvas,
                    &pair_btn,
                    if dev.pairing { "..." } else { "Pair" },
                    true,
                    dev.pairing,
                    is_hovered(&pair_btn, state.mouse_logical),
                    alpha,
                );
                if state.stage == IslandStage::Expanded && !dev.pairing {
                    layout.hits.push(HitZone {
                        rect: pair_btn,
                        action: HitAction::PairNewBtDevice(dev.id.clone()),
                    });
                }
                ly += 42.0;
            }
        }

        // Paired Bluetooth Audio Devices (1-click connect/disconnect)
        for bt in &snap.bluetooth_devices {
            if ly + 42.0 > col_bottom {
                break;
            }
            any_left = true;
            let card = LogicalRect::new(left_x, ly, col_w, 40.0);
            let conn = bt.state == BtConnectionState::Connected;
            let busy = matches!(bt.state, BtConnectionState::Connecting | BtConnectionState::Disconnecting);
            canvas.fill_rrect(
                card.x,
                card.y,
                card.w,
                card.h,
                8.0,
                with_alpha(if conn { theme.surface_selected } else { theme.surface_subtle }, alpha),
            );
            draw_bluetooth_icon(
                canvas,
                card.x + 15.0,
                card.y + 20.0,
                6.0,
                if conn {
                    with_alpha(theme.accent, alpha)
                } else {
                    rgba(170, 172, 180, (220.0 * alpha) as u8)
                },
            );
            canvas.draw_text(
                &truncate_text(&bt.name, 19),
                card.x + 28.0,
                card.y + 6.0,
                10.8,
                conn,
                theme.text_primary,
                alpha,
            );
            let sub = match bt.state {
                BtConnectionState::Connected => match bt.battery {
                    Some(b) => format!("Connected · {}% bat", b),
                    None => String::from("Connected · Audio"),
                },
                BtConnectionState::Connecting => String::from("Connecting..."),
                BtConnectionState::Disconnecting => String::from("Disconnecting..."),
                BtConnectionState::Disconnected => String::from("Paired · Disconnected"),
            };
            canvas.draw_text(
                &sub,
                card.x + 28.0,
                card.y + 22.0,
                9.4,
                false,
                if conn { theme.success_rgb } else { theme.text_muted },
                alpha,
            );

            let sw = LogicalRect::new(card.x + card.w - 44.0, card.y + 10.0, 36.0, 20.0);
            let sw_key = format!("bt:{}", bt.container_id);
            draw_win11_switch(
                canvas,
                &sw,
                switch_pos(state, &sw_key, conn),
                busy,
                theme.accent,
                is_hovered(&sw, state.mouse_logical),
                alpha,
            );
            if state.stage == IslandStage::Expanded && !busy {
                layout.hits.push(HitZone {
                    rect: card,
                    action: HitAction::ToggleBluetooth(bt.container_id.clone()),
                });
            }
            ly += 44.0;
        }

        // Paired Bluetooth Peripherals (Mice, Keyboards, Wearables)
        for p in &snap.bluetooth_peripherals {
            if ly + 38.0 > col_bottom {
                break;
            }
            any_left = true;
            let card = LogicalRect::new(left_x, ly, col_w, 36.0);
            canvas.fill_rrect(card.x, card.y, card.w, card.h, 8.0, with_alpha(theme.surface_subtle, alpha * 0.85));
            draw_peripheral_icon(
                canvas,
                p.kind,
                card.x + 15.0,
                card.y + 18.0,
                5.8,
                if p.connected {
                    with_alpha(theme.accent, alpha)
                } else {
                    rgba(162, 164, 172, (210.0 * alpha) as u8)
                },
            );
            canvas.draw_text(&truncate_text(&p.name, 22), card.x + 28.0, card.y + 5.0, 10.6, false, theme.text_primary, alpha);
            let psub = match (p.connected, p.battery) {
                (true, Some(b)) => format!("Bluetooth · Connected · {}%", b),
                (true, None) => String::from("Bluetooth · Connected"),
                (false, _) => String::from("Bluetooth · Paired"),
            };
            canvas.draw_text(&psub, card.x + 28.0, card.y + 19.5, 9.2, false, theme.text_muted, alpha);
            ly += 40.0;
        }

        if !any_left {
            canvas.draw_text(
                if state.bt_scanning {
                    "Scanning for nearby Bluetooth devices..."
                } else {
                    "No paired Bluetooth devices found."
                },
                left_x + 2.0,
                ly + 6.0,
                10.2,
                false,
                theme.text_muted,
                alpha,
            );
        }
    }

    // --- RIGHT COLUMN: Wired / Cable (Audio Outputs, Mics, External USB Peripherals) ---
    canvas.draw_text("Wired / Cable & Audio", right_x + 2.0, col_top, 10.6, true, theme.text_secondary, alpha);
    let mut ry = col_top + 22.0;

    // Active Audio Outputs (1-click set default)
    for out in &snap.outputs {
        if ry + 42.0 > col_bottom {
            break;
        }
        let card = LogicalRect::new(right_x, ry, col_w, 40.0);
        let hov = is_hovered(&card, state.mouse_logical);
        if out.is_default || hov {
            canvas.fill_rrect(
                card.x,
                card.y,
                card.w,
                card.h,
                8.0,
                with_alpha(
                    if out.is_default {
                        theme.surface_selected
                    } else {
                        theme.surface_hover
                    },
                    alpha,
                ),
            );
        } else {
            canvas.fill_rrect(card.x, card.y, card.w, card.h, 8.0, with_alpha(theme.surface_subtle, alpha * 0.75));
        }
        if out.is_default {
            canvas.fill_rrect(card.x + 4.0, card.y + 10.0, 2.8, 20.0, 1.4, with_alpha(theme.accent, alpha));
        }
        draw_device_kind_icon(
            canvas,
            out.kind,
            card.x + 19.0,
            card.y + 20.0,
            5.8,
            0.8,
            false,
            if out.is_default {
                with_alpha(theme.accent, alpha)
            } else {
                rgba(195, 197, 205, (230.0 * alpha) as u8)
            },
            with_alpha(theme.danger, alpha),
        );
        canvas.draw_text(&truncate_text(&out.name, 24), card.x + 33.0, card.y + 6.0, 10.8, out.is_default, theme.text_primary, alpha);
        let sub = if out.adapter.is_empty() {
            if out.is_default { "Active Output" } else { "Audio Output" }.to_string()
        } else {
            truncate_text(&out.adapter, 28)
        };
        canvas.draw_text(&sub, card.x + 33.0, card.y + 21.5, 9.2, false, theme.text_muted, alpha);
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: card,
                action: HitAction::SelectOutput(out.id.clone()),
            });
        }
        ry += 44.0;
    }

    // Active Microphone Inputs (compact rows if room)
    for inp in snap.inputs.iter().take(2) {
        if ry + 38.0 > col_bottom {
            break;
        }
        let card = LogicalRect::new(right_x, ry, col_w, 36.0);
        let hov = is_hovered(&card, state.mouse_logical);
        if inp.is_default || hov {
            canvas.fill_rrect(
                card.x,
                card.y,
                card.w,
                card.h,
                8.0,
                with_alpha(if inp.is_default { theme.surface_selected } else { theme.surface_hover }, alpha),
            );
        }
        if inp.is_default {
            canvas.fill_rrect(card.x + 4.0, card.y + 9.0, 2.8, 18.0, 1.4, with_alpha(theme.accent, alpha));
        }
        draw_mic_icon(
            canvas,
            card.x + 19.0,
            card.y + 18.0,
            5.4,
            false,
            if inp.is_default { with_alpha(theme.accent, alpha) } else { rgba(185, 187, 195, (220.0 * alpha) as u8) },
            with_alpha(theme.danger, alpha),
        );
        canvas.draw_text(&truncate_text(&inp.name, 24), card.x + 33.0, card.y + 5.0, 10.4, inp.is_default, theme.text_primary, alpha);
        canvas.draw_text(&truncate_text(&inp.adapter, 28), card.x + 33.0, card.y + 19.5, 9.0, false, theme.text_muted, alpha);
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: card,
                action: HitAction::SelectInput(inp.id.clone()),
            });
        }
        ry += 40.0;
    }

    // External Wired USB Peripherals (real filtered HID USB devices)
    for wp in &snap.wired_peripherals {
        if ry + 38.0 > col_bottom {
            break;
        }
        let card = LogicalRect::new(right_x, ry, col_w, 36.0);
        canvas.fill_rrect(card.x, card.y, card.w, card.h, 8.0, with_alpha(theme.surface_subtle, alpha * 0.7));
        draw_wired_peripheral_icon(
            canvas,
            wp.kind,
            card.x + 17.0,
            card.y + 18.0,
            5.6,
            rgba(195, 197, 205, (230.0 * alpha) as u8),
        );
        canvas.draw_text(&truncate_text(&wp.name, 24), card.x + 33.0, card.y + 5.0, 10.4, false, theme.text_primary, alpha);
        canvas.draw_text(&truncate_text(&wp.detail, 28), card.x + 33.0, card.y + 19.5, 9.0, false, theme.text_muted, alpha);
        ry += 40.0;
    }

    // Footer: More Device Settings
    let dev_btn = LogicalRect::new(x + w - 134.0, footer_y, 134.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &dev_btn,
        "More Device Settings",
        false,
        false,
        is_hovered(&dev_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: dev_btn,
            action: HitAction::OpenWinDeviceSettings,
        });
    }
}

// ============================================================================
// TAB 4: HOTSPOT (STATUS + CREDENTIALS + REAL CONNECTED CLIENTS)
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_hotspot(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let hs = state.hotspot;

    // 1. Hotspot Status & Toggle Card
    let card_h = 60.0;
    canvas.fill_rrect(x, y, w, card_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    canvas.stroke_rrect(
        x + 0.5,
        y + 0.5,
        w - 1.0,
        card_h - 1.0,
        10.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.8),
    );

    draw_hotspot_icon(
        canvas,
        x + 24.0,
        y + card_h * 0.5,
        8.2,
        if hs.is_on {
            with_alpha(theme.accent, alpha)
        } else {
            rgba(160, 162, 170, (220.0 * alpha) as u8)
        },
    );

    canvas.draw_text("Mobile Hotspot", x + 46.0, y + 12.0, 12.0, true, theme.text_primary, alpha);
    let sub = if !hs.available {
        match hs.availability {
            HotspotAvailability::Unsupported => String::from("Mobile Hotspot is not supported by this device"),
            _ => String::from("Connect to an internet network to share Hotspot"),
        }
    } else if hs.busy {
        String::from("Updating hotspot state...")
    } else if hs.is_on {
        format!("On  ·  {}/{} devices connected", hs.client_count, hs.max_clients)
    } else {
        String::from("Off  ·  Ready to share internet connection")
    };
    canvas.draw_text(
        &sub,
        x + 46.0,
        y + 32.0,
        10.4,
        false,
        if hs.is_on { theme.success_rgb } else { theme.text_secondary },
        alpha,
    );

    let sw = LogicalRect::new(x + w - 48.0, y + (card_h - 20.0) * 0.5, 36.0, 20.0);
    if hs.available {
        draw_win11_switch(
            canvas,
            &sw,
            switch_pos(state, "hotspot_on", hs.is_on),
            hs.busy,
            theme.accent,
            is_hovered(&sw, state.mouse_logical),
            alpha,
        );
        if state.stage == IslandStage::Expanded && !hs.busy {
            layout.hits.push(HitZone {
                rect: sw,
                action: HitAction::ToggleHotspot,
            });
        }
    }

    let mut cur_y = y + card_h + 10.0;

    if hs.available {
        // 2. SSID & Password Config Card
        let cfg_h = 116.0;
        canvas.fill_rrect(x, cur_y, w, cfg_h, 10.0, with_alpha(theme.surface_subtle, alpha));
        let field_gap = 12.0;
        let fw = (w - 24.0 - field_gap) * 0.5;
        let ssid_x = x + 12.0;
        let pass_x = ssid_x + fw + field_gap;

        canvas.draw_text("Network name (SSID)", ssid_x, cur_y + 10.0, 10.0, false, theme.text_secondary, alpha);
        canvas.draw_text("Password (min 8 chars)", pass_x, cur_y + 10.0, 10.0, false, theme.text_secondary, alpha);

        let ssid_rect = LogicalRect::new(ssid_x, cur_y + 28.0, fw, 30.0);
        let pass_rect = LogicalRect::new(pass_x, cur_y + 28.0, fw, 30.0);

        draw_text_input_box(
            theme,
            canvas,
            &ssid_rect,
            state.hotspot_ssid_input,
            "Hotspot name",
            false,
            state.text_focus == TextFieldFocus::HotspotSsid,
            state.caret_visible,
            alpha,
        );
        draw_text_input_box(
            theme,
            canvas,
            &pass_rect,
            state.hotspot_pass_input,
            "Password",
            !state.hotspot_show_pass,
            state.text_focus == TextFieldFocus::HotspotPass,
            state.caret_visible,
            alpha,
        );

        let eye_btn = LogicalRect::new(pass_rect.x + pass_rect.w - 28.0, pass_rect.y + 4.0, 24.0, 22.0);
        draw_eye_icon(
            canvas,
            eye_btn.x + eye_btn.w * 0.5,
            eye_btn.y + eye_btn.h * 0.5,
            5.4,
            state.hotspot_show_pass,
            rgba(190, 192, 200, (235.0 * alpha) as u8),
        );

        let note = hs
            .status_note
            .as_deref()
            .unwrap_or("Click to edit · Enter to save · Ctrl+V paste");
        canvas.draw_text(
            &truncate_text(note, 52),
            ssid_x,
            cur_y + 82.0,
            9.8,
            false,
            if hs.status_note.is_some() {
                theme.accent_rgb
            } else {
                theme.text_muted
            },
            alpha,
        );

        let apply_btn = LogicalRect::new(x + w - 92.0, cur_y + 74.0, 80.0, 28.0);
        draw_action_button(
            theme,
            canvas,
            &apply_btn,
            if hs.busy { "Saving..." } else { "Apply" },
            true,
            hs.busy,
            is_hovered(&apply_btn, state.mouse_logical),
            alpha,
        );

        if state.stage == IslandStage::Expanded {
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
            if !hs.busy {
                layout.hits.push(HitZone {
                    rect: apply_btn,
                    action: HitAction::ApplyHotspotConfig,
                });
            }
        }
        cur_y += cfg_h + 10.0;

        // 3. Connected Clients Card (real WinRT GetTetheringClients() data)
        let cli_h = (footer_y - 10.0 - cur_y).max(42.0);
        canvas.fill_rrect(x, cur_y, w, cli_h, 10.0, with_alpha(theme.surface_subtle, alpha * 0.85));
        canvas.draw_text(
            &format!("Connected devices ({}/{})", hs.client_count, hs.max_clients),
            x + 12.0,
            cur_y + 9.0,
            10.2,
            true,
            theme.text_secondary,
            alpha,
        );

        if !hs.is_on {
            canvas.draw_text(
                "Turn on Mobile Hotspot to view connected devices.",
                x + 12.0,
                cur_y + 27.0,
                10.0,
                false,
                theme.text_muted,
                alpha,
            );
        } else if hs.clients.is_empty() {
            canvas.draw_text(
                "No devices connected yet.",
                x + 12.0,
                cur_y + 27.0,
                10.0,
                false,
                theme.text_muted,
                alpha,
            );
        } else {
            let mut cy = cur_y + 30.0;
            for c in hs.clients.iter().take(3) {
                if cy + 26.0 > cur_y + cli_h {
                    break;
                }
                canvas.fill_circle(x + 18.0, cy + 8.0, 3.0, with_alpha(theme.success, alpha));
                canvas.draw_text(
                    &truncate_text(&c.display_name, 26),
                    x + 28.0,
                    cy + 1.0,
                    10.6,
                    true,
                    theme.text_primary,
                    alpha,
                );
                let meta = match &c.ip_address {
                    Some(ip) if *ip != c.display_name => format!("{} · {}", ip, c.mac_address),
                    _ => c.mac_address.clone(),
                };
                let mw = canvas.measure_text(&meta, 9.6, false);
                canvas.draw_text(
                    &meta,
                    x + w - 12.0 - mw,
                    cy + 2.0,
                    9.6,
                    false,
                    theme.text_muted,
                    alpha,
                );
                cy += 27.0;
            }
        }
    } else {
        draw_info_banner(
            theme,
            canvas,
            x,
            cur_y,
            w,
            56.0,
            hs.status_note
                .as_deref()
                .unwrap_or("Mobile Hotspot is unavailable right now."),
            "Ensure you have an active internet connection and supported wireless adapter.",
            alpha,
        );
    }

    // Footer: More Hotspot Settings
    let more_btn = LogicalRect::new(x + w - 144.0, footer_y, 144.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &more_btn,
        "More Hotspot Settings",
        false,
        false,
        is_hovered(&more_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: more_btn,
            action: HitAction::OpenWinHotspotSettings,
        });
    }
}

// ============================================================================
// TAB 5: TIME & CALENDAR
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_calendar(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let body_h = (footer_y - 10.0 - y).max(220.0);
    let left_w = 166.0;
    let right_x = x + left_w + 16.0;
    let right_w = (w - left_w - 16.0).max(200.0);

    // Left Clock & Full Regional Date Card
    canvas.fill_rrect(x, y, left_w, body_h, 11.0, with_alpha(theme.surface_subtle, alpha));
    canvas.stroke_rrect(
        x + 0.5,
        y + 0.5,
        left_w - 1.0,
        body_h - 1.0,
        11.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.75),
    );

    let time_long = state.clock.regional_time_long();
    let time_sz = if time_long.len() > 8 { 20.0 } else { 24.5 };
    canvas.draw_text(&time_long, x + 14.0, y + 22.0, time_sz, true, theme.text_primary, alpha);
    canvas.draw_text(
        state.clock.weekday_name(),
        x + 14.0,
        y + 58.0,
        13.0,
        true,
        theme.accent_rgb,
        alpha,
    );
    canvas.draw_text(
        &truncate_text(&state.clock.full_date(), 22),
        x + 14.0,
        y + 80.0,
        11.2,
        false,
        theme.text_secondary,
        alpha,
    );

    canvas.fill_rrect(x + 14.0, y + 112.0, left_w - 28.0, 1.0, 0.0, with_alpha(theme.divider, alpha));

    canvas.draw_text(
        "Windows regional clock",
        x + 14.0,
        y + 124.0,
        9.8,
        false,
        theme.text_muted,
        alpha,
    );
    canvas.draw_text(
        &state.clock.regional_notch_date(),
        x + 14.0,
        y + 142.0,
        10.4,
        false,
        theme.text_secondary,
        alpha,
    );

    let today_btn = LogicalRect::new(x + 14.0, y + body_h - 40.0, left_w - 28.0, 28.0);
    draw_action_button(
        theme,
        canvas,
        &today_btn,
        "Today",
        false,
        false,
        is_hovered(&today_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: today_btn,
            action: HitAction::CalendarJumpToday,
        });
    }

    // Right Interactive Month Calendar
    let header_title = format!("{} {}", month_name(state.cal_view_month), state.cal_view_year);
    canvas.draw_text(&header_title, right_x + 4.0, y + 6.0, 13.5, true, theme.text_primary, alpha);

    let next_btn = LogicalRect::new(right_x + right_w - 26.0, y + 2.0, 26.0, 24.0);
    let prev_btn = LogicalRect::new(next_btn.x - 30.0, y + 2.0, 26.0, 24.0);

    for (btn, is_right, act) in [
        (&prev_btn, false, HitAction::CalendarPrevMonth),
        (&next_btn, true, HitAction::CalendarNextMonth),
    ] {
        if is_hovered(btn, state.mouse_logical) {
            canvas.fill_rrect(btn.x, btn.y, btn.w, btn.h, 6.0, with_alpha(theme.surface_hover, alpha));
        }
        draw_chevron_icon(
            canvas,
            btn.x + btn.w * 0.5,
            btn.y + btn.h * 0.5,
            5.2,
            is_right,
            rgba(218, 220, 226, (240.0 * alpha) as u8),
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: btn.clone(),
                action: act,
            });
        }
    }

    let weekdays = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];
    let cell_w = right_w / 7.0;
    let wk_y = y + 36.0;
    for (c, wd) in weekdays.iter().enumerate() {
        let wdw = canvas.measure_text(wd, 10.2, true);
        canvas.draw_text(
            wd,
            right_x + c as f32 * cell_w + (cell_w - wdw) * 0.5,
            wk_y,
            10.2,
            true,
            theme.text_muted,
            alpha,
        );
    }

    let first_col = first_weekday_sun0(state.cal_view_year, state.cal_view_month);
    let dim = days_in_month(state.cal_view_year, state.cal_view_month);
    let (py, pm) = prev_month(state.cal_view_year, state.cal_view_month);
    let prev_dim = days_in_month(py, pm);

    let grid_y = wk_y + 22.0;
    let cell_h = ((body_h - (grid_y - y)) / 6.0).clamp(24.0, 32.0);
    for idx in 0..42usize {
        let row = idx / 7;
        let col = idx % 7;
        let cx = right_x + col as f32 * cell_w + cell_w * 0.5;
        let cy = grid_y + row as f32 * cell_h + cell_h * 0.5;

        let (day_num, in_month, is_today) = if idx < first_col {
            (prev_dim - (first_col - 1 - idx) as u32, false, false)
        } else if idx < first_col + dim as usize {
            let d = (idx - first_col + 1) as u32;
            let today = state.cal_view_year == state.clock.year
                && state.cal_view_month == state.clock.month
                && d == state.clock.day;
            (d, true, today)
        } else {
            ((idx - first_col - dim as usize + 1) as u32, false, false)
        };

        if is_today {
            canvas.fill_circle(cx, cy, 12.5, with_alpha(theme.accent, alpha));
        }
        let ds = day_num.to_string();
        let dsw = canvas.measure_text(&ds, 10.8, is_today);
        canvas.draw_text(
            &ds,
            cx - dsw * 0.5,
            cy - 7.3,
            10.8,
            is_today,
            if is_today {
                (18, 18, 20)
            } else if in_month {
                theme.text_primary
            } else {
                (82, 84, 92)
            },
            alpha,
        );
    }

    // Footer: More Time & Date Settings
    let time_btn = LogicalRect::new(x + w - 166.0, footer_y, 166.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &time_btn,
        "More Time & Date Settings",
        false,
        false,
        is_hovered(&time_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: time_btn,
            action: HitAction::OpenWinTimeSettings,
        });
    }
}

// ============================================================================
// TAB 6: BATTERY & POWER (+ GENUINE ENERGY SAVER + SCREEN BRIGHTNESS + POWER MODE)
// ============================================================================
#[allow(clippy::too_many_arguments)]
fn render_tab_battery_power(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    state: &RenderState,
    x: f32,
    y: f32,
    w: f32,
    footer_y: f32,
    alpha: f32,
    layout: &mut FrameLayout,
) {
    let bat = state.battery;
    let mut cur_y = y;

    // 1. Battery Hardware Status Card (gracefully adapts on battery-less desktop PCs!)
    let info_h = if !bat.has_battery {
        50.0
    } else if bat.health_percent().is_some() {
        84.0
    } else {
        64.0
    };
    canvas.fill_rrect(x, cur_y, w, info_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    canvas.stroke_rrect(
        x + 0.5,
        cur_y + 0.5,
        w - 1.0,
        info_h - 1.0,
        10.0,
        1.0,
        with_alpha(theme.border_inner, alpha * 0.8),
    );

    if bat.has_battery {
        draw_battery_icon(
            canvas,
            x + 28.0,
            cur_y + 32.0,
            9.2,
            bat.percent,
            bat.charging,
            bat.saver_on,
            rgba(225, 227, 232, (245.0 * alpha) as u8),
            with_alpha(theme.accent, alpha),
        );
        canvas.draw_text(
            &format!("Battery  {}%", bat.percent),
            x + 56.0,
            cur_y + 12.0,
            13.2,
            true,
            theme.text_primary,
            alpha,
        );
        canvas.draw_text(
            &bat.status_line(),
            x + 56.0,
            cur_y + 34.0,
            10.6,
            false,
            if bat.charging || bat.saver_on {
                theme.success_rgb
            } else {
                theme.text_secondary
            },
            alpha,
        );

        if let Some(health) = bat.health_percent() {
            let mut hline = format!("Battery Health: {}%", health);
            if let (Some(f), Some(d)) = (bat.full_charged_capacity_mwh, bat.designed_capacity_mwh) {
                hline.push_str(&format!(
                    "  ·  {:.1} / {:.1} Wh",
                    f as f64 / 1000.0,
                    d as f64 / 1000.0
                ));
            }
            if let Some(c) = bat.cycle_count {
                hline.push_str(&format!("  ·  {} cycles", c));
            }
            canvas.draw_text(&hline, x + 56.0, cur_y + 56.0, 9.8, false, theme.text_muted, alpha);
        }
    } else {
        canvas.draw_text("Desktop AC Power", x + 14.0, cur_y + 9.0, 12.0, true, theme.text_primary, alpha);
        canvas.draw_text(
            "No battery hardware detected on this PC.",
            x + 14.0,
            cur_y + 28.0,
            10.2,
            false,
            theme.text_muted,
            alpha,
        );
    }
    cur_y += info_h + 8.0;

    // 2. Genuine Windows Battery Saver / Energy Saver Card (Strictly verified against OS SystemStatusFlag!)
    let saver_h = if bat.saver_note.is_some() { 76.0 } else { 54.0 };
    canvas.fill_rrect(x, cur_y, w, saver_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    canvas.draw_text(
        bat.saver_label(),
        x + 14.0,
        cur_y + 10.0,
        11.6,
        true,
        theme.text_primary,
        alpha,
    );
    canvas.draw_text(
        if bat.saver_on {
            "Currently ON (reported by Windows)"
        } else {
            "Currently OFF (reported by Windows)"
        },
        x + 14.0,
        cur_y + 29.0,
        10.2,
        false,
        if bat.saver_on {
            theme.success_rgb
        } else {
            theme.text_secondary
        },
        alpha,
    );
    if let Some(ref note) = bat.saver_note {
        canvas.draw_text(
            &truncate_text(note, 62),
            x + 14.0,
            cur_y + 52.0,
            9.6,
            false,
            theme.warning_rgb,
            alpha,
        );
    }

    let saver_sw = LogicalRect::new(x + w - 48.0, cur_y + 17.0, 36.0, 20.0);
    draw_win11_switch(
        canvas,
        &saver_sw,
        switch_pos(state, "battery_saver", bat.saver_on),
        false,
        theme.accent,
        is_hovered(&saver_sw, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: saver_sw,
            action: HitAction::ToggleBatterySaver,
        });
    }
    cur_y += saver_h + 8.0;

    // 3. Screen Brightness Card (Windows 10 & Windows 11 — LCD or External DDC/CI)
    let br = state.brightness;
    let br_h = if br.available { 56.0 } else { 36.0 };
    canvas.fill_rrect(x, cur_y, w, br_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    if br.available {
        let br_row = LogicalRect::new(x, cur_y, w, br_h);
        draw_sun_icon(
            canvas,
            x + 22.0,
            cur_y + br_h * 0.5,
            7.2,
            rgba(232, 234, 240, (245.0 * alpha) as u8),
        );
        canvas.draw_text("Screen Brightness", x + 42.0, cur_y + 8.0, 11.0, true, theme.text_primary, alpha);
        canvas.draw_text(br.backend.label(), x + 42.0, cur_y + 24.0, 9.4, false, theme.text_muted, alpha);

        let btrack = LogicalRect::new(x + 168.0, cur_y + 17.0, w - 224.0, 22.0);
        draw_slider_bar(
            theme,
            canvas,
            &btrack,
            br.percent as f32 / 100.0,
            false,
            is_hovered(&btrack, state.mouse_logical),
            alpha,
        );
        let bpct = format!("{}%", br.percent);
        let bpw = canvas.measure_text(&bpct, 10.6, true);
        canvas.draw_text(&bpct, x + w - 12.0 - bpw, cur_y + 20.5, 10.6, true, theme.text_primary, alpha);

        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: btrack.clone(),
                action: HitAction::BrightnessSlider(btrack),
            });
            layout.wheels.push(WheelZone {
                rect: br_row,
                target: WheelTarget::Brightness,
            });
        }
    } else {
        canvas.draw_text(
            "Screen brightness control unavailable for this display",
            x + 14.0,
            cur_y + 10.5,
            10.2,
            false,
            theme.text_muted,
            alpha,
        );
    }
    cur_y += br_h + 8.0;

    // 4. Separate Windows Power Mode Card (Explicitly distinct from Energy/Battery Saver!)
    let pm_h = 66.0;
    canvas.fill_rrect(x, cur_y, w, pm_h, 10.0, with_alpha(theme.surface_subtle, alpha));
    canvas.draw_text(
        "Windows Power Mode  (Performance Profile)",
        x + 12.0,
        cur_y + 8.0,
        10.0,
        false,
        theme.text_secondary,
        alpha,
    );

    let seg_y = cur_y + 28.0;
    let seg_gap = 6.0;
    let seg_w = (w - 24.0 - seg_gap * 2.0) / 3.0;
    let modes = [
        (PowerMode::Efficiency, "Efficiency"),
        (PowerMode::Balanced, "Balanced"),
        (PowerMode::Performance, "Performance"),
    ];
    for (i, (mode, label)) in modes.iter().enumerate() {
        let sx = x + 12.0 + (i as f32) * (seg_w + seg_gap);
        let seg = LogicalRect::new(sx, seg_y, seg_w, 28.0);
        let active = bat.power_mode == *mode;
        let hov = is_hovered(&seg, state.mouse_logical);
        canvas.fill_rrect(
            seg.x,
            seg.y,
            seg.w,
            seg.h,
            7.0,
            with_alpha(
                if active {
                    theme.surface_selected
                } else if hov {
                    theme.surface_hover
                } else {
                    rgba(24, 24, 27, 240)
                },
                alpha,
            ),
        );
        if active {
            canvas.stroke_rrect(
                seg.x + 0.5,
                seg.y + 0.5,
                seg.w - 1.0,
                seg.h - 1.0,
                7.0,
                1.0,
                with_alpha(theme.accent, alpha * 0.85),
            );
        }
        let lw = canvas.measure_text(label, 10.6, active);
        canvas.draw_text(
            label,
            seg.x + (seg.w - lw) * 0.5,
            seg.y + 6.8,
            10.6,
            active,
            if active { theme.accent_rgb } else { theme.text_secondary },
            alpha,
        );
        if state.stage == IslandStage::Expanded {
            layout.hits.push(HitZone {
                rect: seg,
                action: HitAction::SelectPowerMode(*mode),
            });
        }
    }

    // Footer: More Battery Settings
    let bat_btn = LogicalRect::new(x + w - 138.0, footer_y, 138.0, 26.0);
    draw_action_button(
        theme,
        canvas,
        &bat_btn,
        "More Battery Settings",
        false,
        false,
        is_hovered(&bat_btn, state.mouse_logical),
        alpha,
    );
    if state.stage == IslandStage::Expanded {
        layout.hits.push(HitZone {
            rect: bat_btn,
            action: HitAction::OpenWinBatterySettings,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_info_banner(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    title: &str,
    subtitle: &str,
    alpha: f32,
) {
    canvas.fill_rrect(x, y, w, h, 9.0, with_alpha(theme.surface_subtle, alpha * 0.85));
    canvas.draw_text(title, x + 14.0, y + 11.0, 11.0, true, theme.text_primary, alpha);
    canvas.draw_text(subtitle, x + 14.0, y + 30.0, 10.0, false, theme.text_muted, alpha);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_input_box(
    theme: &FluentTheme,
    canvas: &mut PaintCanvas,
    rect: &LogicalRect,
    value: &str,
    placeholder: &str,
    masked: bool,
    focused: bool,
    caret_visible: bool,
    alpha: f32,
) {
    canvas.fill_rrect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        7.0,
        rgba(18, 18, 20, (248.0 * alpha) as u8),
    );
    canvas.stroke_rrect(
        rect.x + 0.5,
        rect.y + 0.5,
        rect.w - 1.0,
        rect.h - 1.0,
        7.0,
        if focused { 1.3 } else { 1.0 },
        if focused {
            with_alpha(theme.accent, alpha)
        } else {
            with_alpha(theme.border_inner, alpha)
        },
    );

    let max_chars = ((rect.w - 36.0) / 6.5).max(8.0) as usize;
    let display = if value.is_empty() {
        String::new()
    } else if masked {
        "•".repeat(value.chars().count().min(max_chars))
    } else {
        let chars: Vec<char> = value.chars().collect();
        if chars.len() > max_chars {
            chars[chars.len() - max_chars..].iter().collect()
        } else {
            value.to_string()
        }
    };

    if display.is_empty() && !focused {
        canvas.draw_text(
            placeholder,
            rect.x + 9.0,
            rect.y + 7.5,
            10.8,
            false,
            theme.text_muted,
            alpha,
        );
    } else {
        canvas.draw_text(
            &display,
            rect.x + 9.0,
            rect.y + 7.5,
            11.0,
            false,
            theme.text_primary,
            alpha,
        );
        if focused && caret_visible {
            let tw = canvas.measure_text(&display, 11.0, false);
            let cx = (rect.x + 10.0 + tw).min(rect.x + rect.w - 30.0);
            canvas.fill_rrect(cx, rect.y + 6.5, 1.3, rect.h - 13.0, 0.5, with_alpha(theme.accent, alpha));
        }
    }
}

fn truncate_text(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        String::from("…")
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}
