//! 默认图片关联与右键菜单（全部 HKCU，免管理员）。
//!
//! 策略：
//! 1. 只注册「自己的 ProgID + Capabilities + RegisteredApplications」，不写 `UserChoice`、不静默改扩展名默认值；
//! 2. 是否设为默认交给系统流程：注册好能力后调 `SHOpenWithDialog`，由用户勾「始终使用」；
//! 3. 右键菜单用静态注册 `SystemFileAssociations\image\shell`，不写 COM Shell 扩展；
//! 4. 取消勾选时的清理顺序：先改 Capabilities 与 OpenWithProgids，**确认没有任何扩展名的
//!    UserChoice 还指向本 ProgID** 后才删除 ProgID 本体，避免「UserChoice 指向已删除 ProgID」。
//!
//! 注册表与 Shell 调用都用最小的 Win32 FFI 直接声明，不依赖 `windows` crate 的版本差异。

use std::path::Path;

pub const PROGID: &str = "SimplePicViewer.Image";
pub const APP_KEY: &str = "SimplePicViewer";
pub const MENU_LABEL: &str = "用简单图片查看器打开";

/// 设置页里按「格式组」展示，一组可能对应多个扩展名。
pub struct FormatGroup {
    pub label: &'static str,
    pub exts: &'static [&'static str],
}

pub const FORMAT_GROUPS: &[FormatGroup] = &[
    FormatGroup { label: "JPG", exts: &["jpg", "jpeg"] },
    FormatGroup { label: "PNG", exts: &["png"] },
    FormatGroup { label: "GIF", exts: &["gif"] },
    FormatGroup { label: "WebP", exts: &["webp"] },
    FormatGroup { label: "BMP", exts: &["bmp"] },
    FormatGroup { label: "TIFF", exts: &["tif", "tiff"] },
    FormatGroup { label: "HEIC", exts: &["heic", "heif"] },
    FormatGroup { label: "RAW", exts: &["cr2", "nef", "arw"] },
];

// ---------------- 最小 Win32 FFI ----------------

type Hkey = isize;

const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
const HKEY_LOCAL_MACHINE: Hkey = 0x8000_0002u32 as i32 as isize;
const KEY_READ: u32 = 0x20019;
const KEY_WRITE: u32 = 0x20006;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegCreateKeyExW(
        hkey: Hkey,
        lpsubkey: *const u16,
        reserved: u32,
        lpclass: *const u16,
        dwoptions: u32,
        samdesired: u32,
        lpsecurityattributes: *const core::ffi::c_void,
        phkresult: *mut Hkey,
        lpdwdisposition: *mut u32,
    ) -> i32;
    fn RegOpenKeyExW(
        hkey: Hkey,
        lpsubkey: *const u16,
        uloptions: u32,
        samdesired: u32,
        phkresult: *mut Hkey,
    ) -> i32;
    fn RegSetValueExW(
        hkey: Hkey,
        lpvaluename: *const u16,
        reserved: u32,
        dwtype: u32,
        lpdata: *const u8,
        cbdata: u32,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: Hkey,
        lpvaluename: *const u16,
        lpreserved: *mut u32,
        lptype: *mut u32,
        lpdata: *mut u8,
        lpcbdata: *mut u32,
    ) -> i32;
    fn RegDeleteKeyValueW(hkey: Hkey, lpsubkey: *const u16, lpvaluename: *const u16) -> i32;
    fn RegDeleteTreeW(hkey: Hkey, lpsubkey: *const u16) -> i32;
    fn RegEnumKeyExW(
        hkey: Hkey,
        dwindex: u32,
        lpname: *mut u16,
        lpcchname: *mut u32,
        lpreserved: *const u32,
        lpclass: *mut u16,
        lpcchclass: *mut u32,
        lpftlastwritetime: *mut core::ffi::c_void,
    ) -> i32;
    fn RegCloseKey(hkey: Hkey) -> i32;
}

#[repr(C)]
struct OpenAsInfo {
    pcsz_file: *const u16,
    pcsz_class: *const u16,
    oaif_in_flags: u32,
}

const OAIF_ALLOW_REGISTRATION: u32 = 0x1;
const OAIF_EXEC: u32 = 0x4;
const SW_SHOWNORMAL: i32 = 1;

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHOpenWithDialog(hwndparent: isize, poainfo: *const OpenAsInfo) -> i32;
    fn ShellExecuteW(
        hwnd: isize,
        lpoperation: *const u16,
        lpfile: *const u16,
        lpparameters: *const u16,
        lpdirectory: *const u16,
        nshowcmd: i32,
    ) -> isize;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hr_text(code: i32) -> String {
    format!("Win32 错误 0x{:08X}", code as u32)
}

// ---------------- 注册表读写 ----------------

fn set_sz(root: Hkey, sub: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let wsub = wide(sub);
    let mut h: Hkey = 0;
    let mut disp: u32 = 0;
    let rc = unsafe {
        RegCreateKeyExW(
            root,
            wsub.as_ptr(),
            0,
            std::ptr::null(),
            0,
            0x20006, // KEY_READ|KEY_WRITE
            std::ptr::null(),
            &mut h,
            &mut disp,
        )
    };
    if rc != 0 {
        return Err(hr_text(rc));
    }
    let wname = name.map(wide);
    let wval = wide(value);
    // 写宽字符串，包含结尾 0
    let bytes =
        unsafe { std::slice::from_raw_parts(wval.as_ptr() as *const u8, wval.len() * 2) };
    let rc = unsafe {
        RegSetValueExW(
            h,
            wname.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null()),
            0,
            REG_SZ,
            bytes.as_ptr(),
            bytes.len() as u32,
        )
    };
    unsafe { RegCloseKey(h) };
    if rc != 0 {
        return Err(hr_text(rc));
    }
    Ok(())
}

fn del_value(root: Hkey, sub: &str, name: &str) {
    let wsub = wide(sub);
    let wname = wide(name);
    let mut h: Hkey = 0;
    let rc = unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_WRITE, &mut h) };
    if rc == 0 {
        unsafe { RegDeleteKeyValueW(h, std::ptr::null(), wname.as_ptr()) };
        unsafe { RegCloseKey(h) };
    }
}

fn del_tree(root: Hkey, sub: &str) {
    let wsub = wide(sub);
    unsafe { RegDeleteTreeW(root, wsub.as_ptr()) };
}

pub fn get_sz(root: Hkey, sub: &str, name: Option<&str>) -> Option<String> {
    let wsub = wide(sub);
    let mut h: Hkey = 0;
    let rc = unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut h) };
    if rc != 0 {
        return None;
    }
    let wname = name.map(wide);
    let name_ptr = wname.as_ref().map(|v| v.as_ptr()).unwrap_or(std::ptr::null());
    let mut ty: u32 = 0;
    let mut len: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(h, name_ptr, std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut len)
    };
    if rc != 0 || len == 0 {
        unsafe { RegCloseKey(h) };
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    let rc = unsafe {
        RegQueryValueExW(
            h,
            name_ptr,
            std::ptr::null_mut(),
            &mut ty,
            buf.as_mut_ptr(),
            &mut len,
        )
    };
    unsafe { RegCloseKey(h) };
    if rc != 0 {
        return None;
    }
    let units: Vec<u16> = buf[..(len as usize).min(buf.len())]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|c| *c != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// 列出某个键下的所有子键名。
fn enum_subkeys(root: Hkey, sub: &str) -> Vec<String> {
    let wsub = wide(sub);
    let mut h: Hkey = 0;
    let rc = unsafe { RegOpenKeyExW(root, wsub.as_ptr(), 0, KEY_READ, &mut h) };
    if rc != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut idx = 0u32;
    loop {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                h,
                idx,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        idx += 1;
    }
    unsafe { RegCloseKey(h) };
    out
}

/// 扫全部扩展名，找出 UserChoice 仍指向 `progid` 的（返回值不带点）。
/// 这是「删 ProgID 之前」的最后一道保险：只看调用方传进来的列表不够，
/// 用户可能在我方注册前就已经把某个扩展名设成了本程序。
pub fn scan_userchoice_for(progid: &str) -> Vec<String> {
    const BASE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts";
    let mut out: Vec<String> = Vec::new();
    for k in enum_subkeys(HKEY_CURRENT_USER, BASE) {
        let sub = format!("{BASE}\\{k}\\UserChoice");
        if let Some(p) = get_sz(HKEY_CURRENT_USER, &sub, Some("ProgId")) {
            if p.eq_ignore_ascii_case(progid) {
                out.push(k.trim_start_matches('.').to_string());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

// ---------------- 对外功能 ----------------

/// 注册（或更新）本程序：ProgID、Capabilities 只包含 `exts` 里的扩展名、RegisteredApplications、右键菜单。
pub fn register(exe: &Path, exts: &[String]) -> Result<(), String> {
    let exe_s = exe.display().to_string();
    let cmd = format!("\"{exe_s}\" \"%1\"");
    let prog = format!("Software\\Classes\\{PROGID}");

    // 1) ProgID 本体
    set_sz(HKEY_CURRENT_USER, &prog, None, "图片")?;
    set_sz(HKEY_CURRENT_USER, &prog, Some("FriendlyTypeName"), "图片")?;
    set_sz(HKEY_CURRENT_USER, &format!("{prog}\\DefaultIcon"), None, &format!("\"{exe_s}\",0"))?;
    set_sz(HKEY_CURRENT_USER, &format!("{prog}\\shell\\open\\command"), None, &cmd)?;

    // 2) Capabilities（先整体清掉 FileAssociations 再写勾选项，保证「取消勾选即不再注册」）
    let caps = format!("Software\\{APP_KEY}\\Capabilities");
    del_tree(HKEY_CURRENT_USER, &format!("{caps}\\FileAssociations"));
    set_sz(HKEY_CURRENT_USER, &caps, Some("ApplicationName"), APP_KEY)?;
    set_sz(
        HKEY_CURRENT_USER,
        &caps,
        Some("ApplicationDescription"),
        "轻量图片查看器，支持大图流畅缩放与常用编辑",
    )?;
    set_sz(HKEY_CURRENT_USER, &caps, Some("ApplicationIcon"), &format!("\"{exe_s}\",0"))?;
    for ext in exts {
        set_sz(
            HKEY_CURRENT_USER,
            &format!("{caps}\\FileAssociations"),
            Some(&format!(".{ext}")),
            PROGID,
        )?;
    }

    // 3) 「打开方式」列表里的可见项（每扩展名一条 OpenWithProgids，不写默认值，不碰 UserChoice）
    for ext in exts {
        set_sz(
            HKEY_CURRENT_USER,
            &format!("Software\\Classes\\.{ext}\\OpenWithProgids"),
            Some(PROGID),
            "",
        )?;
    }

    // 4) 注册到「默认应用」
    if !exts.is_empty() {
        set_sz(
            HKEY_CURRENT_USER,
            "Software\\RegisteredApplications",
            Some(APP_KEY),
            &format!("Software\\{APP_KEY}\\Capabilities"),
        )?;
    }

    // 5) 右键菜单（静态注册；没有勾选任何扩展名时移除）
    let menu = format!("Software\\Classes\\SystemFileAssociations\\image\\shell\\{APP_KEY}");
    if exts.is_empty() {
        del_tree(HKEY_CURRENT_USER, &menu);
    } else {
        set_sz(HKEY_CURRENT_USER, &menu, None, MENU_LABEL)?;
        set_sz(HKEY_CURRENT_USER, &menu, Some("Icon"), &format!("\"{exe_s}\",0"))?;
        set_sz(HKEY_CURRENT_USER, &format!("{menu}\\command"), None, &cmd)?;
    }
    Ok(())
}

/// 取消勾选后的清理。返回「仍然默认、需要用户去系统设置改」的扩展名。
///
/// 顺序很重要：
/// 1. 先删 OpenWithProgids 与 Capabilities 里的条目（这一步不影响已有默认）；
/// 2. 检查所有扩展名的 UserChoice 是否还指向本 ProgID；
/// 3. 只要还有任何一个指向本 ProgID，就**保留 ProgID 本体**（否则双击无程序可开）；
/// 4. 全部都不指向时，才删 ProgID、右键项与 RegisteredApplications。
pub fn unregister(
    exe: &Path,
    keep_exts: &[String],
    removed_exts: &[String],
) -> (Result<(), String>, Vec<String>) {
    for ext in removed_exts {
        del_value(HKEY_CURRENT_USER, &format!("Software\\Classes\\.{ext}\\OpenWithProgids"), PROGID);
    }
    let r = register(exe, keep_exts);

    // 全表扫描：只要还有任何扩展名的 UserChoice 指向本 ProgID，就必须保留 ProgID 本体，
    // 否则会留下「UserChoice 指向已删除 ProgID」的悬空默认（双击图片提示找不到应用）。
    let still_default = scan_userchoice_for(PROGID);

    if still_default.is_empty() {
        del_tree(HKEY_CURRENT_USER, &format!("Software\\Classes\\{PROGID}"));
        del_tree(HKEY_CURRENT_USER, &format!("Software\\{APP_KEY}\\Capabilities"));
        del_value(HKEY_CURRENT_USER, "Software\\RegisteredApplications", APP_KEY);
        del_tree(
            HKEY_CURRENT_USER,
            &format!("Software\\Classes\\SystemFileAssociations\\image\\shell\\{APP_KEY}"),
        );
    }
    (r, still_default)
}

pub fn is_registered() -> bool {
    get_sz(HKEY_CURRENT_USER, "Software\\RegisteredApplications", Some(APP_KEY)).is_some()
}

/// 某扩展名当前默认程序的 ProgID（读 UserChoice；读不到再退到 Classes 默认值）。
pub fn user_choice_progid(ext: &str) -> Option<String> {
    let sub = format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\.{ext}\\UserChoice");
    if let Some(p) = get_sz(HKEY_CURRENT_USER, &sub, Some("ProgId")) {
        if !p.trim().is_empty() {
            return Some(p);
        }
    }
    get_sz(HKEY_CURRENT_USER, &format!("Software\\Classes\\.{ext}"), None)
}

/// ProgID → 友好名称（界面展示用）。
pub fn friendly_name(progid: &str) -> String {
    let known = [
        ("SimplePicViewer.Image", "简单图片查看器（本程序）"),
        ("AppX43hnxtbyyps62jhe9sqpdzxn1790zetc", "照片"),
        ("PhotoViewer.FileAssoc.Tiff", "照片查看器"),
        ("MSPaint.PNG", "画图"),
        ("MSPaint.Image", "画图"),
        ("ChromeHTML", "Google Chrome"),
        ("MSEdgeHTM", "Microsoft Edge"),
        ("FirefoxHTML", "Firefox"),
        ("IrfanView.jpg", "IrfanView"),
    ];
    for (k, v) in known {
        if progid.eq_ignore_ascii_case(k) {
            return v.to_string();
        }
    }
    let sub = format!("Software\\Classes\\{progid}");
    for name in ["FriendlyTypeName", ""] {
        let key = if name.is_empty() { None } else { Some(name) };
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            if let Some(v) = get_sz(root, &sub, key) {
                // 资源串形式 "@dll,-123" 不解析，直接丢掉
                if !v.starts_with('@') && !v.trim().is_empty() {
                    return sanitize(&v);
                }
            }
        }
    }
    progid.to_string()
}

/// 注册表里的类型名偶尔夹带不可见字符/图标字形，界面上一律清掉，只留可读文字。
fn sanitize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| {
            let u = *c as u32;
            !(u < 0x20
                || (0x7F..0xA0).contains(&u)
                || (0x2000..=0x200F).contains(&u)
                || (0x202A..=0x202E).contains(&u)
                || u == 0xFEFF
                || (0xE000..=0xF8FF).contains(&u))
        })
        .collect();
    cleaned.trim().to_string()
}

/// 设置页每行右侧的文字：当前默认程序名。
pub fn current_default_label(exts: &[&str]) -> String {
    for ext in exts {
        if let Some(p) = user_choice_progid(ext) {
            if p.eq_ignore_ascii_case(PROGID) {
                return "当前：简单图片查看器".into();
            }
            if p.trim().is_empty() {
                continue;
            }
            return format!("当前：{}", friendly_name(&p));
        }
    }
    "当前：未关联".into()
}

/// 拉起系统「打开方式」对话框（一次只能确认一个扩展名，此处用给定样本文件）。
pub fn open_with_dialog(sample: &Path) -> Result<(), String> {
    let wfile = wide(&sample.display().to_string());
    let info = OpenAsInfo {
        pcsz_file: wfile.as_ptr(),
        pcsz_class: std::ptr::null(),
        oaif_in_flags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
    };
    let hr = unsafe { SHOpenWithDialog(0, &info) };
    if hr < 0 {
        return Err(format!("SHOpenWithDialog 返回 0x{:08X}", hr as u32));
    }
    Ok(())
}

/// 打开系统「默认应用」设置页（批量确认要用它，程序不能替用户决定）。
pub fn open_default_apps_settings() {
    let op = wide("open");
    let target = wide("ms-settings:defaultapps");
    unsafe {
        ShellExecuteW(
            0,
            op.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// 没有当前图片时，写一个 1×1 PNG 作为对话框的样本文件。
pub fn sample_png() -> std::path::PathBuf {
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
        0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
        0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D,
        0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let p = std::env::temp_dir().join("simplepicviewer_sample.png");
    let _ = std::fs::write(&p, PNG_1X1);
    p
}
