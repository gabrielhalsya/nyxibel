use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, KEY_WRITE,
    REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{
    IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_APP,
    WM_SETTINGCHANGE,
};

pub const WINDOW_CLASS_NAME: PCWSTR = w!("NyxibelDynamicIslandWnd");
pub const WM_QUIT_INSTANCE: u32 = WM_APP + 13;

const UNINSTALL_SUBKEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Nyxibel");
const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const ENV_SUBKEY: PCWSTR = w!("Environment");

pub fn install_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| String::from("LOCALAPPDATA environment variable is not set."))?;
    Ok(PathBuf::from(base).join("Programs").join("Nyxibel"))
}

#[allow(dead_code)]
pub fn is_installed() -> bool {
    install_dir()
        .map(|d| d.join("nyxibel.exe").exists())
        .unwrap_or(false)
}

#[allow(dead_code)]
pub fn installed_version() -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, UNINSTALL_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey)
            .is_err()
        {
            return None;
        }
        let v = reg_read_string(hkey, w!("DisplayVersion"));
        let _ = RegCloseKey(hkey);
        v.filter(|s| !s.trim().is_empty())
    }
}

fn desktop_shortcut_path() -> Option<PathBuf> {
    let profile = std::env::var_os("USERPROFILE")?;
    Some(PathBuf::from(profile).join("Desktop").join("Nyxibel.lnk"))
}

fn start_menu_shortcut_path() -> Result<PathBuf, String> {
    let appdata = std::env::var_os("APPDATA")
        .ok_or_else(|| String::from("APPDATA environment variable is not set."))?;
    Ok(PathBuf::from(appdata)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Nyxibel.lnk"))
}

/// Sends `WM_QUIT_INSTANCE` to any active Nyxibel island on this desktop and waits so the binary unlocks.
pub fn stop_running_instances() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(WINDOW_CLASS_NAME, None) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(hwnd, WM_QUIT_INSTANCE, WPARAM(0), LPARAM(0));
            }
        }
        for _ in 0..20 {
            let island_open = FindWindowW(WINDOW_CLASS_NAME, None)
                .map(|h| !h.0.is_null())
                .unwrap_or(false);
            if !island_open {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

/// Installs or updates Nyxibel from an embedded binary payload (used by `nyxibel-setup.exe` GUI installer).
/// Zero admin / zero UAC / zero `cmd.exe`.
#[allow(dead_code)]
pub fn install_payload_bytes(
    exe_bytes: &[u8],
    create_start_menu: bool,
    create_desktop: bool,
    enable_autostart: bool,
    launch_after: bool,
) -> Result<PathBuf, String> {
    stop_running_instances();

    let target_dir = install_dir()?;
    let target_exe = target_dir.join("nyxibel.exe");

    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create {}: {}", target_dir.display(), e))?;

    // Retry briefly in case the OS is still releasing the file lock after graceful exit
    let mut last_err = None;
    for _ in 0..10 {
        match fs::write(&target_exe, exe_bytes) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(120));
            }
        }
    }
    if let Some(e) = last_err {
        return Err(format!(
            "Failed writing {} (close any running Nyxibel first): {}",
            target_exe.display(),
            e
        ));
    }

    finalize_registration(
        &target_dir,
        &target_exe,
        create_start_menu,
        Some(create_desktop),
        Some(enable_autostart),
    )?;

    if launch_after {
        let _ = Command::new(&target_exe).spawn();
    }

    Ok(target_exe)
}

/// Installs or updates Nyxibel cleanly for the current user from CLI (`nyxibel.exe --install`).
#[allow(dead_code)]
pub fn install_user_level(launch_after: bool) -> Result<(), String> {
    println!("[Nyxibel] User-level installer (no administrator / no cmd.exe required)");
    println!("[Nyxibel] Stopping any running instance...");
    stop_running_instances();

    let current_exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {}", e))?;
    let target_dir = install_dir()?;
    let target_exe = target_dir.join("nyxibel.exe");

    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create {}: {}", target_dir.display(), e))?;

    if !canonical_eq(&current_exe, &target_exe) {
        fs::copy(&current_exe, &target_exe).map_err(|e| {
            format!(
                "Failed to copy {} to {} (close any other installed Nyxibel first): {}",
                current_exe.display(),
                target_exe.display(),
                e
            )
        })?;
    }

    let keep_autostart = if crate::config::is_autostart_enabled() {
        Some(true)
    } else {
        None
    };
    finalize_registration(&target_dir, &target_exe, true, None, keep_autostart)?;

    println!("[Nyxibel] Installed binary -> {}", target_exe.display());
    println!("[Nyxibel] Updated Start Menu shortcut, user PATH, and Windows Installed Apps (HKCU)");

    if launch_after {
        println!("[Nyxibel] Launching Nyxibel...");
        let _ = Command::new(&target_exe).spawn();
    }

    println!("[Nyxibel] Done! Launch from Windows Start Menu -> Nyxibel.");
    Ok(())
}

fn finalize_registration(
    target_dir: &Path,
    target_exe: &Path,
    create_start_menu: bool,
    create_desktop: Option<bool>,
    autostart_choice: Option<bool>,
) -> Result<(), String> {
    let dir_str = target_dir.to_string_lossy().to_string();
    update_user_path(&dir_str, true)?;

    let lnk_path = start_menu_shortcut_path()?;
    if create_start_menu {
        create_shortcut(target_exe, target_dir, &lnk_path)?;
    } else if lnk_path.exists() {
        let _ = fs::remove_file(&lnk_path);
    }

    if let (Some(want_desk), Some(desk_lnk)) = (create_desktop, desktop_shortcut_path()) {
        if want_desk {
            let _ = create_shortcut(target_exe, target_dir, &desk_lnk);
        } else if desk_lnk.exists() {
            let _ = fs::remove_file(&desk_lnk);
        }
    }

    let size_kb = fs::metadata(target_exe)
        .map(|m| (m.len() / 1024).max(1) as u32)
        .unwrap_or(1150);
    register_hkcu_uninstall(target_dir, target_exe, size_kb)?;

    if let Some(enable) = autostart_choice {
        let _ = crate::config::set_autostart_for_exe(enable, target_exe);
    }

    // Refresh Explorer / Start Menu icon caches so the new logo shows immediately.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }

    Ok(())
}

/// Uninstalls Nyxibel cleanly from CLI, `nyxibel-setup.exe`, or Windows Settings -> Installed Apps.
pub fn uninstall_user_level() -> Result<(), String> {
    stop_running_instances();

    let target_dir = install_dir()?;
    let target_exe = target_dir.join("nyxibel.exe");
    let current_exe = std::env::current_exe().ok();

    if let Ok(lnk) = start_menu_shortcut_path() {
        if lnk.exists() {
            let _ = fs::remove_file(&lnk);
        }
    }
    if let Some(desk_lnk) = desktop_shortcut_path() {
        if desk_lnk.exists() {
            let _ = fs::remove_file(&desk_lnk);
        }
    }

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_SET_VALUE, &mut hkey).is_ok() {
            let _ = RegDeleteValueW(hkey, w!("Nyxibel"));
            let _ = RegCloseKey(hkey);
        }
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, UNINSTALL_SUBKEY);
    }

    let dir_str = target_dir.to_string_lossy().to_string();
    let _ = update_user_path(&dir_str, false);

    let running_from_installed = current_exe
        .as_ref()
        .is_some_and(|cur| canonical_eq(cur, &target_exe));

    if running_from_installed {
        // Pure Win32 self-cleanup via temporary helper exe (zero cmd.exe / zero PowerShell)
        if let Some(cur) = current_exe {
            let temp_helper = std::env::temp_dir().join("nyxibel-uninst.exe");
            if fs::copy(&cur, &temp_helper).is_ok() {
                let _ = Command::new(&temp_helper).arg("--finish-uninstall").spawn();
            }
        }
    } else if target_dir.exists() {
        for _ in 0..10 {
            if !target_exe.exists() || fs::remove_file(&target_exe).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_dir(&target_dir);
    }

    Ok(())
}

/// Invoked by `%TEMP%\nyxibel-uninst.exe --finish-uninstall` after the main installed process exits.
#[allow(dead_code)]
pub fn finish_deferred_uninstall() {
    let Ok(target_dir) = install_dir() else {
        return;
    };
    let target_exe = target_dir.join("nyxibel.exe");

    for _ in 0..25 {
        std::thread::sleep(Duration::from_millis(120));
        if target_exe.exists() {
            let _ = fs::remove_file(&target_exe);
        }
        if !target_exe.exists() {
            let _ = fs::remove_dir(&target_dir);
            break;
        }
    }
}

fn canonical_eq(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

fn create_shortcut(target_exe: &Path, work_dir: &Path, lnk_path: &Path) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    unsafe {
        let shell_link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance IShellLinkW failed: {}", e))?;

        let exe_w = to_wide(&target_exe.to_string_lossy());
        let dir_w = to_wide(&work_dir.to_string_lossy());
        let desc_w = to_wide("Nyxibel — Apple-Style Notch System Control Center (Windows 10 & 11)");
        let lnk_w = to_wide(&lnk_path.to_string_lossy());

        shell_link
            .SetPath(PCWSTR(exe_w.as_ptr()))
            .map_err(|e| format!("SetPath failed: {}", e))?;
        let _ = shell_link.SetWorkingDirectory(PCWSTR(dir_w.as_ptr()));
        let _ = shell_link.SetDescription(PCWSTR(desc_w.as_ptr()));
        let _ = shell_link.SetIconLocation(PCWSTR(exe_w.as_ptr()), 0);

        let persist: IPersistFile = shell_link
            .cast()
            .map_err(|e| format!("Cast IPersistFile failed: {}", e))?;
        persist
            .Save(PCWSTR(lnk_w.as_ptr()), true)
            .map_err(|e| format!("IPersistFile::Save failed: {}", e))?;
    }
    Ok(())
}

fn register_hkcu_uninstall(install_dir: &Path, exe_path: &Path, size_kb: u32) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            UNINSTALL_SUBKEY,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("Failed creating HKCU Uninstall key: {}", e))?;

        let st = GetLocalTime();
        let install_date = format!("{:04}{:02}{:02}", st.wYear, st.wMonth, st.wDay);
        let uninstall_cmd = format!("\"{}\" --uninstall", exe_path.display());
        let _ = reg_set_string(hkey, w!("DisplayName"), "Nyxibel", REG_SZ);
        let _ = reg_set_string(hkey, w!("DisplayVersion"), env!("CARGO_PKG_VERSION"), REG_SZ);
        let _ = reg_set_string(hkey, w!("Publisher"), "Nyxibel", REG_SZ);
        let _ = reg_set_string(hkey, w!("InstallDate"), &install_date, REG_SZ);
        let _ = reg_set_string(
            hkey,
            w!("URLInfoAbout"),
            "https://github.com/gabrielhalsya/nyxibel",
            REG_SZ,
        );
        let _ = reg_set_string(
            hkey,
            w!("Comments"),
            "Minimalist Native GPU Apple-Style Notch Control Center for Windows 10 & 11",
            REG_SZ,
        );
        let _ = reg_set_string(
            hkey,
            w!("InstallLocation"),
            &install_dir.to_string_lossy(),
            REG_SZ,
        );
        let icon_loc = format!("{},0", exe_path.display());
        let _ = reg_set_string(hkey, w!("DisplayIcon"), &icon_loc, REG_SZ);
        let _ = reg_set_string(hkey, w!("UninstallString"), &uninstall_cmd, REG_SZ);
        let _ = reg_set_dword(hkey, w!("NoModify"), 1);
        let _ = reg_set_dword(hkey, w!("NoRepair"), 1);
        let _ = reg_set_dword(hkey, w!("EstimatedSize"), size_kb);

        let _ = RegCloseKey(hkey);
    }
    Ok(())
}

fn update_user_path(dir_entry: &str, add: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            ENV_SUBKEY,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("Failed opening HKCU\\Environment: {}", e))?;

        let existing = reg_read_string(hkey, w!("Path")).unwrap_or_default();
        let mut parts: Vec<String> = existing
            .split(';')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();

        let target_norm = dir_entry.trim_end_matches('\\');
        if add {
            let exists = parts
                .iter()
                .any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(target_norm));
            if !exists {
                parts.push(dir_entry.to_string());
            }
        } else {
            parts.retain(|p| !p.trim_end_matches('\\').eq_ignore_ascii_case(target_norm));
        }

        let new_val = parts.join(";");
        let res = reg_set_string(hkey, w!("Path"), &new_val, REG_EXPAND_SZ);
        let _ = RegCloseKey(hkey);

        if res.is_ok() {
            let env_w = w!("Environment");
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(env_w.0 as isize),
                SMTO_ABORTIFHUNG,
                1000,
                None,
            );
        }
        res
    }
}

unsafe fn reg_read_string(hkey: HKEY, name: PCWSTR) -> Option<String> {
    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len = 0u32;
    if RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut reg_type),
        None,
        Some(&mut byte_len),
    )
    .is_err()
        || byte_len < 2
    {
        return None;
    }
    let mut buf = vec![0u8; byte_len as usize];
    if RegQueryValueExW(
        hkey,
        name,
        None,
        Some(&mut reg_type),
        Some(buf.as_mut_ptr()),
        Some(&mut byte_len),
    )
    .is_err()
    {
        return None;
    }
    let u16_slice =
        std::slice::from_raw_parts(buf.as_ptr() as *const u16, (byte_len as usize) / 2);
    let trimmed = match u16_slice.iter().position(|&c| c == 0) {
        Some(pos) => &u16_slice[..pos],
        None => u16_slice,
    };
    Some(String::from_utf16_lossy(trimmed))
}

unsafe fn reg_set_string(
    hkey: HKEY,
    name: PCWSTR,
    val: &str,
    ty: REG_VALUE_TYPE,
) -> Result<(), String> {
    let wide = to_wide(val);
    let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
    RegSetValueExW(hkey, name, 0, ty, Some(bytes))
        .ok()
        .map_err(|e| format!("RegSetValueExW failed: {}", e))
}

unsafe fn reg_set_dword(hkey: HKEY, name: PCWSTR, val: u32) -> Result<(), String> {
    let bytes = val.to_le_bytes();
    RegSetValueExW(hkey, name, 0, REG_DWORD, Some(&bytes))
        .ok()
        .map_err(|e| format!("RegSetValueExW DWORD failed: {}", e))
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
