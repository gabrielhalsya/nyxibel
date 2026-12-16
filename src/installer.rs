use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, KEY_WRITE,
    REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetWindowThreadProcessId, PostMessageW, SendMessageTimeoutW,
    HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_APP, WM_SETTINGCHANGE,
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

fn parse_semver_prefix(slice: &[u8]) -> Option<String> {
    let mut len = 0usize;
    let mut dots = 0usize;
    while len < slice.len() && len < 24 {
        let b = slice[len];
        if b.is_ascii_digit() || b == b'.' || b == b'-' || b.is_ascii_alphabetic() {
            if b == b'.' {
                dots += 1;
            }
            len += 1;
        } else {
            break;
        }
    }
    if len >= 5 && dots >= 2 && slice[0].is_ascii_digit() {
        let s = String::from_utf8_lossy(&slice[..len]).trim_end_matches('.').to_string();
        if s.split('.').count() >= 3 {
            return Some(s);
        }
    }
    None
}

/// Extracts the actual compiled version directly from a `nyxibel.exe` binary payload (`v0.5+` & `v0.6.2+`).
pub fn extract_version_from_exe_bytes(bytes: &[u8]) -> Option<String> {
    for marker in [
        &b"NYXIBEL_VER="[..],
        &b"=== NYXIBEL v"[..],
        &b"Nyxibel v"[..],
    ] {
        let mlen = marker.len();
        if bytes.len() <= mlen {
            continue;
        }
        for i in 0..=(bytes.len() - mlen) {
            if &bytes[i..i + mlen] == marker {
                if let Some(ver) = parse_semver_prefix(&bytes[i + mlen..]) {
                    return Some(ver);
                }
            }
        }
    }
    None
}

#[allow(dead_code)]
pub fn has_uninstall_reg_key() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, UNINSTALL_SUBKEY, 0, KEY_QUERY_VALUE, &mut hkey).is_ok()
        {
            let _ = RegCloseKey(hkey);
            true
        } else {
            false
        }
    }
}

#[allow(dead_code)]
pub fn has_start_menu_shortcut() -> bool {
    start_menu_shortcut_path().map(|p| p.exists()).unwrap_or(false)
}

#[allow(dead_code)]
pub fn has_desktop_shortcut() -> bool {
    desktop_shortcut_path().map(|p| p.exists()).unwrap_or(false)
}

#[allow(dead_code)]
pub fn is_installed() -> bool {
    install_dir()
        .map(|d| d.join("nyxibel.exe").exists())
        .unwrap_or(false)
}

#[allow(dead_code)]
pub fn installed_version() -> Option<String> {
    if let Ok(dir) = install_dir() {
        let exe = dir.join("nyxibel.exe");
        if let Ok(bytes) = fs::read(&exe) {
            if let Some(v) = extract_version_from_exe_bytes(&bytes) {
                return Some(v);
            }
        }
    }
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

fn removed_trash_exe_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("Nyxibel").join(".nyxibel_removed.exe"))
}

fn cleanup_stale_artifacts(target_dir: &Path) {
    let _ = fs::remove_file(target_dir.join("nyxibel.exe.old"));
    let _ = fs::remove_file(target_dir.join("nyxibel.exe.tmp"));
    if let Some(trash) = removed_trash_exe_path() {
        let _ = fs::remove_file(trash);
    }
    let _ = fs::remove_file(std::env::temp_dir().join("nyxibel-uninst.exe"));
}

/// Sends `WM_QUIT_INSTANCE` to all running Nyxibel windows and waits on the OS kernel process handles
/// until the processes have completely exited and released `nyxibel.exe`.
pub fn stop_running_instances() {
    unsafe {
        let self_pid = std::process::id();
        let mut pids: Vec<u32> = Vec::new();
        let mut prev = HWND::default();

        for _ in 0..16 {
            let Ok(hwnd) = FindWindowExW(HWND::default(), prev, WINDOW_CLASS_NAME, PCWSTR::null())
            else {
                break;
            };
            if hwnd.0.is_null() {
                break;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid != 0 && pid != self_pid && !pids.contains(&pid) {
                pids.push(pid);
            }
            let _ = PostMessageW(hwnd, WM_QUIT_INSTANCE, WPARAM(0), LPARAM(0));
            prev = hwnd;
        }

        if let Ok(hwnd) = FindWindowW(WINDOW_CLASS_NAME, None) {
            if !hwnd.0.is_null() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0 && pid != self_pid && !pids.contains(&pid) {
                    pids.push(pid);
                }
                let _ = PostMessageW(hwnd, WM_QUIT_INSTANCE, WPARAM(0), LPARAM(0));
            }
        }

        for pid in pids {
            if let Ok(hproc) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) {
                let wait = WaitForSingleObject(hproc, 1800);
                if wait.0 != 0 {
                    let _ = TerminateProcess(hproc, 0);
                    let _ = WaitForSingleObject(hproc, 600);
                }
                let _ = CloseHandle(hproc);
            }
        }

        for _ in 0..15 {
            let still_open = FindWindowW(WINDOW_CLASS_NAME, None)
                .map(|h| !h.0.is_null())
                .unwrap_or(false);
            if !still_open {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

/// Atomically writes and swaps `target_exe` on NTFS even if Explorer or Defender holds an icon/read handle.
fn write_exe_atomic(target_dir: &Path, target_exe: &Path, exe_bytes: &[u8]) -> Result<(), String> {
    cleanup_stale_artifacts(target_dir);

    let tmp_exe = target_dir.join("nyxibel.exe.tmp");
    let old_exe = target_dir.join("nyxibel.exe.old");

    fs::write(&tmp_exe, exe_bytes)
        .map_err(|e| format!("Failed staging {}: {}", tmp_exe.display(), e))?;

    let mut last_err = None;
    for _ in 0..12 {
        if target_exe.exists() && fs::remove_file(target_exe).is_err() {
            let _ = fs::remove_file(&old_exe);
            let _ = fs::rename(target_exe, &old_exe);
        }
        match fs::rename(&tmp_exe, target_exe) {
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
        // Final direct copy fallback if rename across filter driver failed
        fs::copy(&tmp_exe, target_exe).map_err(|ce| {
            let _ = fs::remove_file(&tmp_exe);
            format!(
                "Failed replacing {} (rename: {}, copy: {})",
                target_exe.display(),
                e,
                ce
            )
        })?;
        let _ = fs::remove_file(&tmp_exe);
    }

    let _ = fs::remove_file(&old_exe);
    Ok(())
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
    let expected_ver = env!("CARGO_PKG_VERSION");
    if let Some(payload_ver) = extract_version_from_exe_bytes(exe_bytes) {
        if payload_ver != expected_ver {
            return Err(format!(
                "Embedded payload version mismatch (payload v{}, setup v{}). Rebuild nyxibel before nyxibel-setup.",
                payload_ver, expected_ver
            ));
        }
    }

    stop_running_instances();

    let target_dir = install_dir()?;
    let target_exe = target_dir.join("nyxibel.exe");

    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create {}: {}", target_dir.display(), e))?;

    write_exe_atomic(&target_dir, &target_exe, exe_bytes)?;

    finalize_registration(
        &target_dir,
        &target_exe,
        create_start_menu,
        Some(create_desktop),
        Some(enable_autostart),
    )?;

    let verified_ver = installed_version().unwrap_or_default();
    if verified_ver != expected_ver {
        return Err(format!(
            "Post-install version verification failed (expected v{}, found v{}).",
            expected_ver, verified_ver
        ));
    }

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
        // Rename the running binary out of Programs\Nyxibel on the same NTFS volume so Programs\Nyxibel
        // can be removed synchronously without spawning an unsigned `%TEMP%` helper blocked by AppLocker!
        let _ = fs::remove_file(target_dir.join("nyxibel.exe.old"));
        let _ = fs::remove_file(target_dir.join("nyxibel.exe.tmp"));
        if let Some(trash) = removed_trash_exe_path() {
            if let Some(parent) = trash.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::remove_file(&trash);
            let _ = fs::rename(&target_exe, &trash);
        }
        let _ = fs::remove_dir(&target_dir);
    } else if target_dir.exists() {
        cleanup_stale_artifacts(&target_dir);
        for _ in 0..12 {
            if !target_exe.exists() || fs::remove_file(&target_exe).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_dir(&target_dir);
    }

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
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

#[cfg(test)]
mod tests {
    use super::extract_version_from_exe_bytes;

    #[test]
    fn extracts_modern_and_legacy_embedded_binary_versions() {
        let modern = b"\0\0NYXIBEL_VER=0.6.2\0trailing";
        assert_eq!(
            extract_version_from_exe_bytes(modern).as_deref(),
            Some("0.6.2")
        );

        let legacy = b"header === NYXIBEL v0.6.0 SYSTEM SNAPSHOT === footer";
        assert_eq!(
            extract_version_from_exe_bytes(legacy).as_deref(),
            Some("0.6.0")
        );
    }
}
