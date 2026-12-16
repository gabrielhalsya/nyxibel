<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img alt="Nyxibel" src="assets/logo-light.svg" width="360">
  </picture>
</p>

# Nyxibel (v0.6.2 Beta)

**Nyxibel** (*Nyx* + *Decibel*) is a fast, ultra-lightweight, **100% native Windows GPU** Apple-style top-edge **Notch System Control Center** for **Windows 10 & Windows 11**.

Built natively in Rust + Windows Direct2D/DirectComposition (**zero Electron, zero WebView2, zero `.NET`, zero `cmd.exe`, and zero Administrator privileges required**). Engineered to run smoothly even on entry-level laptops and desktop PCs.

---

## Download & Install (No Coding / No Rust Required)

Regular Windows 10 & Windows 11 users do **not** need Rust or any developer tools. Download a ready-to-run build from the [**GitHub Releases**](https://github.com/gabrielhalsya/nyxibel/releases) page:

### Option 1 — Setup (Recommended)
1. Download **`nyxibel-setup.exe`** from the latest Release.
2. Run it. The setup follows your Windows light or dark theme and system font, and has three screens:
   - **Terms:** a quick system check, plus the MIT license and offline privacy terms to accept.
   - **Options:** Start menu and Desktop shortcuts, start with Windows, launch when finished.
   - **Done:** installs to `%LOCALAPPDATA%\Programs\Nyxibel` with **no admin rights or UAC prompt**. Uninstall from **Windows Settings → Apps → Installed Apps**.

### Option 2 — Portable ZIP (No Install Needed)
1. Download **`nyxibel-v0.6.2-win64-portable.zip`** from the latest Release.
2. Right-click the `.zip` → **Extract All...**
3. Double-click **`nyxibel.exe`** to run immediately.

> **Note on Windows SmartScreen (Beta Releases):** Because beta builds are not yet code-signed with a commercial EV certificate, Windows Defender SmartScreen may display *"Windows protected your PC"*. Click **More info → Run anyway** (you can also verify the file hash against `SHA256SUMS.txt` on the Release page).

### Uninstall
Uninstall anytime via **Windows Settings → Apps → Installed Apps → Nyxibel → Uninstall**, or re-run `nyxibel-setup.exe` and click **Uninstall**.

---

## System Requirements & Compatibility

| Requirement | Supported |
| :--- | :--- |
| **Operating System** | **Windows 10** (`1809+`; `21H2+` required for 5-Band Equalizer) & **Windows 11** (`21H2` – `25H2`), 64-bit (`x64`) |
| **Administrator Rights** | **Not required** (strictly Current User / `HKCU` / `%LOCALAPPDATA%`) |
| **Graphics (GPU)** | 3-tier automatic fallback: **Hardware GPU** (`D3D11 FL 9_1–11_1`) → **WARP SIMD Software GPU** → **WIC Layered Mode** (entry-level laptops, VMs & Safe Mode ready) |
| **Disk Space** | `~2 MB` free (`nyxibel.exe` is `~900 KB`) |
| **External Runtimes** | **None** — zero `.NET`, zero WebView2, zero Visual C++ Redistributable |
| **Hardware Adaptation** | Automatically adapts on desktop PCs without Battery, Wi-Fi, Bluetooth, or internal LCD |

---

## Features & Controls

### Minimal Apple-Style Top Notch (Collapsed)
- Anchored flush to the top screen bezel with concave shoulder ears, showing **only**:
  - **Active Audio Output Icon** (Speakers, Headphones, Bluetooth, or HDMI)
  - **Windows Regional Time & Short Date** (respects 12h/24h & regional format)
  - **Battery Icon & Real Percentage** (automatically hidden on desktop PCs without a battery)
- **Zero Hover Interference:** Hovering over the collapsed Notch does **nothing** — zero accidental popups while working.
- **Intentional Controls:**
  - **Click Time / Date** → Opens **Time & Calendar** directly.
  - **Click Notch** → Toggles the Control Center open/closed.
  - **Drag (`> 5px`)** → Glides smoothly along the top bezel across single or multiple monitors (position saved automatically).
  - **Close** → Click the Notch header, click outside, or press **`Escape`**.
  - **Global Hotkey** → Press **`Alt + V`** anytime; **Right-click** for quick menu.

### 6-Tab Dynamic Control Center (Expanded)
1. **Wi-Fi** — Wi-Fi radio ON/OFF toggle, active connected SSID & signal strength, async nearby network scan, saved/open/password connect, honest Windows 11 Location permission helper (`ms-settings:privacy-location`), and **More Wi-Fi Settings**.
2. **Mixer & EQ** — Master output, Microphone, quick output cycling, live per-app volume/mute sliders, **collapsible 5-band stereo Equalizer drawer** (WASAPI Process Loopback DSP across Built-in Speakers, Wired Cable/USB/HDMI, and Bluetooth), slim **Screen Brightness** slider, plus **More Sound Settings** & **Volume Mixer**.
3. **Devices & Bluetooth** — Master Bluetooth toggle, nearby discovery & native pairing, paired BT audio/peripherals with battery %, plus categorized **Wired / Cable & Audio** outputs, microphones, and filtered external USB peripherals + **More Device Settings**.
4. **Hotspot** — Live Windows Mobile Hotspot ON/OFF toggle, inline Network Name (SSID) & masked Password setup, live **Connected Devices** list (hostname/IP & MAC), and **More Hotspot Settings**.
5. **Time & Calendar** — Live Windows-regional clock & full date, interactive monthly calendar (`<` / `Today` / `>`), timezone sync, and **More Time & Date Settings**.
6. **Battery & Power** — Live battery %, charging / remaining time, real hardware Battery Health (`Wh` & cycle count when exposed), **Screen Brightness** (internal laptop LCD + external DDC/CI monitors on Windows 10 & 11), strictly OS-verified **Battery / Energy Saver** toggle synced live with Windows Quick Settings, separate **Windows Power Mode** (`Efficiency` / `Balanced` / `Performance`), and **More Battery Settings**.

---

## Privacy & Security Policy

- **100% Offline & Zero Telemetry:** Nyxibel makes zero external network requests and collects no analytics, usage data, or crash reports.
- **Zero Credential Storage:** Wi-Fi and Mobile Hotspot passwords are passed directly to official Windows networking APIs (`wlanapi.dll` / WinRT) and are **never** logged or written to `settings.ini` or disk.
- **User-Level Only:** Zero kernel drivers, zero background Windows services, zero Admin/UAC elevation, zero `cmd.exe`.
- **License:** Open-source under the [MIT License](LICENSE).

---

## Build from Source (Developers Only)

Requires [Rust](https://rustup.rs/) (`x86_64-pc-windows-msvc`):

```powershell
# 1. Build the main Notch binary first (nyxibel-setup embeds target\release\nyxibel.exe)
cargo build --release --bin nyxibel

# 2. Build the self-contained 4-step Windows Setup Wizard
cargo build --release --bin nyxibel-setup

# 3. Run unit tests
cargo test --bin nyxibel
```

Outputs:
- `target\release\nyxibel.exe` (standalone portable app)
- `target\release\nyxibel-setup.exe` (self-contained Windows 10/11 GUI installer)
