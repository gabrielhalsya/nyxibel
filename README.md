# Nyxibel v0.6.0

**Nyxibel** (*Nyx* + *Decibel*) is an ultra-lightweight, **100% native Windows GPU** Apple-style top-edge **Notch Control Center** for **Windows 10 & Windows 11**—engineered to run smoothly even on entry-level laptops.

**Zero third-party graphics/font crates** (depends ONLY on Microsoft's official `windows = "0.58"` crate), zero Electron, zero WebView2, zero `cmd.exe`, and **zero Administrator privileges required**.

---

## Highlights (v0.6.0)

- **Minimal Apple-Style Collapsed Notch (Zero-Hover):**
  - Anchored flush to the top bezel (`y = monitor.top`) with smooth concave shoulder ears displaying **only**: Active Audio Output icon, Windows-regional Time & Short Date, and Battery icon/`%` (auto-hides on battery-less desktop PCs).
  - **Hover does nothing.** Click Time/Date to jump straight to **Time & Calendar**; click elsewhere to toggle open/closed; drag `> 5px` to glide horizontally across the top bezel of any monitor (position persisted in `%LOCALAPPDATA%\Nyxibel\settings.ini`); click outside or press `Escape` to close.
- **6 Consolidated Control Center Tabs with Dynamic Per-Tab Sizing:**
  1. **Wi-Fi:** Native `wlanapi.dll` + WinRT `Radio` + `NetworkInformation` active SSID/signal, async network scan, saved/open/inline-password connect (zero plaintext password storage/logging), honest Win11 Location permission guidance, and `More Wi-Fi Settings`.
  2. **Mixer & EQ:** Preserved WASAPI master/mic/per-app mixer + **collapsible 5-band Equalizer drawer** (`-80 dB` lossless Process Loopback DSP across Speakers, Cable/USB/HDMI, and Bluetooth) + slim **Screen Brightness** quick slider + `More Sound Settings` & `Volume Mixer`.
  3. **Devices & Bluetooth:** Master Bluetooth radio toggle, nearby device discovery & native pairing, paired BT audio/peripherals with battery %, plus categorized **Wired / Cable & Audio** outputs, mics, and filtered external USB peripherals + `More Device Settings`.
  4. **Hotspot:** Genuine WinRT `NetworkOperatorTetheringManager` ON/OFF switch, editable SSID & masked Password, live **Connected Devices** list (`GetTetheringClients()`), and `More Hotspot Settings`.
  5. **Time & Calendar:** Live Windows-regional clock & full date, interactive monthly calendar, `WM_TIMECHANGE` sync, and `More Time & Date Settings`.
  6. **Battery & Power:** Real battery status, charging/time remaining, hardware Battery Health (`IOCTL_BATTERY_QUERY_INFORMATION` when exposed), **Screen Brightness** (`\\.\LCD` + `SUB_VIDEO` + `dxva2.dll` DDC/CI for Win10/11 laptops & external monitors), strictly `SystemStatusFlag`-verified **Battery / Energy Saver** toggle (with `WM_POWERBROADCAST` live sync), separate **Windows Power Mode**, and `More Battery Settings`.
- **3-Tier Native GPU Pipeline (`DirectComposition` → `WARP` → `WIC`) & Lazy Loading:** Parks at `0.00%` GPU/CPU when idle with zero background Wi-Fi/BT/Hotspot scanning while collapsed.

---

## Windows 10/11 GUI Installer (Non-Admin / Zero CMD)

1. Double-click **`target\release\nyxibel-setup.exe`** — native Direct2D setup window embedding `nyxibel.exe` (supports 1-click Install, Update, and Uninstall).
2. Installs purely at user level to `%LOCALAPPDATA%\Programs\Nyxibel` with optional Start Menu shortcut and `HKCU\...\Run` startup.
3. Or run `target\release\nyxibel.exe` directly as a portable binary.
