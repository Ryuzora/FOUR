//! Wi-Fi QR code parser (`WIFI:S:...;T:WPA;P:...;;`) and Windows WLAN API one-click connect.

use std::ffi::c_void;

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO_LIST, WLAN_PROFILE_USER, WlanCloseHandle,
    WlanConnect, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanSetProfile,
    dot11_BSS_type_infrastructure, wlan_connection_mode_profile,
};
use windows::core::PCWSTR;

use crate::logger;

use super::to_wide_null;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiCredentials {
    pub ssid: String,
    pub password: String,
    pub auth_type: String,
}

/// Parses a standard Wi-Fi QR payload (`WIFI:S:<SSID>;T:<WPA|WEP|nopass>;P:<password>;;`).
pub fn parse_wifi_qr(payload: &str) -> Option<WifiCredentials> {
    let body = payload
        .trim()
        .strip_prefix("WIFI:")
        .or_else(|| payload.trim().strip_prefix("wifi:"))?;

    let mut ssid = String::new();
    let mut password = String::new();
    let mut auth_type = "WPA".to_string();

    for field in split_unescaped(body, ';') {
        if let Some(v) = field.strip_prefix("S:") {
            ssid = unescape_wifi(v);
        } else if let Some(v) = field.strip_prefix("P:") {
            password = unescape_wifi(v);
        } else if let Some(v) = field.strip_prefix("T:") {
            auth_type = unescape_wifi(v);
        }
    }

    if ssid.is_empty() {
        return None;
    }

    Some(WifiCredentials {
        ssid,
        password,
        auth_type,
    })
}

/// Registers a per-user Windows WLAN profile and initiates connection to the Wi-Fi network.
pub fn connect_wifi(creds: &WifiCredentials) -> Result<String, String> {
    let xml = build_wlan_profile_xml(creds);
    let xml_w = to_wide_null(&xml);
    let profile_w = to_wide_null(&creds.ssid);

    // SAFETY: Standard Win32 Native WiFi API sequence with proper handle/memory cleanup.
    unsafe {
        let mut negotiated: u32 = 0;
        let mut handle = HANDLE::default();
        let rc = WlanOpenHandle(2, None, &mut negotiated, &mut handle);
        if rc != ERROR_SUCCESS.0 {
            return Err(format!("WlanOpenHandle failed (code {rc})"));
        }

        let result = (|| -> Result<String, String> {
            let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            let rc = WlanEnumInterfaces(handle, None, &mut list_ptr);
            if rc != ERROR_SUCCESS.0 || list_ptr.is_null() {
                return Err("No active Wi-Fi adapter found".to_string());
            }

            let guid = {
                let list = &*list_ptr;
                if list.dwNumberOfItems == 0 {
                    WlanFreeMemory(list_ptr.cast::<c_void>());
                    return Err("No wireless interfaces available".to_string());
                }
                let g = list.InterfaceInfo[0].InterfaceGuid;
                WlanFreeMemory(list_ptr.cast::<c_void>());
                g
            };

            let mut reason_code: u32 = 0;
            let rc = WlanSetProfile(
                handle,
                &guid,
                WLAN_PROFILE_USER,
                PCWSTR(xml_w.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut reason_code,
            );
            if rc != ERROR_SUCCESS.0 {
                return Err(format!(
                    "WlanSetProfile failed (code {rc}, reason {reason_code}) — password copied instead"
                ));
            }

            let params = WLAN_CONNECTION_PARAMETERS {
                wlanConnectionMode: wlan_connection_mode_profile,
                strProfile: PCWSTR(profile_w.as_ptr()),
                pDot11Ssid: std::ptr::null_mut(),
                pDesiredBssidList: std::ptr::null_mut(),
                dot11BssType: dot11_BSS_type_infrastructure,
                dwFlags: 0,
            };

            let rc = WlanConnect(handle, &guid, &params, None);
            if rc != ERROR_SUCCESS.0 {
                return Err(format!("WlanConnect failed (code {rc})"));
            }

            logger::info(&format!("Initiated Wi-Fi connection to '{}'", creds.ssid));
            Ok(format!("Connecting to Wi-Fi '{}'...", creds.ssid))
        })();

        let _ = WlanCloseHandle(handle, None);
        result
    }
}

fn build_wlan_profile_xml(creds: &WifiCredentials) -> String {
    let ssid_xml = escape_xml(&creds.ssid);
    let hex_ssid: String = creds.ssid.bytes().map(|b| format!("{b:02X}")).collect();
    let is_open = creds.auth_type.eq_ignore_ascii_case("nopass") || creds.password.is_empty();

    if is_open {
        format!(
            r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>{ssid_xml}</name>
  <SSIDConfig><SSID><hex>{hex_ssid}</hex><name>{ssid_xml}</name></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>auto</connectionMode>
  <MSM><security><authEncryption>
    <authentication>open</authentication>
    <encryption>none</encryption>
    <useOneX>false</useOneX>
  </authEncryption></security></MSM>
</WLANProfile>"#
        )
    } else {
        let pass_xml = escape_xml(&creds.password);
        format!(
            r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
  <name>{ssid_xml}</name>
  <SSIDConfig><SSID><hex>{hex_ssid}</hex><name>{ssid_xml}</name></SSID></SSIDConfig>
  <connectionType>ESS</connectionType>
  <connectionMode>auto</connectionMode>
  <MSM><security>
    <authEncryption>
      <authentication>WPA2PSK</authentication>
      <encryption>AES</encryption>
      <useOneX>false</useOneX>
    </authEncryption>
    <sharedKey>
      <keyType>passPhrase</keyType>
      <protected>false</protected>
      <keyMaterial>{pass_xml}</keyMaterial>
    </sharedKey>
  </security></MSM>
</WLANProfile>"#
        )
    }
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn split_unescaped(s: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            cur.push('\\');
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn unescape_wifi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_escaped_wifi_qr() {
        let creds = parse_wifi_qr(r"WIFI:S:Home\;Wifi;T:WPA;P:pass\:123;;").unwrap();
        assert_eq!(creds.ssid, "Home;Wifi");
        assert_eq!(creds.auth_type, "WPA");
        assert_eq!(creds.password, "pass:123");

        let open = parse_wifi_qr("WIFI:S:CafeGuest;T:nopass;;").unwrap();
        assert_eq!(open.ssid, "CafeGuest");
        assert!(open.password.is_empty());
        assert!(parse_wifi_qr("https://example.com").is_none());
    }
}
