use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE,
};

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE_NAME: PCWSTR = w!("Nyxibel");

#[derive(Clone, Debug)]
pub struct UserConfig {
    pub island_x: Option<i32>,
    pub island_y: i32,
    pub pinned: bool,
    pub eq_enabled: bool,
    pub eq_drawer_open: bool,
    pub eq_gains: [f32; 5],
    pub eq_preset: usize,
    pub eq_crash_guard: bool,
    pub last_tab: u8,
}

impl Default for UserConfig {
    fn default() -> Self {
        Self {
            island_x: None,
            island_y: 0,
            pinned: false,
            eq_enabled: false,
            eq_drawer_open: false,
            eq_gains: [0.0; 5],
            eq_preset: 0,
            eq_crash_guard: false,
            last_tab: 1, // Default to Mixer & EQ tab
        }
    }
}

impl UserConfig {
    fn config_path() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        Some(PathBuf::from(base).join("Nyxibel").join("settings.ini"))
    }

    pub fn load() -> Self {
        let mut cfg = Self::default();
        let Some(path) = Self::config_path() else {
            return cfg;
        };
        let Ok(content) = fs::read_to_string(path) else {
            return cfg;
        };
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                match k {
                    "island_x" => {
                        if let Ok(x) = v.parse::<i32>() {
                            cfg.island_x = Some(x);
                        }
                    }
                    "island_y" => {
                        if let Ok(y) = v.parse::<i32>() {
                            // Snap legacy v0.3/v0.4 top gap (<=12px) flush to top bezel (Notch y=0)
                            cfg.island_y = if y <= 12 { 0 } else { y };
                        }
                    }
                    "pinned" => cfg.pinned = parse_bool(v, false),
                    "eq_enabled" => cfg.eq_enabled = parse_bool(v, false),
                    "eq_drawer_open" => cfg.eq_drawer_open = parse_bool(v, false),
                    "last_tab" => {
                        if let Ok(t) = v.parse::<u8>() {
                            cfg.last_tab = t.min(5);
                        }
                    }
                    "eq_preset" => {
                        if let Ok(idx) = v.parse::<usize>() {
                            cfg.eq_preset = idx;
                        }
                    }
                    "eq_gains" => {
                        let vals: Vec<f32> = v
                            .split(',')
                            .filter_map(|s| s.trim().parse::<f32>().ok())
                            .collect();
                        if vals.len() == 5 {
                            for i in 0..5 {
                                cfg.eq_gains[i] = vals[i].clamp(-12.0, 12.0);
                            }
                        }
                    }
                    "eq_crash_guard" => cfg.eq_crash_guard = parse_bool(v, false),
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut out = String::new();
        if let Some(x) = self.island_x {
            out.push_str(&format!("island_x={}\n", x));
        }
        out.push_str(&format!("island_y={}\n", self.island_y));
        out.push_str(&format!("pinned={}\n", if self.pinned { 1 } else { 0 }));
        out.push_str(&format!(
            "eq_enabled={}\n",
            if self.eq_enabled { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "eq_drawer_open={}\n",
            if self.eq_drawer_open { 1 } else { 0 }
        ));
        out.push_str(&format!("last_tab={}\n", self.last_tab.min(5)));
        out.push_str(&format!("eq_preset={}\n", self.eq_preset));
        out.push_str(&format!(
            "eq_gains={:.1},{:.1},{:.1},{:.1},{:.1}\n",
            self.eq_gains[0],
            self.eq_gains[1],
            self.eq_gains[2],
            self.eq_gains[3],
            self.eq_gains[4]
        ));
        out.push_str(&format!(
            "eq_crash_guard={}\n",
            if self.eq_crash_guard { 1 } else { 0 }
        ));
        let _ = fs::write(path, out);
    }
}

fn parse_bool(s: &str, default: bool) -> bool {
    match s.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

/// Checks if Nyxibel is registered in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (non-admin).
pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey).is_err() {
            return false;
        }
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let ok = RegQueryValueExW(
            hkey,
            RUN_VALUE_NAME,
            None,
            Some(&mut reg_type),
            None,
            Some(&mut size),
        )
        .is_ok()
            && size > 2;
        let _ = RegCloseKey(hkey);
        ok
    }
}

/// Enables or disables user-level startup via `HKCU\...\Run\Nyxibel` pointing to `exe_path` (zero admin).
pub fn set_autostart_for_exe(enable: bool, exe_path: &Path) -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return false;
        }

        let res = if enable {
            let cmd = format!("\"{}\"", exe_path.display());
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(bytes)).is_ok()
        } else {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            true
        };

        let _ = RegCloseKey(hkey);
        res
    }
}

/// Enables or disables startup for the currently executing binary.
pub fn set_autostart_enabled(enable: bool) -> bool {
    if let Ok(exe) = std::env::current_exe() {
        set_autostart_for_exe(enable, &exe)
    } else {
        false
    }
}
