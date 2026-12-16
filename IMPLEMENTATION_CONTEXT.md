# Nyxibel Implementation Context

Persistent session handoff for **Nyxibel** (`c:\Users\it30\source\repos\nyxibel`, branch `develop`).  
Source code and test results are always authoritative over notes in this file.

---

## 1. Project Overview

- **Purpose:** Lightweight, 100% native Windows 10 & Windows 11 Apple-style top-edge **Notch System Control Center** with zero Administrator privileges and zero `cmd.exe` dependency.
- **Language & Stack:** Rust (`edition = "2021"`, `v0.6.2`) + `windows = "0.58"` crate ONLY (zero third-party UI/font/audio crates).
- **Graphics Pipeline:** 3-tier native GPU fallback:
  1. Hardware `Direct3D 11` (`FL 9_1..11_1`) + `DXGI` Flip Sequential + `DirectComposition` + `Direct2D` + `DirectWrite` (`WS_EX_NOREDIRECTIONBITMAP` + `SetWindowRgn` click-through + waitable VSync).
  2. Automatic `D3D_DRIVER_TYPE_WARP` SIMD fallback + `DXGI_ERROR_DEVICE_REMOVED` recovery.
  3. `WIC` + `UpdateLayeredWindow` fallback for Safe Mode / restricted RDP.
- **Entry Points:**
  - `src/main.rs` — main Notch application (`nyxibel.exe`, 899 KB), CLI diagnostics (`--dump-state`, `--test-eq`, `--preview-png`, `--install`, `--uninstall`).
  - `src/bin/setup.rs` — standalone native Direct2D GUI user-level installer (`nyxibel-setup.exe`, 1.20 MB) embedding `target/release/nyxibel.exe` (**build `nyxibel` BEFORE `nyxibel-setup`**).

---

## 2. Existing & Reused Components

- **Audio Mixer (`src/core/audio.rs`, `policy_config.rs`):** Preserved WASAPI master output, mic, per-app volume/mute sessions, endpoint form-factor detection, and default device switching. Added lightweight collapsed-mode `query_active_output_kind_only()`.
- **Equalizer (`src/core/equalizer.rs`):** Preserved v0.5.0 empirically fixed 5-band RBJ biquad DSP (`-80 dB` `DRY_ATTEN = 0.0001`, exact `10,000x` makeup gain, `GetMixFormat()`, 45 ms anti-click settle + 25 ms fade-in, crash guard). Relocated into collapsible drawer inside **Mixer & EQ**.
- **Bluetooth (`src/core/bluetooth.rs`):** Preserved WinRT radio toggle, `CfgMgr32` paired audio/peripherals + battery %, `KSPROPSETID_BtAudio` connect/disconnect, and WinRT `DeviceWatcher` discovery & pairing. Relocated into **Devices & Bluetooth** alongside new filtered external USB peripheral detection (`query_wired_usb_peripherals()`).
- **Direct2D/DirectComposition Shell (`src/ui/d2d.rs`, `window.rs`):** Preserved 3-tier rendering backend, concave top-ear Apple Notch geometry, and user-level installer (`src/installer.rs`, `src/bin/setup.rs`).

---

## 3. Feature Implementation Status (v0.6.0 Control Center)

- [x] **Compact notch** (minimal 4 items: active audio output icon, regional time & short date, battery icon/%) — `Verified on real hardware + preview PNGs` (desktop no-battery layout verified via simulated unit test & preview PNG)
- [x] **Click-based expansion & focus-loss auto-minimize** (hover = strict no-op; click toggles; Time/Date opens Calendar; `WM_ACTIVATE`/`WM_ACTIVATEAPP` + 40ms `TIMER_EXPANDED_WATCH` auto-minimizes to Notch on focus loss or clicking any external app unless pinned; Escape closes) — `Implemented + pure unit test added; build & live desktop test deferred to user per instruction`
- [x] **Drag threshold (>5px) & top-edge multi-monitor Apple Notch dragging + persistence** — `Tested with unit tests (5px threshold + multi-monitor clamping); live multi-monitor drag pending user desktop run`
- [x] **Dynamic expanded panel sizing** (6 exact tabs, zero HWND recreation, bounds clamping) — `Verified across all 9 rendered preview PNGs (0 clipping/overlap)`
- [x] **Tab 1: Wi-Fi** (native `wlanapi.dll` + WinRT `Radio` + `NetworkInformation` + Location fallback + settings) — `Radio ON/OFF, live SSID/signal (GRC.Board_LT2 80%), and Win11 LocationPermissionDenied fallback verified on real hardware; XML profile/security tested via unit tests; live nearby-network scan & WPA2/WPA3 join blocked on this laptop while Location Services is OFF`
- [x] **Tab 2: Mixer** (preserved WASAPI mixer + brightness quick strip + `ms-settings:sound` / `ms-settings:apps-volume`) — `Verified on real hardware (--dump-state + preview PNGs)`
- [x] **Tab 2: Equalizer integration** (collapsible EQ drawer inside Mixer & EQ, preserving DSP core) — `Verified on real hardware (--test-eq cross-process vol=0.0001 -> ratio=1.000000e-4, 0 silent pkts + collapsed/expanded PNGs)`
- [x] **Tab 3: Devices** (categorized `Bluetooth / Wireless` & `Wired / Cable & Audio` + filtered USB peripherals + `ms-settings:bluetooth`) — `Verified on real hardware (USB Headset Earphone/Mic + Speakers + Mic Array detected; 0 motherboard junk; USB mouse/keyboard HID tested by filter rules)`
- [x] **Tab 3: Bluetooth integration** (relocated radio, paired/connected list, scan/pair into Devices & Bluetooth) — `Verified on real hardware (radio present=true, on=false detected accurately; UI preview verified)`
- [x] **Tab 4: Hotspot** (status, toggle, SSID/password, real `GetTetheringClients()` client list, `ms-settings:network-mobilehotspot`) — `Verified on real hardware (WinRT tethering state, SSID APtest, pass_len=12 never logged, GetTetheringClients() probed live)`
- [x] **Tab 5: Time & Calendar** (Windows regional `GetTimeFormatEx`/`GetDateFormatEx`, interactive month grid, `WM_TIMECHANGE`, `ms-settings:dateandtime`) — `Verified on real hardware (11:14:48 AM, Fri, 11 Dec) + unit tests for leap years/rollovers`
- [x] **Tab 6: Battery information** (status, charging, remaining time, real hardware capacity/health via `IOCTL_BATTERY_QUERY_INFORMATION`, no-battery desktop adaptation) — `Verified on real hardware (100% AC, Health 78%, 57.3/73.0 Wh, 866 cycles) + unit tests & preview PNG for battery-less desktop`
- [x] **Tab 6: Battery Saver / Energy Saver** (strict `SystemStatusFlag` truth, `RegisterPowerSettingNotification` `WM_POWERBROADCAST` sync, honest AC limitation, separate `PowerMode`, `ms-settings:batterysaver`) — `OS read & Win11 "Energy Saver" label verified on real hardware (SystemStatusFlag=false honestly reported); live DC battery toggle pending unplugged test`
- [x] **Screen Brightness** (Win10 & Win11 `\\.\LCD` IOCTL + `SUB_VIDEO/VIDEONORMALLEVEL` + `dxva2.dll` DDC/CI external monitor fallback) — `Verified on real hardware (50% InternalPanel via \\.\LCD) + unit test for unsupported displays; DDC/CI external monitor path implemented for desktop monitors`
- [x] **Hardware compatibility detection** (independent per-tab adapter/hardware/permission states) — `Verified across live hardware (BT off, Wi-Fi Location denied, InternalPanel brightness, real battery) & unit tests (no battery, unsupported display, unsupported Wi-Fi security)`
- [x] **Lazy loading & performance optimization** (collapsed mode runs zero Wi-Fi/BT/Hotspot/USB scans; event-driven `WM_POWERBROADCAST` & `WM_TIMECHANGE`; tab-scoped async workers with generation IDs) — `Implemented & verified via code audit + build`
- [x] **Regression & unit testing** (`cargo test`, `--dump-state`, `--test-eq`, 10 preview PNGs) — `Completed (0 errors, 0 warnings, 9/9 unit tests passed)`

---

## 3b. v0.6.2 — Brand, Icons & Minimal Setup

- **Logo:** forward-leaning "N" ribbon + detached cyan wing; geometry/rasterizer in `src/brand_math.rs` (pure std, shared by `build.rs`, app, setup). Light/dark palettes; SVGs in `assets/` (`<picture>` in README).
- **Exe icon:** `build.rs` writes a multi-size (16–256) `RT_ICON`/`RT_GROUP_ICON` `.res`, linked via `rustc-link-arg-bins` into both binaries. Verified by extracting icon with System.Drawing.
- **Installer (`src/installer.rs`, `src/main.rs`):** `DisplayIcon` = `<exe>,0`; `SHChangeNotify(SHCNE_ASSOCCHANGED)` after install/uninstall; `NYXIBEL_VER=` embedded marker + legacy binary version reader (`installed_version()` reads actual `nyxibel.exe` on disk first); `stop_running_instances()` waits on OS kernel process handles (`OpenProcess` + `WaitForSingleObject` + `TerminateProcess` fallback); atomic NTFS `.tmp`/`.old` swap in `install_payload_bytes()` with post-install version verification; `%TEMP%`-free NTFS self-rename uninstall (avoids AppLocker `%TEMP%` blocks).
- **Runtime icons:** tray follows `SystemUsesLightTheme`, window icon follows `AppsUseLightTheme`; updated live on `WM_SETTINGCHANGE` (`src/ui/window.rs`).
- **Font:** `d2d.rs` follows the Windows message font (`SPI_GETNONCLIENTMETRICS`), preferring Segoe UI Variable Text on Win11 builds >= 22000, else Segoe UI.
- **Setup UI (`src/bin/setup.rs`):** minimalist 480x388 light/dark adaptive dialog — opens directly on **Maintenance Mode** (`Update to vX.Y.Z` / `Reinstall`, `Modify Options`, `Uninstall Nyxibel`) when already installed, or `Terms -> Options -> Done` on fresh install. `--preview-png <dir>` renders both themes (`v7_setup_*`).
- **Tests:** release build 0 errors/0 warnings; `cargo test --release --bin nyxibel` (debug test exes are blocked by Defender here). Not verified: live install on a clean PC, Start Menu icon cache refresh, high-contrast mode.

---

## 4. Files Modified / Added

- `Cargo.toml` — Bumped to `v0.6.1`; added `Win32_NetworkManagement_WiFi`, `Win32_NetworkManagement_Ndis`, `Win32_Devices_Display`, `Win32_Storage_FileSystem`, `Win32_System_IO`, `Win32_Globalization`.
- `src/config.rs` — Added `eq_drawer_open` and `last_tab` persistence to `settings.ini` (zero credentials stored).
- `src/core/wifi.rs` (**NEW**) — Native Win32 `wlanapi.dll` + WinRT `Radio` + `NetworkInformation` Wi-Fi engine with Location permission handling, cancellation, transient zeroized profile XML, and unit tests.
- `src/core/brightness.rs` (**NEW**) — Native Win10/11 screen brightness (`\\.\LCD` IOCTL + `SUB_VIDEO/VIDEONORMALLEVEL` + `dxva2.dll` DDC/CI external monitor fallback) with unit tests.
- `src/core/system.rs` — Added Windows regional `GetTimeFormatEx`/`GetDateFormatEx`, `IOCTL_BATTERY_QUERY_INFORMATION` battery health/cycles, Win11 build check (`Energy Saver` vs `Battery Saver`), strict `SystemStatusFlag`-verified `toggle_battery_saver_verified()` (separate from `PowerMode`), `GetTetheringClients()` Hotspot client enumeration, and unit tests.
- `src/core/bluetooth.rs` — Preserved all BT logic; added filtered external USB peripheral enumeration (`query_wired_usb_peripherals()`).
- `src/core/audio.rs` — Preserved WASAPI mixer; added lightweight `query_active_output_kind_only()` for collapsed mode and wired `wired_peripherals` into full snapshot.
- `src/core/mod.rs` — Exported `wifi` & `brightness` modules; added `WiredPeripheralKind` & `WiredPeripheral`.
- `src/ui/mod.rs` — Simplified `IslandStage` to `Compact | Expanded`; consolidated `ActiveTab` to the 6 Control Center tabs; added `TextFieldFocus::WifiPassword` and all new `HitAction`/`WheelTarget` variants.
- `src/ui/theme.rs` — Adjusted swapchain envelope (`584 × 534`) for flicker-free dynamic per-tab sizing.
- `src/ui/icons.rs` — Added GPU vector icons (`draw_wifi_icon`, `draw_lock_icon`, `draw_sun_icon`, `draw_chevron_vertical_icon`, `draw_usb_icon`, `draw_wired_peripheral_icon`, charging bolt overlay); removed unused `draw_expand_icon`.
- `src/ui/d2d.rs` — Added `#[allow(dead_code)]` on unused `stroke_smooth_curve`.
- `src/ui/renderer.rs` — Rewrote to minimal 4-item Apple Notch (`Compact`) + dynamic per-tab 6-tab Control Center (`Expanded`) with collapsible Equalizer drawer, Screen Brightness slider (Mixer & EQ + Battery & Power), Wi-Fi inline password prompt, Hotspot connected clients, and `More ... Settings` buttons on every tab.
- `src/ui/window.rs` — Enforced strict zero-hover on collapsed Notch, click-only toggle (Time/Date -> Calendar), instant Expanded auto-minimize on focus loss / external app click (`WS_EX_NOACTIVATE` flyout lifecycle + `WM_ACTIVATE`/`WM_ACTIVATEAPP` async check + 40ms `TIMER_EXPANDED_WATCH` fallback + tray click debounce), `Escape` close, strict `> 5px` top-edge multi-monitor drag with DPI handling & persistence, `RegisterPowerSettingNotification` (`WM_POWERBROADCAST`), `WM_TIMECHANGE`, lazy tab-scoped async workers, and unit tests.
- `src/main.rs` — Updated `--dump-state` and `--preview-png` (`v6_*.png`) for v0.6.0.
- `src/installer.rs` — Added Desktop shortcut option, `installed_version()` reader, `InstallDate`, `URLInfoAbout`, and `Comments` metadata in `HKCU\...\Uninstall\Nyxibel` for native Windows 10 & 11 Apps & Features integration.
- `src/bin/setup.rs` — Upgraded to 4-step general-public Windows 10/11 Setup Wizard: (1) Live Compatibility & Requirements Check (`OS build`, `x64`, `D3D11/WARP/WIC GPU`, `Disk & Zero-Admin`, `Hardware & Feature Readiness`, `Zero External Runtimes`), (2) Scrollable Privacy & Security Policy + MIT License with required acceptance checkbox, (3) Exact list of installed components/registry keys + Start Menu/Desktop/Startup/Launch options, (4) Progress & Quick Controls Guide; rebuilt AFTER `nyxibel.exe` (`1,307,648 bytes` / `1.25 MB`, 0 errors, 0 warnings).
- `README.md` — Updated documentation for v0.6.0.
- `IMPLEMENTATION_CONTEXT.md` — Persistent implementation record maintained across milestones.

---

## 5. Technical Decisions

- **Wi-Fi API:** Combined `Radio` (`RadioKind::WiFi`), `NetworkInformation` (reads active SSID/signal even with Location OFF on Win11 24H2/25H2), and Win32 `wlanapi.dll` (full scan + saved/open/PSK connect when permitted) rather than relying solely on WinRT `WiFiAdapter` (which returns `DeniedBySystem` without Location permission).
- **Screen Brightness:** `\\.\LCD` IOCTL read + `powrprof.dll` `SUB_VIDEO/VIDEONORMALLEVEL` write works zero-admin across Win10 & Win11 laptops without WMI latency; `dxva2.dll` DDC/CI handles external desktop monitors cleanly.
- **Battery/Energy Saver:** Strictly bound to `GetSystemPowerStatus().SystemStatusFlag` + `GUID_POWER_SAVING_STATUS` notifications; never faked via `PowerMode` or unverified threshold writes.
- **Zero-Flicker Dynamic Resizing:** Single swapchain envelope (`584 × 534`) + smooth exponential spring `(cur_w, cur_h)` + tight `SetWindowRgn` avoids HWND recreation and flickering when switching tabs or toggling the Equalizer drawer.

---

## 6. Testing Status

- **Release Build (`nyxibel.exe`):** `0 errors, 0 warnings` (`922,112 bytes` / `900 KB`).
- **Release Build (`nyxibel-setup.exe`):** `0 errors, 0 warnings` (`1,307,648 bytes` / `1.25 MB`, embeds final `nyxibel.exe`).
- **Unit Tests (`cargo test --bin nyxibel`):** `9 passed, 0 failed, 0 warnings` (`0.00s`).
- **Live Hardware Diagnostics (`--dump-state` on Win11 Pro 25H2 Build 26200.9278):**
  - Regional Clock: `11:12:09 AM | Fri, 11 Dec | Friday, December 11, 2026`
  - Battery: `100% AC`, `os_saver=false`, `"Energy Saver"`, `Health=78%` (`57,260 / 73,000 mWh`, `866 cycles`)
  - Brightness: `50%` (`InternalPanel`)
  - Wi-Fi: `hw=true`, `radio_on=true`, `connected=true`, `ssid="GRC.Board_LT2"`, `sig=80%`, `issue=LocationPermissionDenied`
  - Hotspot: `avail=Available`, `on=true`, `ssid="APtest"`, `pass_len=12` (earlier probe also verified live `GetTetheringClients()` returning `6a:58:a7:b5:c3:47` / `192.168.137.47`)
  - Audio: `Headset Earphone (AB17X USB Audio)`, `Speakers (Realtek(R) Audio)`, `Headset Microphone`, `Microphone Array`
- **Live Equalizer Regression (`--test-eq`):** `vol=0.0001 -> max_peak=5.000000e-7, ratio=1.000000e-4, silent_pkts=0`; `mute=true -> 0.0`.
- **Visual Previews (`10/10` inspected):** `v6_notch_compact.png`, `v6_notch_desktop_nobat.png`, `v6_tab_wifi.png`, `v6_tab_mixer_eq_collapsed.png`, `v6_tab_mixer_eq_expanded.png`, `v6_tab_devices_bt.png`, `v6_tab_hotspot.png`, `v6_tab_calendar.png`, `v6_tab_battery.png`, `v6_setup_gui.png` — zero overlaps, zero clipping.
- **Process Cleanup:** Confirmed `0` stray sandbox `nyxibel` / `nyxibel-setup` processes running.

---

## 7. Known Limitations & Remaining Manual Checks

- **Windows 11 24H2/25H2 Wi-Fi Scan Location Gate:** Nearby Wi-Fi scanning requires Windows Location Services to be enabled; Nyxibel surfaces this honestly with a 1-click **Open Location Settings** button while still displaying live Wi-Fi toggle + connected SSID/signal.
- **Windows AC Energy Saver Restriction:** Programmatic `ESBATTTHRESHOLD` toggle works on battery (DC), while Windows restricts programmatic Energy Saver toggling on AC power; Nyxibel verifies `SystemStatusFlag` and directs the user to **More Battery Settings** instead of faking ON state.
- **User Live Desktop Verification (after running `nyxibel-setup.exe` → Update):**
  1. Confirm hovering over collapsed Apple Notch does nothing; clicking Time/Date opens Calendar; clicking elsewhere toggles last tab; Escape / outside click closes.
  2. Confirm `> 5px` horizontal drag glides across top bezel (and secondary monitor if connected) and persists after restart.
  3. Optionally test Wi-Fi nearby scan after enabling Windows Location Services, and Energy Saver toggle while unplugged on battery.
