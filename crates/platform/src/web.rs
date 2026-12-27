//! The only network requests made by Desktop Bar are public updates for this fork.
//! Never use a URL from configuration, a clipboard item, or a release description.
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Networking::WinHttp::*;

pub const REPOSITORY: &str = "k1ri2o/smooth-v2";
pub const MAX_ASSET_SIZE: usize = 40 << 20;
const API: &str = "api.github.com";

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Result<Handle> {
        if p.is_null() {
            Err(Error::from_thread())
        } else {
            Ok(Handle(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub fn release_metadata() -> Result<Vec<u8>> {
    request(API, &format!("/repos/{REPOSITORY}/releases/latest"), 1 << 20, false)
}

pub fn release_asset(id: u64, size: usize) -> Result<Vec<u8>> {
    if id == 0 || !(1..=MAX_ASSET_SIZE).contains(&size) {
        return Err(E_INVALIDARG.into());
    }
    let bytes = request(API, &format!("/repos/{REPOSITORY}/releases/assets/{id}"), size, true)?;
    if bytes.len() != size {
        return Err(E_INVALIDARG.into());
    }
    Ok(bytes)
}

/// GitHub's asset API may give us one signed download URL. Split the host here,
/// then pass it separately to WinHttpConnect. No generic URL parser or redirects.
fn asset_location(location: &str) -> Option<(&'static str, &str)> {
    if !location.bytes().all(|b| b.is_ascii_graphic()) || location.contains(['\\', '#']) {
        return None;
    }
    let rest = location.strip_prefix("https://")?;
    let (host, _) = rest.split_once('/')?;
    let host = match host {
        "release-assets.githubusercontent.com" => "release-assets.githubusercontent.com",
        "objects.githubusercontent.com" => "objects.githubusercontent.com",
        _ => return None,
    };
    let path = &rest[host.len()..];
    let (asset, query) = path.strip_prefix("/github-production-release-asset/")?.split_once('?')?;
    let (repository, file) = asset.split_once('/')?;
    if repository.is_empty() || !repository.bytes().all(|b| b.is_ascii_digit()) || file.is_empty() || !file.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || query.is_empty() {
        return None;
    }
    Some((host, path))
}

fn request(host: &'static str, path: &str, limit: usize, asset_api: bool) -> Result<Vec<u8>> {
    let path = HSTRING::from(path);
    let headers = if asset_api || host != API { "Accept: application/octet-stream\r\n" } else { "Accept: application/vnd.github+json\r\n" };
    let headers: Vec<_> = headers.encode_utf16().collect();
    unsafe {
        // Avoid proxy discovery and implicit authentication. Leave certificate
        // verification and the system's modern TLS defaults intact.
        let s = Handle::new(WinHttpOpen(w!("DesktopBar"), WINHTTP_ACCESS_TYPE_NO_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(s.0, 5000, 5000, 5000, 10000)?;
        let c = Handle::new(WinHttpConnect(s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let r = Handle::new(WinHttpOpenRequest(c.0, w!("GET"), &path, None, None, std::ptr::null(), WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY))?;
        let disabled = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disabled.to_ne_bytes()))?;
        WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()))?;
        WinHttpSendRequest(r.0, Some(&headers), None, 0, 0, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut code as *mut _ as _), &mut n, std::ptr::null_mut())?;
        if code == 302 && asset_api {
            let mut buf = [0u16; 8192];
            let mut n = size_of_val(&buf) as u32;
            WinHttpQueryHeaders(r.0, WINHTTP_QUERY_LOCATION, None, Some(buf.as_mut_ptr().cast()), &mut n, std::ptr::null_mut())?;
            let location = String::from_utf16(&buf[..n as usize / 2]).map_err(|_| Error::from(E_INVALIDARG))?;
            let (host, path) = asset_location(&location).ok_or(E_INVALIDARG)?;
            return request(host, path, limit, false);
        }
        if code != 200 {
            return Err(Error::new(HRESULT(0x8019_0000u32 as i32 | code as i32), format!("HTTP {code}")));
        }
        let start = Instant::now();
        let mut out = Vec::with_capacity(limit);
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(out);
            }
            if n as usize > limit - out.len() || start.elapsed() > Duration::from_secs(90) {
                return Err(E_INVALIDARG.into());
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_signed_github_asset_locations_are_followed() {
        let host = "release-assets.githubusercontent.com";
        let path = "/github-production-release-asset/123/a123-4567?sig=ab%2Bc&other=1";
        let ok = format!("https://{host}{path}");
        assert_eq!(asset_location(&ok), Some((host, path)));
        for invalid in [
            ok.replace("https://", "http://"),
            ok.replace(host, &format!("{host}.example.org")),
            ok.replace(host, &format!("{host}@example.org")),
            ok.replace(host, &format!("user@{host}")),
            ok.replace(host, &format!("{host}:443")),
            ok.replace(host, "github.com"),
            ok.replace("/github-production-release-asset/", "/unrelated/"),
            ok.replace("/123/", "/../"),
            ok.replace("/123/", "/123/%2e%2e/"),
            ok.replace("?", "\\"),
            format!("{ok}\r\nx-another-header: value"),
            format!("{ok}\0"),
            format!("{ok}#fragment"),
        ] {
            assert!(asset_location(&invalid).is_none(), "{invalid:?}");
        }
    }
}
