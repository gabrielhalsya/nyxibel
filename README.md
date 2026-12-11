# Nyxibel v0.5.0

**Nyxibel** (*Nyx* + *Decibel*) is an ultra-lightweight, **100% native Windows GPU** top-edge **Notch** for Audio Mixing, Output/Mic Switching, Real-Time 5-Band Equalizer, Native Bluetooth Pairing, Calendar, Battery/Power Saver, and Mobile Hotspot Setup on **Windows 10 & Windows 11**—engineered to run smoothly even on entry-level laptops.

**Zero third-party graphics/font crates** (depends ONLY on Microsoft's official `windows` crate), zero Electron, zero WebView2, zero `cmd.exe`, and **zero Administrator privileges required**.

---

## Native Windows GPU Architecture (Win10 + Win11 + Entry-Level Ready)

- **3-Tier Bulletproof Rendering Pipeline (`DirectComposition` + `Direct2D` + `DirectWrite`):**
  1. **Tier 1 — Hardware GPU (`D3D11_FEATURE_LEVEL_9_1` → `11_1`):** Draws vectors and typography on the GPU via `ID2D1DeviceContext` into a `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` premultiplied alpha swapchain bound directly to `DirectComposition` (`WS_EX_NOREDIRECTIONBITMAP`), paced by `GetFrameLatencyWaitableObject` (60 / 120 / 144 / 240 Hz) and parked at `0.00%` CPU & `0.00%` GPU when idle.
  2. **Tier 2 — Automatic WARP SIMD Fallback:** On driverless, VM, or ultra-old adapters where hardware D3D11 fails, falls back seamlessly to Microsoft's built-in `D3D_DRIVER_TYPE_WARP` engine—plus automatic recovery on GPU driver reset (`DXGI_ERROR_DEVICE_REMOVED`).
  3. **Tier 3 — Safe-Mode / Restricted RDP Fallback:** If `DirectComposition` itself is unavailable, falls back cleanly to Direct2D WIC + `UpdateLayeredWindow`.
- **Shared System Font Cache (`DirectWrite`):** Automatically selects `Segoe UI Variable Text` on Windows 11 and `Segoe UI` on Windows 10 using Windows' shared font service (zero `.ttf` heap copies) with cached `IDWriteTextLayout` runs.
- **Minimalist 3-Stage Top-Edge Notch:**
  1. **Compact Notch (Flush Top Edge):** Output/BT mute icon + inline WYSIWYG volume bar (scroll wheel to adjust) + `%` + live `HH:MM` clock + Battery icon/`%`. Automatically fades to translucent (`42%` opacity) when a fullscreen or maximized app is active.
  2. **Hover Quick-Mixer:** Hovering drops down Master Volume + live Per-App sliders + compact date strip.
  3. **Notch Expanded Long-Mode (Tap Notch or `Alt + V`):** Wide `536 × 376` deck with 6 tabs:
     - **Mixer:** Master output, Microphone, and live per-app volume sliders.
     - **Devices:** 2-column Output (Built-in Speakers / Wired Cable / HDMI / Bluetooth) & Microphone switcher.
     - **Equalizer (5-Band Stereo DSP):** Native `GetMixFormat()` + `-80 dB` lossless float32 attenuation (never mutes upstream of Process Loopback) with automatic Pre/Post-volume calibration across Built-in Speakers, Wired Cable/USB/HDMI DACs, and Bluetooth headsets.
     - **Bluetooth:** `Scan New` + native WinRT `Pair` + `Win Connect` + 1-click paired toggles.
     - **Calendar:** Live digital clock & interactive monthly calendar (`<` / `Today` / `>`).
     - **System (Battery & Hotspot):** Live battery %, Energy/Battery Saver toggle, `Efficiency` / `Balanced` / `Performance` power mode switch (Win10 & Win11 dynamic `powrprof.dll` support), and Mobile Hotspot ON/OFF switch + inline **Network Name (SSID)** & **Password** editor (non-admin WinRT `NetworkOperatorTetheringManager`).

---

## Windows 10/11 GUI Installer (Non-Admin / Zero CMD)

Works cleanly on corporate / office laptops even when `cmd.exe` and `.bat`/`.cmd` scripts are disabled by Group Policy:

1. Double-click **`target\release\nyxibel-setup.exe`** — native Direct2D + DirectWrite setup window embedding `nyxibel.exe`.
2. Installs purely at user level to `%LOCALAPPDATA%\Programs\Nyxibel`, creates a Start Menu shortcut, optional Windows Startup (`HKCU\...\Run`), and registers clean uninstall in **Windows Settings → Apps → Installed Apps**.
3. Or run `target\release\nyxibel.exe` directly as a standalone portable executable.
