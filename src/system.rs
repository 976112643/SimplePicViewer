//! 系统集成（最小 Win32 FFI，与 `assoc.rs` 同风格）：
//! - 读 Windows「应用主题」（亮/暗），用于「跟随系统」；
//! - 把 BGRA 像素以 CF_DIB（24bpp BI_RGB，透明处合成到白底）写入剪贴板；
//! - 删除到回收站（SHFileOperationW + FOF_ALLOWUNDO）；
//! - 在资源管理器中定位文件。

use std::path::Path;

type Hkey = isize;

const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const CF_DIB: u32 = 8;
const GMEM_MOVEABLE: u32 = 0x0002;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: Hkey,
        lpsubkey: *const u16,
        lpvalue: *const u16,
        dwflags: u32,
        pdwtype: *mut u32,
        pvdata: *mut core::ffi::c_void,
        pcbdata: *mut u32,
    ) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(hwnd: isize) -> i32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uformat: u32, hmem: isize) -> isize;
    fn CloseClipboard() -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uflags: u32, dwbytes: usize) -> isize;
    fn GlobalLock(hmem: isize) -> *mut core::ffi::c_void;
    fn GlobalUnlock(hmem: isize) -> i32;
    fn GlobalFree(hmem: isize) -> isize;
}

#[repr(C)]
struct ShFileOpStructW {
    hwnd: isize,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    f_flags: u16,
    f_any_operations_aborted: i32,
    h_name_mappings: isize,
    lpsz_progress_title: *const u16,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHFileOperationW(lpfileop: *mut ShFileOpStructW) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读 `HKCU\...\Themes\Personalize\AppsUseLightTheme`：
/// `Some(true)` = Windows 应用使用浅色，`Some(false)` = 深色，`None` = 读不到。
pub fn apps_use_light_theme() -> Option<bool> {
    let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = wide("AppsUseLightTheme");
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    if rc == 0 && size >= 4 { Some(data != 0) } else { None }
}

/// 把 BGRA（行优先、stride = w*4）写成 DIB（BITMAPINFOHEADER + 24bpp 自下而上 BI_RGB）放入剪贴板。
/// 24bpp 不带 alpha，所有 Windows 程序都能直接粘贴；半透明像素按白底合成。
pub fn copy_bgra_as_dib(bgra: &[u8], w: u32, h: u32) -> Result<(), String> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 || bgra.len() < wu * hu * 4 {
        return Err("没有可复制的图像".into());
    }
    let src_stride = wu * 4;
    let dst_stride = (wu * 3 + 3) & !3;
    let img_bytes = dst_stride * hu;
    let total = 40 + img_bytes;
    let mut buf = vec![0u8; total];
    buf[0..4].copy_from_slice(&40u32.to_le_bytes());
    buf[4..8].copy_from_slice(&(w as i32).to_le_bytes());
    buf[8..12].copy_from_slice(&(h as i32).to_le_bytes()); // 正数 = 自下而上
    buf[12..14].copy_from_slice(&1u16.to_le_bytes());
    buf[14..16].copy_from_slice(&24u16.to_le_bytes());
    buf[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf[20..24].copy_from_slice(&(img_bytes as u32).to_le_bytes());
    for y in 0..hu {
        let sy = hu - 1 - y;
        let srow = sy * src_stride;
        let drow = 40 + y * dst_stride;
        for x in 0..wu {
            let p = &bgra[srow + x * 4..srow + x * 4 + 4];
            let a = p[3] as u32;
            let over_white = |c: u8| -> u8 {
                ((c as u32 * a + 255 * (255 - a) + 127) / 255) as u8
            };
            buf[drow + x * 3] = over_white(p[0]);
            buf[drow + x * 3 + 1] = over_white(p[1]);
            buf[drow + x * 3 + 2] = over_white(p[2]);
        }
    }
    unsafe {
        if OpenClipboard(0) == 0 {
            return Err("剪贴板正被其它程序占用".into());
        }
        let _ = EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, total);
        if hmem == 0 {
            CloseClipboard();
            return Err("剪贴板内存分配失败".into());
        }
        let p = GlobalLock(hmem) as *mut u8;
        if p.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("剪贴板内存锁定失败".into());
        }
        std::ptr::copy_nonoverlapping(buf.as_ptr(), p, total);
        GlobalUnlock(hmem);
        let r = SetClipboardData(CF_DIB, hmem);
        CloseClipboard();
        if r == 0 {
            GlobalFree(hmem);
            return Err("写入剪贴板失败".into());
        }
    }
    Ok(())
}

/// 把文件移到回收站。只在本地固定磁盘上可还原；失败时返回错误，不做硬删。
pub fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    let s = path.as_os_str().to_string_lossy().into_owned();
    let mut from: Vec<u16> = s.encode_utf16().collect();
    from.push(0);
    from.push(0); // 双 0 结尾
    let mut op = ShFileOpStructW {
        hwnd: 0,
        w_func: 0x0003, // FO_DELETE
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        // ALLOWUNDO(0x40) | NOCONFIRMATION(0x10) | SILENT(0x4) | NOERRORUI(0x400)
        f_flags: 0x0454,
        f_any_operations_aborted: 0,
        h_name_mappings: 0,
        lpsz_progress_title: std::ptr::null(),
    };
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc != 0 {
        return Err(format!("系统返回错误码 0x{rc:X}"));
    }
    if op.f_any_operations_aborted != 0 {
        return Err("操作被中止".into());
    }
    if path.exists() {
        return Err("文件仍在原位置".into());
    }
    Ok(())
}

/// 在资源管理器里打开文件所在目录并选中该文件。
pub fn reveal_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let _ = Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn();
}