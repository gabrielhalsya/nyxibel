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
use crate::core::equalizer::{run_eq_self_test, run_eq_tone_child, EQ_PRESET_GAINS};
use crate::core::system::{
    query_battery_snapshot, query_hotspot_snapshot_worker, LocalClock,
};
use crate::core::{AppAudioSession, DiscoveredBtDevice};
use crate::ui::renderer::{IslandRenderer, RenderState};
use crate::ui::window::{run_app, WINDOW_CLASS_NAME, WM_TOGGLE_FROM_SECOND_INSTANCE};
use crate::ui::{ActiveTab, IslandStage, TextFieldFocus};

fn main() {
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
        dump_audio_state();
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
        "Nyxibel v{} — Native GPU Notch for Audio, Equalizer, Bluetooth, Calendar, Battery & Hotspot",
        env!("CARGO_PKG_VERSION")
    );
    println!("Usage:");
    println!("  nyxibel.exe                        Launch Notch (Hover -> Mixer, Tap / Alt+V -> Full Controls)");
    println!("  nyxibel.exe --install              Install for current user (non-admin)");
    println!("  nyxibel.exe --uninstall            Uninstall user-level installation");
    println!("  nyxibel.exe --dump-state           Print live audio, Bluetooth, Battery & Hotspot diagnostics");
    println!("  nyxibel.exe --test-eq              Run live WASAPI Equalizer format & loopback self-test");
}

fn dump_audio_state() {
    let mut audio = AudioController::new();
    let snap = audio.capture_snapshot(true, None, &HashMap::new(), false, &HashMap::new());
    let clock = LocalClock::now();
    let bat = query_battery_snapshot();
    let hs = query_hotspot_snapshot_worker();

    println!("=== NYXIBEL v{} SYSTEM SNAPSHOT ===", env!("CARGO_PKG_VERSION"));
    println!("Local Time:    {} ({})", clock.hh_mm_ss(), clock.full_date());
    println!(
        "Battery:       present={} {}% ac={} charging={} saver={} mode={:?}",
        bat.has_battery, bat.percent, bat.ac_plugged, bat.charging, bat.saver_on, bat.power_mode
    );
    println!(
        "Hotspot:       available={} on={} clients={}/{} ssid=\"{}\" pass_len={}",
        hs.available,
        hs.is_on,
        hs.client_count,
        hs.max_clients,
        hs.ssid,
        hs.passphrase.len()
    );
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

    println!("\nMicrophone Inputs ({}):", snap.inputs.len());
    for i in &snap.inputs {
        println!(
            "  [{}] {} ({})",
            if i.is_default { "*" } else { " " },
            i.name,
            i.adapter
        );
    }

    println!("\nApp Sessions ({}):", snap.apps.len());
    for a in &snap.apps {
        println!(
            "  - {} (key={}, pid={}, active={}): {:.0}% muted={}",
            a.display_name,
            a.key,
            a.pid,
            a.is_active,
            a.volume * 100.0,
            a.muted
        );
    }

    println!(
        "\nBluetooth Radio: present={} on={}",
        snap.bt_radio_present, snap.bt_radio_on
    );
    println!("Bluetooth Audio Devices ({}):", snap.bluetooth_devices.len());
    for b in &snap.bluetooth_devices {
        println!(
            "  - {} | state={:?} | battery={:?} | endpoints={}",
            b.name,
            b.state,
            b.battery,
            b.endpoint_ids.len()
        );
    }
}

fn generate_preview_pngs(out_dir: PathBuf) {
    let _ = std::fs::create_dir_all(&out_dir);
    let mut audio = AudioController::new();
    let mut snap = audio.capture_snapshot(true, None, &HashMap::new(), false, &HashMap::new());
    let clock = LocalClock::now();
    let battery = query_battery_snapshot();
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

    let compact_state = RenderState {
        stage: IslandStage::Compact,
        cur_w: renderer.theme.compact_w,
        cur_h: renderer.theme.compact_h,
        cur_r: renderer.theme.compact_radius,
        opacity: 0.97,
        compact_alpha: 1.0,
        hover_alpha: 0.0,
        long_alpha: 0.0,
        tab_indicator_pos: 0.0,
        pinned: false,
        active_tab: ActiveTab::Mixer,
        scroll_offset: 0,
        mouse_logical: None,
        eq_enabled: true,
        eq_unsupported_os: false,
        eq_active_streams: 1,
        eq_gains: EQ_PRESET_GAINS[1],
        eq_preset: 1,
        bt_scanning: false,
        discovered_bt: &[],
        clock,
        cal_view_year: clock.year,
        cal_view_month: clock.month,
        battery: &battery,
        hotspot: &hotspot,
        hotspot_ssid_input: ssid_preview,
        hotspot_pass_input: pass_preview,
        hotspot_show_pass: false,
        text_focus: TextFieldFocus::None,
        caret_visible: false,
        switch_anims: &switches,
    };
    let _ = renderer.save_png(&snap, &compact_state, &out_dir.join("v5_notch_compact.png"));

    let compact_fs = RenderState {
        opacity: 0.42,
        ..compact_state
    };
    let _ = renderer.save_png(&snap, &compact_fs, &out_dir.join("v5_notch_transparent.png"));

    let hover_h = renderer.hover_target_height(snap.apps.len());
    let hover_state = RenderState {
        stage: IslandStage::HoverMixer,
        cur_w: renderer.theme.hover_w,
        cur_h: hover_h,
        cur_r: renderer.theme.hover_radius,
        opacity: 0.97,
        compact_alpha: 0.0,
        hover_alpha: 1.0,
        long_alpha: 0.0,
        ..compact_state
    };
    let _ = renderer.save_png(&snap, &hover_state, &out_dir.join("v5_notch_hover.png"));

    let long_w = renderer.theme.long_w;
    let long_h = renderer.theme.long_h;
    let long_r = renderer.theme.long_radius;
    let make_long = |tab: ActiveTab| -> RenderState<'_> {
        RenderState {
            stage: IslandStage::LongFull,
            cur_w: long_w,
            cur_h: long_h,
            cur_r: long_r,
            opacity: 0.97,
            compact_alpha: 0.0,
            hover_alpha: 0.0,
            long_alpha: 1.0,
            tab_indicator_pos: tab.index() as f32,
            active_tab: tab,
            bt_scanning: tab == ActiveTab::Bluetooth,
            ..compact_state
        }
    };

    let _ = renderer.save_png(&snap, &make_long(ActiveTab::Mixer), &out_dir.join("v5_long_mixer.png"));
    let _ = renderer.save_png(&snap, &make_long(ActiveTab::Devices), &out_dir.join("v5_long_devices.png"));
    let _ = renderer.save_png(&snap, &make_long(ActiveTab::Equalizer), &out_dir.join("v5_long_eq.png"));

    let s_bt = RenderState {
        discovered_bt: &sample_discovered,
        ..make_long(ActiveTab::Bluetooth)
    };
    let _ = renderer.save_png(&snap, &s_bt, &out_dir.join("v5_long_bt.png"));

    let _ = renderer.save_png(&snap, &make_long(ActiveTab::Calendar), &out_dir.join("v5_long_calendar.png"));

    let s_sys = RenderState {
        text_focus: TextFieldFocus::HotspotSsid,
        caret_visible: true,
        ..make_long(ActiveTab::System)
    };
    let _ = renderer.save_png(&snap, &s_sys, &out_dir.join("v5_long_system.png"));
}
