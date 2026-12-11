use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{GUID, PCWSTR};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection, WlanCloseHandle, WlanConnect, WlanDisconnect,
    WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList, WlanGetProfileList,
    WlanOpenHandle, WlanQueryInterface, WlanScan, WlanSetProfile, DOT11_AUTH_ALGORITHM,
    DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_80211_SHARED_KEY, DOT11_AUTH_ALGO_OWE,
    DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA, DOT11_AUTH_ALGO_WPA3,
    DOT11_AUTH_ALGO_WPA3_ENT, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_AUTH_ALGO_WPA_PSK,
    WLAN_AVAILABLE_NETWORK_CONNECTED, WLAN_AVAILABLE_NETWORK_HAS_PROFILE,
    WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES, WLAN_CONNECTION_PARAMETERS,
    WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_INFO_LIST, WLAN_PROFILE_USER,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WifiSecurity {
    Open,
    Wep,
    Wpa,
    Wpa2,
    Wpa3,
    Enterprise,
    Unknown,
}

impl WifiSecurity {
    pub fn label(self) -> &'static str {
        match self {
            WifiSecurity::Open => "Open",
            WifiSecurity::Wep => "WEP",
            WifiSecurity::Wpa => "WPA",
            WifiSecurity::Wpa2 => "WPA2",
            WifiSecurity::Wpa3 => "WPA3",
            WifiSecurity::Enterprise => "Enterprise",
            WifiSecurity::Unknown => "Secured",
        }
    }

    pub fn needs_passphrase(self) -> bool {
        !matches!(self, WifiSecurity::Open)
    }

    pub fn supports_inline_psk(self) -> bool {
        matches!(
            self,
            WifiSecurity::Open | WifiSecurity::Wpa | WifiSecurity::Wpa2 | WifiSecurity::Wpa3
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WifiIssue {
    None,
    HardwareUnsupported,
    AdapterDisabled,
    LocationPermissionDenied,
    OperationError(String),
}

#[derive(Clone, Debug)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_pct: u8,
    pub security: WifiSecurity,
    pub connected: bool,
    pub saved_profile: Option<String>,
    pub connectable: bool,
}

#[derive(Clone, Debug)]
pub struct WifiSnapshot {
    pub hardware_present: bool,
    pub radio_on: bool,
    pub radio_busy: bool,
    pub connected: bool,
    pub connected_ssid: Option<String>,
    pub connected_signal: Option<u8>,
    pub adapter_name: Option<String>,
    pub networks: Vec<WifiNetwork>,
    pub scanning: bool,
    pub connecting_ssid: Option<String>,
    pub issue: WifiIssue,
    pub status_note: Option<String>,
}

impl Default for WifiSnapshot {
    fn default() -> Self {
        Self {
            hardware_present: false,
            radio_on: false,
            radio_busy: false,
            connected: false,
            connected_ssid: None,
            connected_signal: None,
            adapter_name: None,
            networks: Vec::new(),
            scanning: false,
            connecting_ssid: None,
            issue: WifiIssue::None,
            status_note: None,
        }
    }
}

fn classify_security(sec_enabled: bool, auth: DOT11_AUTH_ALGORITHM) -> WifiSecurity {
    if !sec_enabled || auth == DOT11_AUTH_ALGO_80211_OPEN || auth == DOT11_AUTH_ALGO_OWE {
        return WifiSecurity::Open;
    }
    if auth == DOT11_AUTH_ALGO_WPA3_SAE {
        WifiSecurity::Wpa3
    } else if auth == DOT11_AUTH_ALGO_RSNA_PSK {
        WifiSecurity::Wpa2
    } else if auth == DOT11_AUTH_ALGO_WPA_PSK {
        WifiSecurity::Wpa
    } else if auth == DOT11_AUTH_ALGO_80211_SHARED_KEY {
        WifiSecurity::Wep
    } else if auth == DOT11_AUTH_ALGO_RSNA
        || auth == DOT11_AUTH_ALGO_WPA
        || auth == DOT11_AUTH_ALGO_WPA3
        || auth == DOT11_AUTH_ALGO_WPA3_ENT
    {
        WifiSecurity::Enterprise
    } else {
        WifiSecurity::Unknown
    }
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// Escapes special XML characters safely (used for SSID & temporary profile XML; never logged).
pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds a standard Windows `WLANProfile` v1 XML document for `WlanSetProfile`.
/// Passphrase is kept transiently in memory and immediately zeroed by caller.
pub fn build_wlan_profile_xml(
    ssid: &str,
    security: WifiSecurity,
    passphrase: Option<&str>,
) -> Result<String, String> {
    let ssid_bytes = ssid.as_bytes();
    if ssid_bytes.is_empty() || ssid_bytes.len() > 32 {
        return Err(String::from("Invalid Wi-Fi network name"));
    }
    let mut hex = String::with_capacity(ssid_bytes.len() * 2);
    for b in ssid_bytes {
        hex.push_str(&format!("{:02X}", b));
    }
    let ssid_esc = xml_escape(ssid);

    let security_xml = match security {
        WifiSecurity::Open => String::from(
            "<authEncryption>\
                <authentication>open</authentication>\
                <encryption>none</encryption>\
                <useOneX>false</useOneX>\
             </authEncryption>",
        ),
        WifiSecurity::Wpa | WifiSecurity::Wpa2 | WifiSecurity::Wpa3 => {
            let pass = passphrase.unwrap_or("");
            if pass.len() < 8 || pass.len() > 63 {
                return Err(String::from("Wi-Fi password must be 8–63 characters"));
            }
            let auth_tag = match security {
                WifiSecurity::Wpa3 => "WPA3SAE",
                WifiSecurity::Wpa => "WPAPSK",
                _ => "WPA2PSK",
            };
            let pass_esc = xml_escape(pass);
            format!(
                "<authEncryption>\
                    <authentication>{}</authentication>\
                    <encryption>AES</encryption>\
                    <useOneX>false</useOneX>\
                 </authEncryption>\
                 <sharedKey>\
                    <keyType>passPhrase</keyType>\
                    <protected>false</protected>\
                    <keyMaterial>{}</keyMaterial>\
                 </sharedKey>",
                auth_tag, pass_esc
            )
        }
        WifiSecurity::Enterprise => {
            return Err(String::from(
                "Enterprise (802.1X) networks require Windows Wi-Fi Settings",
            ));
        }
        _ => {
            return Err(String::from(
                "Unsupported security type — connect via More Wi-Fi Settings",
            ));
        }
    };

    Ok(format!(
        "<?xml version=\"1.0\"?>\
         <WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
             <name>{}</name>\
             <SSIDConfig>\
                 <SSID>\
                     <hex>{}</hex>\
                     <name>{}</name>\
                 </SSID>\
             </SSIDConfig>\
             <connectionType>ESS</connectionType>\
             <connectionMode>auto</connectionMode>\
             <MSM>\
                 <security>{}</security>\
             </MSM>\
         </WLANProfile>",
        ssid_esc, hex, ssid_esc, security_xml
    ))
}

fn zeroize_string(mut s: String) {
    unsafe {
        let bytes = s.as_bytes_mut();
        for b in bytes.iter_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
}

/// Reads Wi-Fi hardware radio state via WinRT `Radio` (non-admin; works even when Location is OFF).
fn query_wifi_radio_info() -> (bool, bool, Option<String>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Ok(op) = Radio::GetRadiosAsync() else {
        return (false, false, None);
    };
    let Ok(radios) = op.get() else {
        return (false, false, None);
    };
    let n = radios.Size().unwrap_or(0);
    for i in 0..n {
        if let Ok(r) = radios.GetAt(i) {
            if r.Kind().ok() == Some(RadioKind::WiFi) {
                let on = r.State().ok() == Some(RadioState::On);
                let name = r.Name().ok().map(|h| h.to_string());
                return (true, on, name);
            }
        }
    }
    (false, false, None)
}

/// Reads live active WLAN SSID & Signal Bars via WinRT `NetworkInformation`
/// (works non-admin even on Windows 11 24H2/25H2 when Location Services is disabled).
fn query_active_wlan_netinfo() -> (Option<String>, Option<u8>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let Ok(prof) = NetworkInformation::GetInternetConnectionProfile() else {
        return (None, None);
    };
    let is_wlan = prof.IsWlanConnectionProfile().unwrap_or(false);
    if !is_wlan {
        return (None, None);
    }
    let ssid = prof
        .WlanConnectionProfileDetails()
        .ok()
        .and_then(|d| d.GetConnectedSsid().ok())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            prof.ProfileName()
                .ok()
                .map(|s| s.to_string())
                .filter(|s| !s.trim().is_empty())
        });
    let sig_pct = prof
        .GetSignalBars()
        .ok()
        .and_then(|r| r.Value().ok())
        .map(|bars| ((bars as u16) * 20).min(100) as u8);
    (ssid, sig_pct)
}

/// Toggles the PC's Wi-Fi Radio ON or OFF cleanly via WinRT `Radio` (zero admin).
pub fn set_wifi_radio_enabled_worker(enable: bool) -> Result<WifiSnapshot, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    if let Ok(op) = Radio::RequestAccessAsync() {
        if let Ok(st) = op.get() {
            if st != RadioAccessStatus::Allowed {
                return Err(format!("Windows denied Wi-Fi radio control ({:?})", st));
            }
        }
    }
    let radios = Radio::GetRadiosAsync()
        .map_err(|_| String::from("Failed to query Wi-Fi radio"))?
        .get()
        .map_err(|_| String::from("Failed to read Wi-Fi radio list"))?;

    let target = if enable {
        RadioState::On
    } else {
        RadioState::Off
    };
    let mut found = false;
    let n = radios.Size().unwrap_or(0);
    for i in 0..n {
        if let Ok(r) = radios.GetAt(i) {
            if r.Kind().ok() == Some(RadioKind::WiFi) {
                found = true;
                if let Ok(op) = r.SetStateAsync(target) {
                    match op.get() {
                        Ok(RadioAccessStatus::Allowed) => {}
                        Ok(denied) => {
                            return Err(format!("Wi-Fi toggle blocked ({:?})", denied));
                        }
                        Err(e) => return Err(format!("Wi-Fi toggle error: {}", e.message())),
                    }
                }
            }
        }
    }
    if !found {
        return Err(String::from("Wi-Fi adapter not detected"));
    }
    thread::sleep(Duration::from_millis(if enable { 550 } else { 250 }));
    Ok(query_wifi_snapshot_worker(enable))
}

unsafe fn open_first_wlan_interface() -> Result<(HANDLE, GUID, String, bool), u32> {
    let mut neg_ver = 0u32;
    let mut handle = HANDLE::default();
    let err = WlanOpenHandle(2, None, &mut neg_ver, &mut handle);
    if err != 0 {
        return Err(err);
    }
    let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
    let err = WlanEnumInterfaces(handle, None, &mut list_ptr);
    if err != 0 || list_ptr.is_null() {
        let _ = WlanCloseHandle(handle, None);
        return Err(if err != 0 { err } else { 1168 }); // ERROR_NOT_FOUND
    }
    let count = (*list_ptr).dwNumberOfItems as usize;
    if count == 0 {
        WlanFreeMemory(list_ptr as *const c_void);
        let _ = WlanCloseHandle(handle, None);
        return Err(1168);
    }
    let items = std::slice::from_raw_parts((*list_ptr).InterfaceInfo.as_ptr(), count);
    // Prefer a connected interface if multiple exist
    let chosen = items
        .iter()
        .find(|i| i.isState == wlan_interface_state_connected)
        .unwrap_or(&items[0]);
    let guid = chosen.InterfaceGuid;
    let desc = wide_buf_to_string(&chosen.strInterfaceDescription);
    let is_conn = chosen.isState == wlan_interface_state_connected;
    WlanFreeMemory(list_ptr as *const c_void);
    Ok((handle, guid, desc, is_conn))
}

/// Queries live Wi-Fi adapter state, active connection, and (when permitted) nearby networks.
/// Designed to run exclusively on a background worker thread when the Wi-Fi tab is opened/refreshed.
pub fn query_wifi_snapshot_worker(trigger_scan: bool) -> WifiSnapshot {
    let (radio_present, radio_on, radio_name) = query_wifi_radio_info();
    let (netinfo_ssid, netinfo_sig) = query_active_wlan_netinfo();

    let mut snap = WifiSnapshot {
        hardware_present: radio_present,
        radio_on,
        connected: netinfo_ssid.is_some(),
        connected_ssid: netinfo_ssid.clone(),
        connected_signal: netinfo_sig,
        adapter_name: radio_name,
        ..Default::default()
    };

    unsafe {
        let (handle, guid, desc, iface_connected) = match open_first_wlan_interface() {
            Ok(v) => v,
            Err(code) => {
                if !snap.hardware_present {
                    snap.issue = WifiIssue::HardwareUnsupported;
                } else if !snap.radio_on {
                    snap.issue = WifiIssue::AdapterDisabled;
                } else if code == ERROR_ACCESS_DENIED.0 {
                    snap.issue = WifiIssue::LocationPermissionDenied;
                } else {
                    snap.issue = WifiIssue::OperationError(format!(
                        "WLAN service unavailable (code {})",
                        code
                    ));
                }
                return snap;
            }
        };

        snap.hardware_present = true;
        if !desc.is_empty() {
            snap.adapter_name = Some(desc);
        }

        // If Radio API wasn't available on an older driver, infer radio_on from interface state
        if !radio_present {
            snap.radio_on = true;
        }
        if !snap.radio_on {
            snap.connected = false;
            snap.connected_ssid = None;
            snap.connected_signal = None;
            snap.issue = WifiIssue::AdapterDisabled;
            let _ = WlanCloseHandle(handle, None);
            return snap;
        }

        // Query active WLAN attributes via wlanapi (falls back cleanly to NetworkInformation on Win11 Location block)
        if iface_connected {
            snap.connected = true;
            let mut data_size = 0u32;
            let mut data_ptr: *mut c_void = std::ptr::null_mut();
            let qerr = WlanQueryInterface(
                handle,
                &guid,
                wlan_intf_opcode_current_connection,
                None,
                &mut data_size,
                &mut data_ptr,
                None,
            );
            if qerr == 0 && !data_ptr.is_null() {
                let attrs = &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES);
                let raw_ssid = &attrs.wlanAssociationAttributes.dot11Ssid;
                let len = (raw_ssid.uSSIDLength as usize).min(32);
                if len > 0 {
                    let s = String::from_utf8_lossy(&raw_ssid.ucSSID[..len]).to_string();
                    if !s.trim().is_empty() {
                        snap.connected_ssid = Some(s);
                    }
                }
                let q = attrs.wlanAssociationAttributes.wlanSignalQuality.min(100) as u8;
                snap.connected_signal = Some(q);
                WlanFreeMemory(data_ptr);
            }
        }

        // Read saved profile names (best effort)
        let mut saved_profiles: HashSet<String> = HashSet::new();
        let mut prof_list: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        if WlanGetProfileList(handle, &guid, None, &mut prof_list) == 0 && !prof_list.is_null() {
            let pcnt = (*prof_list).dwNumberOfItems as usize;
            let pitems = std::slice::from_raw_parts((*prof_list).ProfileInfo.as_ptr(), pcnt);
            for p in pitems {
                let name = wide_buf_to_string(&p.strProfileName);
                if !name.is_empty() {
                    saved_profiles.insert(name);
                }
            }
            WlanFreeMemory(prof_list as *const c_void);
        }

        if trigger_scan {
            let scan_err = WlanScan(handle, &guid, None, None, None);
            if scan_err == 0 {
                thread::sleep(Duration::from_millis(450));
            }
        }

        let mut net_list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        let nerr = WlanGetAvailableNetworkList(handle, &guid, 0, None, &mut net_list);
        if nerr == ERROR_ACCESS_DENIED.0 {
            snap.issue = WifiIssue::LocationPermissionDenied;
            let _ = WlanCloseHandle(handle, None);
            return snap;
        }
        if nerr != 0 || net_list.is_null() {
            snap.issue = WifiIssue::OperationError(format!(
                "Could not list Wi-Fi networks (error {})",
                nerr
            ));
            let _ = WlanCloseHandle(handle, None);
            return snap;
        }

        let count = (*net_list).dwNumberOfItems as usize;
        let items = std::slice::from_raw_parts((*net_list).Network.as_ptr(), count);
        let mut dedup: HashMap<String, WifiNetwork> = HashMap::new();

        for item in items {
            let len = (item.dot11Ssid.uSSIDLength as usize).min(32);
            if len == 0 {
                continue;
            }
            let ssid = String::from_utf8_lossy(&item.dot11Ssid.ucSSID[..len])
                .trim()
                .to_string();
            if ssid.is_empty() {
                continue;
            }
            let sig = item.wlanSignalQuality.min(100) as u8;
            let sec = classify_security(
                item.bSecurityEnabled.as_bool(),
                item.dot11DefaultAuthAlgorithm,
            );
            let is_conn = (item.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0
                || snap
                    .connected_ssid
                    .as_deref()
                    .is_some_and(|c| c == ssid);
            let prof_name = wide_buf_to_string(&item.strProfileName);
            let saved = if (item.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0
                && !prof_name.is_empty()
            {
                Some(prof_name)
            } else if saved_profiles.contains(&ssid) {
                Some(ssid.clone())
            } else {
                None
            };
            let connectable = item.bNetworkConnectable.as_bool();

            dedup
                .entry(ssid.clone())
                .and_modify(|e| {
                    e.signal_pct = e.signal_pct.max(sig);
                    e.connected |= is_conn;
                    if e.saved_profile.is_none() {
                        e.saved_profile = saved.clone();
                    }
                    e.connectable |= connectable;
                })
                .or_insert(WifiNetwork {
                    ssid,
                    signal_pct: sig,
                    security: sec,
                    connected: is_conn,
                    saved_profile: saved,
                    connectable,
                });
        }
        WlanFreeMemory(net_list as *const c_void);
        let _ = WlanCloseHandle(handle, None);

        let mut list: Vec<WifiNetwork> = dedup.into_values().collect();
        list.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| b.saved_profile.is_some().cmp(&a.saved_profile.is_some()))
                .then_with(|| b.signal_pct.cmp(&a.signal_pct))
                .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
        });
        snap.networks = list;
        snap.issue = WifiIssue::None;
    }

    snap
}

/// Connects to an open, saved, or password-protected Wi-Fi network natively via `wlanapi.dll`.
/// Never logs or stores plaintext passwords; Windows DPAPI-encrypts registered profiles.
pub fn connect_wifi_network_worker(
    ssid: &str,
    security: WifiSecurity,
    saved_profile: Option<&str>,
    passphrase: Option<&str>,
    cancel: &AtomicBool,
) -> Result<WifiSnapshot, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let (handle, guid, _, _) = open_first_wlan_interface().map_err(|code| {
            if code == ERROR_ACCESS_DENIED.0 {
                String::from("Windows Location permission required to connect")
            } else {
                format!("Wi-Fi adapter unavailable (error {})", code)
            }
        })?;

        let profile_to_use = if let Some(existing) = saved_profile {
            if passphrase.is_none() || passphrase.is_some_and(|p| p.is_empty()) {
                existing.to_string()
            } else {
                let xml = build_wlan_profile_xml(ssid, security, passphrase)?;
                let wide: Vec<u16> = xml.encode_utf16().chain(std::iter::once(0)).collect();
                let mut reason = 0u32;
                let mut err = WlanSetProfile(
                    handle,
                    &guid,
                    WLAN_PROFILE_USER,
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    true,
                    None,
                    &mut reason,
                );
                if err != 0 {
                    err = WlanSetProfile(
                        handle,
                        &guid,
                        0,
                        PCWSTR(wide.as_ptr()),
                        PCWSTR::null(),
                        true,
                        None,
                        &mut reason,
                    );
                }
                zeroize_string(xml);
                if err != 0 {
                    let _ = WlanCloseHandle(handle, None);
                    return Err(format!(
                        "Could not register Wi-Fi profile (err={}, reason={})",
                        err, reason
                    ));
                }
                ssid.to_string()
            }
        } else {
            let xml = build_wlan_profile_xml(ssid, security, passphrase)?;
            let wide: Vec<u16> = xml.encode_utf16().chain(std::iter::once(0)).collect();
            let mut reason = 0u32;
            let mut err = WlanSetProfile(
                handle,
                &guid,
                WLAN_PROFILE_USER,
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut reason,
            );
            if err != 0 {
                err = WlanSetProfile(
                    handle,
                    &guid,
                    0,
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    true,
                    None,
                    &mut reason,
                );
            }
            zeroize_string(xml);
            if err != 0 {
                let _ = WlanCloseHandle(handle, None);
                return Err(format!(
                    "Could not register Wi-Fi profile (err={}, reason={})",
                    err, reason
                ));
            }
            ssid.to_string()
        };

        let prof_w: Vec<u16> = profile_to_use
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(prof_w.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };

        let cerr = WlanConnect(handle, &guid, &params, None);
        if cerr != 0 {
            let _ = WlanCloseHandle(handle, None);
            return Err(format!("Wi-Fi connect failed (error {})", cerr));
        }

        // Wait up to 8 seconds for Windows to confirm connection (honoring user Cancel)
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut confirmed = false;
        while Instant::now() < deadline {
            if cancel.load(Ordering::Relaxed) {
                let _ = WlanDisconnect(handle, &guid, None);
                let _ = WlanCloseHandle(handle, None);
                return Err(String::from("Connection cancelled"));
            }
            let (cur_ssid, _) = query_active_wlan_netinfo();
            if cur_ssid.as_deref() == Some(ssid) {
                confirmed = true;
                break;
            }
            let mut data_size = 0u32;
            let mut data_ptr: *mut c_void = std::ptr::null_mut();
            if WlanQueryInterface(
                handle,
                &guid,
                wlan_intf_opcode_current_connection,
                None,
                &mut data_size,
                &mut data_ptr,
                None,
            ) == 0
                && !data_ptr.is_null()
            {
                let attrs = &*(data_ptr as *const WLAN_CONNECTION_ATTRIBUTES);
                let len = (attrs.wlanAssociationAttributes.dot11Ssid.uSSIDLength as usize).min(32);
                let cur = String::from_utf8_lossy(
                    &attrs.wlanAssociationAttributes.dot11Ssid.ucSSID[..len],
                );
                let st = attrs.isState;
                WlanFreeMemory(data_ptr);
                if st == wlan_interface_state_connected && cur == ssid {
                    confirmed = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(250));
        }
        let _ = WlanCloseHandle(handle, None);

        let mut snap = query_wifi_snapshot_worker(false);
        if confirmed || snap.connected_ssid.as_deref() == Some(ssid) {
            snap.status_note = Some(format!("Connected to {}", ssid));
            Ok(snap)
        } else {
            Err(String::from(
                "Connection timed out or password rejected by network",
            ))
        }
    }
}

/// Disconnects the current Wi-Fi network cleanly.
pub fn disconnect_wifi_worker() -> Result<WifiSnapshot, String> {
    unsafe {
        let (handle, guid, _, _) = open_first_wlan_interface()
            .map_err(|code| format!("Wi-Fi adapter unavailable (error {})", code))?;
        let derr = WlanDisconnect(handle, &guid, None);
        let _ = WlanCloseHandle(handle, None);
        if derr != 0 {
            return Err(format!("Disconnect failed (error {})", derr));
        }
    }
    thread::sleep(Duration::from_millis(300));
    let mut snap = query_wifi_snapshot_worker(false);
    snap.status_note = Some(String::from("Disconnected from Wi-Fi"));
    Ok(snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_handles_special_chars() {
        assert_eq!(xml_escape("A&B<C>\"'"), "A&amp;B&lt;C&gt;&quot;&apos;");
    }

    #[test]
    fn build_open_and_wpa2_profiles_succeed_and_validate_len() {
        let open_xml = build_wlan_profile_xml("Cafe_WiFi", WifiSecurity::Open, None).unwrap();
        assert!(open_xml.contains("<authentication>open</authentication>"));
        assert!(open_xml.contains("<name>Cafe_WiFi</name>"));

        let wpa2_xml =
            build_wlan_profile_xml("Home&Net", WifiSecurity::Wpa2, Some("secret1234")).unwrap();
        assert!(wpa2_xml.contains("<authentication>WPA2PSK</authentication>"));
        assert!(wpa2_xml.contains("Home&amp;Net"));
        assert!(wpa2_xml.contains("<keyMaterial>secret1234</keyMaterial>"));

        assert!(build_wlan_profile_xml("Home", WifiSecurity::Wpa2, Some("short")).is_err());
        assert!(build_wlan_profile_xml("", WifiSecurity::Open, None).is_err());
        assert!(
            build_wlan_profile_xml("Corp", WifiSecurity::Enterprise, Some("12345678")).is_err()
        );
    }

    #[test]
    fn security_classification_is_accurate() {
        assert_eq!(
            classify_security(false, DOT11_AUTH_ALGO_80211_OPEN),
            WifiSecurity::Open
        );
        assert_eq!(
            classify_security(true, DOT11_AUTH_ALGO_RSNA_PSK),
            WifiSecurity::Wpa2
        );
        assert_eq!(
            classify_security(true, DOT11_AUTH_ALGO_WPA3_SAE),
            WifiSecurity::Wpa3
        );
        assert_eq!(
            classify_security(true, DOT11_AUTH_ALGO_RSNA),
            WifiSecurity::Enterprise
        );
    }
}
