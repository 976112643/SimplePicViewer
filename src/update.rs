//! 更新检查与安装包下载。
//!
//! - 通过系统自带 WinHTTP 访问 Gitee / GitHub 的公开 Releases API（不引入第三方网络库）；
//! - 版本号统一按 `YYYYMMDDNN`（8 位日期 + 2 位当日版数）比较，兼容旧格式 `YYYYMMDD-N` 与 `v` 前缀；
//! - 优先选择带 `SimplePicViewer-Setup-*.exe` 资产的新版本，没有资产时退化为打开
//!   对应发行版页面；两个仓库都不可用或没有 Release 时，回退读取仓库根目录 VERSION。

use serde_json::Value;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;

pub const GITEE_REPO: &str = "id0911/SimplePicViewer";
pub const GITHUB_REPO: &str = "976112643/SimplePicViewer";
pub const GITEE_REPO_PAGE: &str = "https://gitee.com/id0911/SimplePicViewer";
pub const GITHUB_REPO_PAGE: &str = "https://github.com/976112643/SimplePicViewer";
pub const GITEE_RELEASES_PAGE: &str = "https://gitee.com/id0911/SimplePicViewer/releases";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/976112643/SimplePicViewer/releases";

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    /// 统一格式版本号：`YYYYMMDDNN`（8 位日期 + 2 位当日版数）
    pub version: String,
    /// `Gitee` / `GitHub`
    pub source: String,
    /// 发行版页面
    pub page_url: String,
    /// 安装包资产直链（可能没有）
    pub asset_url: Option<String>,
    pub asset_name: Option<String>,
    /// 发行说明摘要
    pub notes: String,
}

pub enum UpdateEvent {
    Checked(Result<Option<UpdateInfo>, String>),
    DownloadProgress { downloaded: u64, total: Option<u64> },
    Downloaded(Result<PathBuf, String>),
}

/// 检查是否有比 `current` 更新的版本。
/// - `Ok(None)`：已是最新；
/// - `Ok(Some(info))`：发现更新（可能带安装包直链，也可能只能打开发行版页）；
/// - `Err`：所有来源都不可用。
pub fn check_latest(current: &str) -> Result<Option<UpdateInfo>, String> {
    let mut candidates: Vec<UpdateInfo> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut any_ok = false;

    // 1) Gitee Releases
    match fetch_gitee_latest() {
        Ok(opt) => {
            any_ok = true;
            if let Some(info) = opt {
                candidates.push(info);
            }
        }
        Err(e) => errors.push(format!("Gitee Releases：{e}")),
    }

    // 2) GitHub Releases
    match fetch_github_latest() {
        Ok(opt) => {
            any_ok = true;
            if let Some(info) = opt {
                candidates.push(info);
            }
        }
        Err(e) => errors.push(format!("GitHub Releases：{e}")),
    }

    // 3) 仓库根目录 VERSION（Release 尚未发新包时也能提示有新版本）
    if let Ok(text) = http_get_text(
        "gitee.com",
        &format!("/{GITEE_REPO}/raw/master/VERSION"),
        "text/plain",
    ) {
        if let Some(version) = normalize_version(text.trim()) {
            any_ok = true;
            candidates.push(UpdateInfo {
                version,
                source: "Gitee".into(),
                page_url: GITEE_RELEASES_PAGE.into(),
                asset_url: None,
                asset_name: None,
                notes: String::new(),
            });
        }
    }
    if let Ok(text) = http_get_text(
        "raw.githubusercontent.com",
        &format!("/{GITHUB_REPO}/master/VERSION"),
        "text/plain",
    ) {
        if let Some(version) = normalize_version(text.trim()) {
            any_ok = true;
            candidates.push(UpdateInfo {
                version,
                source: "GitHub".into(),
                page_url: GITHUB_RELEASES_PAGE.into(),
                asset_url: None,
                asset_name: None,
                notes: String::new(),
            });
        }
    }

    let mut best: Option<UpdateInfo> = None;
    for c in candidates {
        if !version_newer(&c.version, current) {
            continue;
        }
        let replace = match &best {
            None => true,
            Some(b) => match version_cmp(&c.version, &b.version) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Equal => b.asset_url.is_none() && c.asset_url.is_some(),
                std::cmp::Ordering::Less => false,
            },
        };
        if replace {
            best = Some(c);
        }
    }
    if let Some(info) = best {
        return Ok(Some(info));
    }
    if any_ok {
        return Ok(None);
    }
    Err(if errors.is_empty() {
        "无法连接到更新服务器".into()
    } else {
        errors.join("；")
    })
}

fn fetch_gitee_latest() -> Result<Option<UpdateInfo>, String> {
    let body = http_get_text(
        "gitee.com",
        &format!("/api/v5/repos/{GITEE_REPO}/releases/latest"),
        "application/json",
    )?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("返回内容无法解析（{e}）"))?;
    Ok(parse_release(&v, "Gitee", GITEE_RELEASES_PAGE))
}

fn fetch_github_latest() -> Result<Option<UpdateInfo>, String> {
    let body = http_get_text(
        "api.github.com",
        &format!("/repos/{GITHUB_REPO}/releases/latest"),
        "application/vnd.github+json",
    )?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("返回内容无法解析（{e}）"))?;
    Ok(parse_release(&v, "GitHub", GITHUB_RELEASES_PAGE))
}

fn parse_release(v: &Value, source: &str, fallback_page: &str) -> Option<UpdateInfo> {
    let tag = v
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
    let version = normalize_version(&tag).or_else(|| normalize_version(name))?;
    let page_url = v
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if tag.is_empty() {
                fallback_page.to_string()
            } else if source == "GitHub" {
                format!("{GITHUB_RELEASES_PAGE}/tag/{tag}")
            } else {
                format!("{GITEE_RELEASES_PAGE}/tag/{tag}")
            }
        });
    let (asset_url, asset_name) = find_installer_asset(v.get("assets").and_then(Value::as_array));
    let notes: String = v
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect();
    Some(UpdateInfo {
        version,
        source: source.to_string(),
        page_url,
        asset_url,
        asset_name,
        notes,
    })
}

fn find_installer_asset(assets: Option<&Vec<Value>>) -> (Option<String>, Option<String>) {
    let Some(assets) = assets else {
        return (None, None);
    };
    let mut fallback: Option<(String, String)> = None;
    for a in assets {
        let name = a.get("name").and_then(Value::as_str).unwrap_or("");
        let url = a
            .get("browser_download_url")
            .or_else(|| a.get("download_url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".exe") && lower.starts_with("simplepicviewer-setup-") {
            return (Some(url.to_string()), Some(name.to_string()));
        }
        if fallback.is_none() && lower.ends_with(".exe") && lower.contains("setup") {
            fallback = Some((url.to_string(), name.to_string()));
        }
    }
    match fallback {
        Some((u, n)) => (Some(u), Some(n)),
        None => (None, None),
    }
}

/// 解析版本号并规范化为 `YYYYMMDDNN`：
/// - 新格式：`YYYYMMDDNN`（10 位纯数字，8 位日期 + 2 位当日版数）；
/// - 兼容旧格式：`YYYYMMDD-N`；
/// - 兼容 `v` 前缀；`0.1.0` 这类旧 semver 忽略。
pub fn normalize_version(s: &str) -> Option<String> {
    let t = s.trim().trim_start_matches(['v', 'V']).trim();
    let (date, seq) = version_key(t)?;
    Some(format!("{date:08}{seq:02}"))
}

fn version_key(s: &str) -> Option<(u32, u32)> {
    let t = s.trim().trim_start_matches(['v', 'V']).trim();
    if let Some((left, right)) = t.split_once('-') {
        // 旧格式 YYYYMMDD-N（同时兼容 2026.12.30-3 这种带点写法）
        let digits: String = left.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() != 8 || left.chars().any(|c| !c.is_ascii_digit() && c != '.') {
            return None;
        }
        let date: u32 = digits.parse().ok()?;
        let d: String = right.chars().take_while(|c| c.is_ascii_digit()).collect();
        let seq = if d.is_empty() { 0 } else { d.parse().ok()? };
        return Some((date, seq));
    }
    // 新格式 YYYYMMDDNN：必须为纯数字且至少 10 位（8 位日期 + 至少 2 位序号）；
    // 旧 semver（0.1.0）含点号，直接忽略。
    if t.len() < 10 || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let date: u32 = t[..8].parse().ok()?;
    let seq: u32 = t[8..].parse().ok()?;
    Some((date, seq))
}

fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    match (version_key(a), version_key(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

pub fn version_newer(candidate: &str, current: &str) -> bool {
    version_cmp(candidate, current) == std::cmp::Ordering::Greater
}

pub fn download_dir() -> PathBuf {
    std::env::temp_dir().join("SimplePicViewer-Update")
}

/// 下载安装包到临时目录；同名文件安全覆盖（先写 `.part` 再改名）。
pub fn download_file(
    url: &str,
    file_name: &str,
    progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf, String> {
    let dir = download_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建更新目录：{e}"))?;
    let safe_name: String = file_name
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let name = if safe_name.to_ascii_lowercase().ends_with(".exe") {
        safe_name
    } else {
        format!("SimplePicViewer-Setup-{}.exe", crate::APP_VERSION)
    };
    let final_path = dir.join(name);
    let part_path = final_path.with_extension("exe.part");
    let f = File::create(&part_path).map_err(|e| format!("无法写入更新文件：{e}"))?;
    let res = http_download_to(url, f, progress);
    match res {
        Ok(bytes) => {
            if bytes < 1024 {
                let _ = std::fs::remove_file(&part_path);
                return Err("下载的安装包异常（文件过小）".into());
            }
            std::fs::rename(&part_path, &final_path)
                .map_err(|e| format!("保存安装包失败：{e}"))?;
            Ok(final_path)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part_path);
            Err(e)
        }
    }
}

// ---------------- WinHTTP 最小封装 ----------------

type Handle = *mut c_void;

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(
        psz_agent: *const u16,
        dw_access_type: u32,
        psz_proxy: *const u16,
        psz_proxy_bypass: *const u16,
        dw_flags: u32,
    ) -> Handle;
    fn WinHttpConnect(
        h_session: Handle,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> Handle;
    fn WinHttpOpenRequest(
        h_connect: Handle,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> Handle;
    fn WinHttpSetTimeouts(
        h_internet: Handle,
        dw_resolve_timeout: i32,
        dw_connect_timeout: i32,
        dw_send_timeout: i32,
        dw_receive_timeout: i32,
    ) -> i32;
    fn WinHttpSetOption(
        h_internet: Handle,
        dw_option: u32,
        lp_buffer: *mut c_void,
        dw_buffer_length: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        h_request: Handle,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *mut c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: Handle, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        h_request: Handle,
        dw_info_level: u32,
        pwsz_name: *const u16,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut u32,
        lpdw_index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(h_request: Handle, lpdw_number_of_bytes_available: *mut u32) -> i32;
    fn WinHttpReadData(
        h_request: Handle,
        lp_buffer: *mut c_void,
        dw_number_of_bytes_to_read: u32,
        lpdw_number_of_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: Handle) -> i32;
}

struct WinHandle(Handle);
impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn host_path(url: &str) -> Result<(bool, String, String), String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("不支持的更新地址".into());
    };
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return Err("更新地址缺少主机名".into());
    }
    Ok((secure, host.to_string(), path.to_string()))
}

fn open_https_request(
    url: &str,
    accept: &str,
) -> Result<(WinHandle, WinHandle, WinHandle), String> {
    let (secure, host, path) = host_path(url)?;
    let agent = wide("SimplePicViewer-update");
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            0, // WINHTTP_ACCESS_TYPE_DEFAULT_PROXY / PRECONFIG
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(format!("WinHttpOpen 失败（{}）", std::io::Error::last_os_error()));
    }
    let session = WinHandle(session);
    unsafe {
        WinHttpSetTimeouts(session.0, 6000, 10000, 15000, 20000);
    }
    let host_w = wide(&host);
    let port = if secure { 443 } else { 80 };
    let connect = unsafe { WinHttpConnect(session.0, host_w.as_ptr(), port, 0) };
    if connect.is_null() {
        return Err(format!("WinHttpConnect 失败（{}）", std::io::Error::last_os_error()));
    }
    let connect = WinHandle(connect);
    let verb = wide("GET");
    let path_w = wide(&path);
    let mut flags = 0u32;
    if secure {
        flags |= 0x0080_0000; // WINHTTP_FLAG_SECURE
    }
    let req = unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if req.is_null() {
        return Err(format!("WinHttpOpenRequest 失败（{}）", std::io::Error::last_os_error()));
    }
    let req = WinHandle(req);
    // 自动跟随重定向（Gitee 下载链接与 GitHub assets 都会 302）
    let mut redirect: u32 = 2; // WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS
    unsafe {
        WinHttpSetOption(
            req.0,
            88, // WINHTTP_OPTION_REDIRECT_POLICY
            (&mut redirect as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
    let headers = wide(&format!(
        "User-Agent: SimplePicViewer/{}\r\nAccept: {accept}\r\n",
        crate::APP_VERSION
    ));
    // WinHTTP 的 dwHeadersLength 单位是字符数（UTF-16 码元），不是字节数。
    let header_len = headers.len().saturating_sub(1) as u32;
    let ok = unsafe {
        WinHttpSendRequest(
            req.0,
            headers.as_ptr(),
            header_len,
            std::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if ok == 0 {
        return Err(format!("WinHttpSendRequest 失败（{}）", std::io::Error::last_os_error()));
    }
    let ok = unsafe { WinHttpReceiveResponse(req.0, std::ptr::null_mut()) };
    if ok == 0 {
        return Err(format!("WinHttpReceiveResponse 失败（{}）", std::io::Error::last_os_error()));
    }
    let mut status: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req.0,
            19 | 0x2000_0000, // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
            std::ptr::null(),
            (&mut status as *mut u32).cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!("WinHttpQueryHeaders 失败（{}）", std::io::Error::last_os_error()));
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    Ok((session, connect, req))
}

fn query_content_length(req: Handle) -> Option<u64> {
    let mut total: u32 = 0;
    let mut len = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            req,
            5 | 0x2000_0000, // WINHTTP_QUERY_CONTENT_LENGTH | NUMBER
            std::ptr::null(),
            (&mut total as *mut u32).cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
        )
    };
    if ok != 0 && total > 0 { Some(total as u64) } else { None }
}

fn read_response(
    req: Handle,
    mut on_chunk: impl FnMut(u64, Option<u64>),
    mut sink: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<u64, String> {
    let total = query_content_length(req);
    let mut downloaded: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut avail: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req, &mut avail) };
        if ok == 0 {
            return Err(format!("读取响应失败（{}）", std::io::Error::last_os_error()));
        }
        if avail == 0 {
            break;
        }
        let want = avail.min(buf.len() as u32);
        let mut got: u32 = 0;
        let ok = unsafe {
            WinHttpReadData(
                req,
                buf.as_mut_ptr().cast::<c_void>(),
                want,
                &mut got,
            )
        };
        if ok == 0 {
            return Err(format!("读取数据失败（{}）", std::io::Error::last_os_error()));
        }
        if got == 0 {
            break;
        }
        sink(&buf[..got as usize])?;
        downloaded += got as u64;
        on_chunk(downloaded, total);
    }
    Ok(downloaded)
}

fn http_get_text(host: &str, path: &str, accept: &str) -> Result<String, String> {
    let url = format!("https://{host}{path}");
    let (_s, _c, req) = open_https_request(&url, accept)?;
    let mut body = Vec::new();
    read_response(req.0, |_, _| {}, |chunk| {
        body.extend_from_slice(chunk);
        if body.len() > 2 * 1024 * 1024 {
            return Err("响应内容过大".into());
        }
        Ok(())
    })?;
    String::from_utf8(body).map_err(|_| "响应不是有效的 UTF-8 文本".into())
}

fn http_download_to(
    url: &str,
    mut file: File,
    mut progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, String> {
    let (_s, _c, req) = open_https_request(url, "application/octet-stream")?;
    let mut last_report: u64 = 0;
    read_response(
        req.0,
        |downloaded, total| {
            if downloaded.saturating_sub(last_report) >= 256 * 1024 {
                last_report = downloaded;
                progress(downloaded, total);
            }
        },
        |chunk| file.write_all(chunk).map_err(|e| format!("写入安装包失败：{e}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare_works() {
        assert_eq!(normalize_version("2026123003"), Some("2026123003".into()));
        assert_eq!(normalize_version("v2026123010"), Some("2026123010".into()));
        assert_eq!(normalize_version("20261230-3"), Some("2026123003".into()));
        assert!(version_newer("2026123004", "2026123003"));
        assert!(!version_newer("2026123003", "2026123003"));
        assert!(version_newer("2026123101", "2026123099"));
        assert!(!version_newer("2026123003", "20261230-3"));
        assert!(version_newer("2026123004", "20261230-3"));
        assert_eq!(normalize_version("0.1.0"), None);
    }
}
