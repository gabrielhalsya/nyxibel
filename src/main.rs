#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod core;
mod installer;
mod ui;

use std::collections::HashMap;
use std::path::PathBuf;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, MessageBoxW, PostMessageW, ASFW_ANY, MB_ICONINFORMATION,
    MB_OK,
};

use crate::core::audio::AudioController;
use crate::core::brightness::query_brightness_snapshot;
use crate::core::equalizer::{run_eq_self_test, run_eq_tone_child, EQ_PRESET_GAINS};
use crate::core::system::{
    query_battery_snapshot, query_hotspot_snapshot_worker, BatterySnapshot, LocalClock,
};
use crate::core::wifi::query_wifi_snapshot_worker;
use crate::core::{AppAudioSession, DiscoveredBtDevice};
use crate::ui::renderer::{IslandRenderer, RenderState};
use crate::ui::window::{run_app, WINDOW_CLASS_NAME, WM_TOGGLE_FROM_SECOND_INSTANCE};
use crate::ui::{ActiveTab, IslandStage, TextFieldFocus};

#[used]
static NYXIBEL_VERSION_MARKER: &[u8] =
    concat!("NYXIBEL_VER=", env!("CARGO_PKG_VERSION"), "\0").as_bytes();

fn main() {
    std::hint::black_box(NYXIBEL_VERSION_MARKER);
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--eq-tone-child") {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        run_eq_tone_child();
        unsafe { CoUninitialize() };
        return;
    }

    if args.iter().any(|a| a == "--finish-uninstall") {
        installer::finish_deferred_uninstall();
        return;
    }

    let is_cli_mode = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--install"
                | "--uninstall"
                | "--dump-state"
                | "--test-eq"
                | "--preview-png"
                | "--help"
                | "-h"
        )
    });

    let mut has_console = false;
    if is_cli_mode {
        unsafe {
            has_console = AttachConsole(ATTACH_PARENT_PROCESS).is_ok();
        }
    }

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        unsafe { CoUninitialize() };
        return;
    }

    if args.iter().any(|a| a == "--install") {
        let launch_after = !args.iter().any(|a| a == "--no-launch");
        if let Err(e) = installer::install_user_level(launch_after) {
            eprintln!("[Nyxibel Error] {}", e);
            unsafe { CoUninitialize() };
            std::process::exit(1);
        }
        unsafe { CoUninitialize() };
        return;
    }

    if args.iter().any(|a| a == "--uninstall") {
        if let Err(e) = installer::uninstall_user_level() {
            eprintln!("[Nyxibel Error] {}", e);
            unsafe { CoUninitialize() };
            std::process::exit(1);
        }
        if !has_console {
            unsafe {
                MessageBoxW(
                    None,
                    w!("Nyxibel has been uninstalled cleanly."),
                    w!("Nyxibel Uninstalled"),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        unsafe { CoUninitialize() };
        return;
    }

    if args.iter().any(|a| a == "--dump-state") {
        dump_system_state();
        unsafe { CoUninitialize() };
        return;
    }

    if args.iter().any(|a| a == "--test-eq") {
        run_eq_self_test();
        unsafe { CoUninitialize() };
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--preview-png") {
        if let Some(dir) = args.get(pos + 1) {
            generate_preview_pngs(PathBuf::from(dir));
        }
        unsafe { CoUninitialize() };
        return;
    }

    unsafe {
        if let Ok(existing_hwnd) = FindWindowW(WINDOW_CLASS_NAME, None) {
            if !existing_hwnd.0.is_null() {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(
                    existing_hwnd,
                    WM_TOGGLE_FROM_SECOND_INSTANCE,
                    WPARAM(0),
                    LPARAM(0),
                );
                CoUninitialize();
                return;
            }
        }
    }

    if let Err(e) = run_app() {
        let msg = format!("Nyxibel failed to start:\n{}", e);
        let wide: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(wide.as_ptr()),
                w!("Nyxibel Startup Error"),
                MB_OK,
            );
        }
    }

    unsafe {
        CoUninitialize();
    }
}

fn print_help() {
    println!(
        "Nyxibel v{} — Native GPU Apple-Style Notch Control Center (Windows 10 & 11)",
        env!("CARGO_PKG_VERSION")
    );
    println!("Usage:");
    println!("  nyxibel.exe                        Launch Control Center Notch (Click / Alt+V to toggle)");
    println!("  nyxibel.exe --install              Install for current user (non-admin)");
    println!("  nyxibel.exe --uninstall            Uninstall user-level installation");
    println!("  nyxibel.exe --dump-state           Print live Wi-Fi, Audio, Devices, Hotspot, Battery & Brightness diagnostics");
    println!("  nyxibel.exe --test-eq              Run live cross-process WASAPI Equalizer self-test");
}

fn dump_system_state() {
    let mut audio = AudioController::new();
    let snap = audio.capture_snapshot(true, None, &HashMap::new(), false, &HashMap::new());
    let clock = LocalClock::now();
    let bat = query_battery_snapshot(true);
    let br = query_brightness_snapshot();
    let wifi = query_wifi_snapshot_worker(false);
    let hs = query_hotspot_snapshot_worker();

    println!("=== NYXIBEL v{} SYSTEM SNAPSHOT ===", env!("CARGO_PKG_VERSION"));
    println!(
        "Regional Time: {} | Notch Date: {} | Full: {}",
        clock.regional_time_long(),
        clock.regional_notch_date(),
        clock.regional_full_date()
    );
    println!(
        "Battery:       present={} {}% ac={} charging={} os_saver={} label=\"{}\" mode={:?} health={:?} design={:?}mWh full={:?}mWh cycles={:?}",
        bat.has_battery,
        bat.percent,
        bat.ac_plugged,
        bat.charging,
        bat.saver_on,
        bat.saver_label(),
        bat.power_mode,
        bat.health_percent(),
        bat.designed_capacity_mwh,
        bat.full_charged_capacity_mwh,
        bat.cycle_count
    );
    println!(
        "Brightness:    available={} {}% backend={:?}",
        br.available, br.percent, br.backend
    );
    println!(
        "Wi-Fi:         hw={} radio_on={} connected={} ssid={:?} sig={:?}% nets={} issue={:?}",
        wifi.hardware_present,
        wifi.radio_on,
        wifi.connected,
        wifi.connected_ssid,
        wifi.connected_signal,
        wifi.networks.len(),
        wifi.issue
    );
    println!(
        "Hotspot:       avail={:?} on={} clients={}/{} ssid=\"{}\" pass_len={}",
        hs.availability,
        hs.is_on,
        hs.client_count,
        hs.max_clients,
        hs.ssid,
        hs.passphrase.len()
    );
    for c in &hs.clients {
        println!(
            "  Client: name=\"{}\" ip={:?} mac={}",
            c.display_name, c.ip_address, c.mac_address
        );
    }

    println!(
        "\nOutput Master: {:.0}% (muted={}, peak={:.3}) | Active: {} ({:?})",
        snap.master_volume * 100.0,
        snap.master_muted,
        snap.master_peak,
        snap.active_output_name,
        snap.active_output_kind
    );
    println!(
        "Mic Master:    present={} {:.0}% (muted={}, peak={:.3}) | Active: {}",
        snap.mic_present,
        snap.mic_volume * 100.0,
        snap.mic_muted,
        snap.mic_peak,
        snap.active_input_name
    );

    println!("\nPlayback Outputs ({}):", snap.outputs.len());
    for o in &snap.outputs {
        println!(
            "  [{}] {} ({}) | kind={:?}",
            if o.is_default { "*" } else { " " },
            o.name,
            o.adapter,
            o.kind
        );
    }

    println!("\nWired USB Peripherals ({}):", snap.wired_peripherals.len());
    for wp in &snap.wired_peripherals {
        println!("  - {} | kind={:?} | {}", wp.name, wp.kind, wp.detail);
    }

    println!(
        "\nBluetooth Radio: present={} on={} | Audio ({}) | Peripherals ({})",
        snap.bt_radio_present,
        snap.bt_radio_on,
        snap.bluetooth_devices.len(),
        snap.bluetooth_peripherals.len()
    );
}

fn generate_preview_pngs(out_dir: PathBuf) {
    let _ = std::fs::create_dir_all(&out_dir);
    let mut audio = AudioController::new();
    let mut snap = audio.capture_snapshot(true, None, &HashMap::new(), false, &HashMap::new());
    let clock = LocalClock::now();
    let battery = query_battery_snapshot(true);
    let brightness = query_brightness_snapshot();
    let wifi = query_wifi_snapshot_worker(false);
    let hotspot = query_hotspot_snapshot_worker();

    if snap.apps.is_empty() {
        snap.apps.push(AppAudioSession {
            key: String::from("spotify"),
            display_name: String::from("Spotify"),
            volume: 0.78,
            muted: false,
            peak: 0.35,
            is_active: true,
            pid: 1001,
        });
        snap.apps.push(AppAudioSession {
            key: String::from("chrome"),
            display_name: String::from("Chrome"),
            volume: 0.54,
            muted: false,
            peak: 0.12,
            is_active: true,
            pid: 1002,
        });
    }

    let scale = 1.5f32;
    let Ok(mut renderer) = IslandRenderer::new(scale) else {
        return;
    };
    let switches = HashMap::new();
    let sample_discovered = vec![DiscoveredBtDevice {
        id: String::from("preview-aep-1"),
        name: String::from("Sony WH-1000XM5"),
        pairing: false,
    }];
    let ssid_preview = if hotspot.ssid.is_empty() {
        "MyLaptop-Hotspot"
    } else {
        &hotspot.ssid
    };
    let pass_preview = if hotspot.passphrase.is_empty() {
        "Nyxibel2026"
    } else {
        &hotspot.passphrase
    };

    // 1. Minimal Compact Apple Notch (Laptop with Battery)
    let cw = renderer.compact_target_width(&clock, battery.has_battery);
    let base_compact = RenderState {
        stage: IslandStage::Compact,
        cur_w: cw,
        cur_h: renderer.theme.compact_h,
        cur_r: renderer.theme.compact_radius,
        opacity: 0.98,
        compact_alpha: 1.0,
        expanded_alpha: 0.0,
        tab_indicator_pos: 1.0,
        pinned: false,
        active_tab: ActiveTab::MixerEq,
        scroll_offset: 0,
        mouse_logical: None,
        wifi: &wifi,
        wifi_selected_ssid: None,
        wifi_pass_input: "",
        wifi_show_pass: false,
        eq_drawer_open: false,
        eq_enabled: true,
        eq_unsupported_os: false,
        eq_active_streams: 1,
        eq_gains: EQ_PRESET_GAINS[1],
        eq_preset: 1,
        bt_scanning: false,
        discovered_bt: &[],
        hotspot: &hotspot,
        hotspot_ssid_input: ssid_preview,
        hotspot_pass_input: pass_preview,
        hotspot_show_pass: false,
        clock,
        cal_view_year: clock.year,
        cal_view_month: clock.month,
        battery: &battery,
        brightness: &brightness,
        text_focus: TextFieldFocus::None,
        caret_visible: false,
        switch_anims: &switches,
    };
    let _ = renderer.save_png(&snap, &base_compact, &out_dir.join("v6_notch_compact.png"));

    // 2. Minimal Compact Apple Notch (Simulated Desktop with NO Battery)
    let desktop_bat = BatterySnapshot::default();
    let cw_desk = renderer.compact_target_width(&clock, false);
    let compact_desktop = RenderState {
        cur_w: cw_desk,
        battery: &desktop_bat,
        ..base_compact
    };
    let _ = renderer.save_png(
        &snap,
        &compact_desktop,
        &out_dir.join("v6_notch_desktop_nobat.png"),
    );

    let exp_r = renderer.theme.expanded_radius;
    let render_tab_png = |renderer: &mut IslandRenderer,
                          tab: ActiveTab,
                          eq_open: bool,
                          bt_scan: bool,
                          disc: &[DiscoveredBtDevice],
                          fname: &str| {
        let (ew, eh) = renderer.expanded_target_size(
            tab,
            &snap,
            &wifi,
            false,
            eq_open,
            &hotspot,
            &battery,
            &brightness,
        );
        let st = RenderState {
            stage: IslandStage::Expanded,
            cur_w: ew,
            cur_h: eh,
            cur_r: exp_r,
            opacity: 0.98,
            compact_alpha: 0.0,
            expanded_alpha: 1.0,
            tab_indicator_pos: tab.index() as f32,
            active_tab: tab,
            eq_drawer_open: eq_open,
            bt_scanning: bt_scan,
            discovered_bt: disc,
            ..base_compact
        };
        let _ = renderer.save_png(&snap, &st, &out_dir.join(fname));
    };

    render_tab_png(&mut renderer, ActiveTab::Wifi, false, false, &[], "v6_tab_wifi.png");
    render_tab_png(&mut renderer, ActiveTab::MixerEq, false, false, &[], "v6_tab_mixer_eq_collapsed.png");
    render_tab_png(&mut renderer, ActiveTab::MixerEq, true, false, &[], "v6_tab_mixer_eq_expanded.png");
    render_tab_png(&mut renderer, ActiveTab::DevicesBluetooth, false, true, &sample_discovered, "v6_tab_devices_bt.png");
    render_tab_png(&mut renderer, ActiveTab::Hotspot, false, false, &[], "v6_tab_hotspot.png");
    render_tab_png(&mut renderer, ActiveTab::Calendar, false, false, &[], "v6_tab_calendar.png");
    render_tab_png(&mut renderer, ActiveTab::BatteryPower, false, false, &[], "v6_tab_battery.png");
}
