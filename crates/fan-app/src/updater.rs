use serde::Deserialize;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SW_HIDE, WM_CLOSE,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str =
    "https://api.github.com/repos/ARareUsername/aeris-fan/releases/latest";
const MAX_API_BYTES: usize = 256 * 1024;
const MAX_EXE_BYTES: usize = 25 * 1024 * 1024;
const MIN_EXE_BYTES: usize = 100_000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate,
    Available(ReleaseInfo),
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch_raw = parts.next().unwrap_or("0");
    let patch_str = patch_raw.split('-').next().unwrap_or(patch_raw);
    let patch = patch_str.parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

pub fn parse_github_release(json: &str) -> Result<ReleaseInfo, String> {
    let rel: GithubRelease =
        serde_json::from_str(json).map_err(|e| format!("invalid release JSON: {e}"))?;
    let tag = rel.tag_name.trim().to_string();
    if tag.is_empty() {
        return Err("release tag is empty".into());
    }
    let asset = rel
        .assets
        .into_iter()
        .find(|a| a.name.eq_ignore_ascii_case("aeris-fan.exe") && !a.browser_download_url.is_empty())
        .ok_or_else(|| format!("release {tag} does not contain aeris-fan.exe"))?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    Ok(ReleaseInfo {
        tag,
        version,
        download_url: asset.browser_download_url,
    })
}

pub fn parse_https_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("only https:// URLs are supported: {url}"))?;
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err("URL host is empty".into());
    }
    let (host, port) = match authority.rfind(':') {
        Some(idx) => {
            let p = authority[idx + 1..]
                .parse::<u16>()
                .map_err(|_| format!("invalid port in URL: {url}"))?;
            (authority[..idx].to_string(), p)
        }
        None => (authority.to_string(), 443),
    };
    Ok((host, port, path))
}

struct HInternet(*mut c_void);

impl Drop for HInternet {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn http_get(url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    let (host, port, path) = parse_https_url(url)?;
    let ua = HSTRING::from(format!("aeris-fan/{CURRENT_VERSION}"));
    let host_h = HSTRING::from(&host);
    let path_h = HSTRING::from(&path);

    unsafe {
        let mut session_ptr =
            WinHttpOpen(&ua, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session_ptr.is_null() {
            session_ptr = WinHttpOpen(
                &ua,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if session_ptr.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let session = HInternet(session_ptr);

        let conn_ptr = WinHttpConnect(session.0, &host_h, port, 0);
        if conn_ptr.is_null() {
            return Err(format!("WinHttpConnect({host}) failed"));
        }
        let conn = HInternet(conn_ptr);

        let req_ptr = WinHttpOpenRequest(
            conn.0,
            w!("GET"),
            &path_h,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req_ptr.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }
        let req = HInternet(req_ptr);

        WinHttpSendRequest(req.0, None, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
        if status_code != 200 {
            return Err(format!("HTTP {status_code} from {host}"));
        }

        let mut out = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(req.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
            if avail == 0 {
                break;
            }
            if out.len().saturating_add(avail as usize) > max_bytes {
                return Err("download exceeded size limit".into());
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut read: u32 = 0;
            WinHttpReadData(
                req.0,
                out[start..].as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            out.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }
        Ok(out)
    }
}

pub fn check_latest() -> Result<UpdateCheck, String> {
    let body = http_get(RELEASES_API_URL, MAX_API_BYTES)?;
    let json = String::from_utf8(body).map_err(|e| format!("invalid UTF-8 from GitHub: {e}"))?;
    let rel = parse_github_release(&json)?;
    if is_newer(CURRENT_VERSION, &rel.version) {
        Ok(UpdateCheck::Available(rel))
    } else {
        Ok(UpdateCheck::UpToDate)
    }
}

pub fn download_and_install(release: &ReleaseInfo) -> Result<(), String> {
    let bytes = http_get(&release.download_url, MAX_EXE_BYTES)?;
    if bytes.len() < MIN_EXE_BYTES || !bytes.starts_with(b"MZ") {
        return Err("downloaded file is not a valid Windows executable".into());
    }

    let safe_tag: String = release
        .tag
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let temp_exe = std::env::temp_dir().join(format!("aeris-fan-update-{safe_tag}.exe"));
    std::fs::write(&temp_exe, &bytes)
        .map_err(|e| format!("failed to write update to {}: {e}", temp_exe.display()))?;

    let file_h = HSTRING::from(temp_exe.as_os_str());
    let params_h = HSTRING::from("install");
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file_h.as_ptr()),
        lpParameters: PCWSTR(params_h.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    let launch_res = unsafe { ShellExecuteExW(&mut sei) };
    if let Err(e) = launch_res {
        let _ = std::fs::remove_file(&temp_exe);
        return Err(format!("UAC elevation cancelled or failed: {e}"));
    }

    let mut exit_code: u32 = 1;
    if !sei.hProcess.is_invalid() {
        unsafe {
            let wait = WaitForSingleObject(sei.hProcess, 60_000);
            if wait == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
            } else {
                let _ = CloseHandle(sei.hProcess);
                let _ = std::fs::remove_file(&temp_exe);
                return Err("installer timed out".into());
            }
            let _ = CloseHandle(sei.hProcess);
        }
    }

    let _ = std::fs::remove_file(&temp_exe);
    if exit_code != 0 {
        return Err(format!("installer exited with code {exit_code}"));
    }
    Ok(())
}

pub fn relaunch_user_apps() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("AerisFanTrayWindow"), None) {
            if !hwnd.0.is_null() {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    let exe = crate::service::installed_exe_path();
    let _ = Command::new(&exe)
        .arg("--tray")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let _ = Command::new(&exe)
        .arg("--ui")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(parse_semver("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("0.2.3-beta1"), Some((0, 2, 3)));
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.1.9", "0.2.0"));
        assert!(!is_newer("0.1.1", "v0.1.1"));
        assert!(!is_newer("0.2.0", "v0.1.9"));
    }

    #[test]
    fn parse_github_release_finds_exe_asset() {
        let json = r#"{
            "tag_name": "v0.2.0",
            "assets": [
                { "name": "SHA256SUMS.txt", "browser_download_url": "https://example.com/sums" },
                { "name": "aeris-fan.exe", "browser_download_url": "https://github.com/ARareUsername/aeris-fan/releases/download/v0.2.0/aeris-fan.exe" }
            ]
        }"#;
        let info = parse_github_release(json).unwrap();
        assert_eq!(info.tag, "v0.2.0");
        assert_eq!(info.version, "0.2.0");
        assert!(info.download_url.ends_with("/aeris-fan.exe"));
    }

    #[test]
    fn parse_https_url_extracts_parts() {
        let (h, p, path) =
            parse_https_url("https://api.github.com/repos/ARareUsername/aeris-fan/releases/latest")
                .unwrap();
        assert_eq!(h, "api.github.com");
        assert_eq!(p, 443);
        assert_eq!(path, "/repos/ARareUsername/aeris-fan/releases/latest");

        let (h2, p2, path2) = parse_https_url("https://example.com:8443").unwrap();
        assert_eq!(h2, "example.com");
        assert_eq!(p2, 8443);
        assert_eq!(path2, "/");

        assert!(parse_https_url("http://insecure.example.com/file").is_err());
    }
}
