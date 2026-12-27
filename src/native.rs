//! HEIC / RAW 自带解码：静态链接 libheif(+libde265) 与 LibRaw。
//!
//! 统一输出 BGRA8、行优先、stride = w*4，与 WIC 路径一致。
//! 只读库自己分配的内存并交由库自己释放，不跨 CRT 传递堆指针。

use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_uint, c_void};
use std::path::Path;
use std::time::Instant;

/// HEIC 是否可用（vendor/lib 里有库且 build.rs 声明了 cfg）。
pub fn heif_available() -> bool {
    cfg!(libheif_available)
}

/// RAW 是否可用。
pub fn raw_available() -> bool {
    cfg!(libraw_available)
}

fn cpath(p: &Path) -> Option<CString> {
    CString::new(p.to_string_lossy().replace('/', "\\")).ok()
}

// ---------------- libheif ----------------

#[cfg(libheif_available)]
mod heif {
    use super::*;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct HeifError {
        pub code: i32,
        pub subcode: i32,
        pub message: *const c_char,
    }

    pub enum Ctx {}
    pub enum Handle {}
    pub enum Image {}

    // heif.h 里的枚举值（C 枚举即 int）
    pub const COLORSPACE_RGB: c_int = 1;
    pub const CHROMA_INTERLEAVED_RGB: c_int = 10;
    pub const CHROMA_INTERLEAVED_RGBA: c_int = 11;
    pub const CHANNEL_INTERLEAVED: c_int = 10;

    unsafe extern "C" {
        pub fn heif_context_alloc() -> *mut Ctx;
        pub fn heif_context_free(ctx: *mut Ctx);
        pub fn heif_context_read_from_file(
            ctx: *mut Ctx,
            path: *const c_char,
            opts: *const c_void,
        ) -> HeifError;
        pub fn heif_context_get_primary_image_handle(
            ctx: *mut Ctx,
            out: *mut *mut Handle,
        ) -> HeifError;
        pub fn heif_image_handle_get_width(h: *const Handle) -> c_int;
        pub fn heif_image_handle_get_height(h: *const Handle) -> c_int;
        pub fn heif_image_handle_release(h: *mut Handle);
        pub fn heif_decode_image(
            h: *const Handle,
            out: *mut *mut Image,
            colorspace: c_int,
            chroma: c_int,
            opts: *const c_void,
        ) -> HeifError;
        pub fn heif_image_get_plane_readonly(
            img: *const Image,
            channel: c_int,
            stride: *mut c_int,
        ) -> *const u8;
        pub fn heif_image_get_width(img: *const Image, channel: c_int) -> c_int;
        pub fn heif_image_get_height(img: *const Image, channel: c_int) -> c_int;
        pub fn heif_image_release(img: *const Image);
    }
}

/// 解 HEIC/HEIF 主图，返回 (w, h, BGRA8)。
#[cfg(libheif_available)]
pub fn decode_heic(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    use heif::*;
    let cp = cpath(path).ok_or("路径含非法字符")?;
    unsafe {
        let ctx = heif_context_alloc();
        if ctx.is_null() {
            return Err("heif_context_alloc 失败".into());
        }
        let err = heif_context_read_from_file(ctx, cp.as_ptr(), std::ptr::null());
        if err.code != 0 {
            let msg = if err.message.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(err.message).to_string_lossy().into_owned()
            };
            heif_context_free(ctx);
            return Err(format!("HEIC 读取失败（code {}）：{}", err.code, msg));
        }
        let mut handle: *mut Handle = std::ptr::null_mut();
        let err = heif_context_get_primary_image_handle(ctx, &mut handle);
        if err.code != 0 || handle.is_null() {
            heif_context_free(ctx);
            return Err(format!("HEIC 取主图失败（code {}）", err.code));
        }

        // 先要 RGBA（有 alpha 的信息保留），失败再退回 RGB
        let mut img: *mut Image = std::ptr::null_mut();
        let mut err = heif_decode_image(
            handle,
            &mut img,
            COLORSPACE_RGB,
            CHROMA_INTERLEAVED_RGBA,
            std::ptr::null(),
        );
        let mut channels = 4usize;
        if err.code != 0 || img.is_null() {
            img = std::ptr::null_mut();
            err = heif_decode_image(
                handle,
                &mut img,
                COLORSPACE_RGB,
                CHROMA_INTERLEAVED_RGB,
                std::ptr::null(),
            );
            channels = 3;
            if err.code != 0 || img.is_null() {
                heif_image_handle_release(handle);
                heif_context_free(ctx);
                return Err(format!("HEIC 解码失败（code {}）", err.code));
            }
        }

        let mut stride: c_int = 0;
        let data = heif_image_get_plane_readonly(img, CHANNEL_INTERLEAVED, &mut stride);
        let w = heif_image_get_width(img, CHANNEL_INTERLEAVED);
        let h = heif_image_get_height(img, CHANNEL_INTERLEAVED);
        if data.is_null() || w <= 0 || h <= 0 || stride <= 0 {
            heif_image_release(img);
            heif_image_handle_release(handle);
            heif_context_free(ctx);
            return Err("HEIC 取像素平面失败".into());
        }
        let (wu, hu) = (w as u32, h as u32);
        let mut out = vec![0u8; (wu as usize) * (hu as usize) * 4];
        let row_in = stride as usize;
        for y in 0..hu as usize {
            let src = data.add(y * row_in);
            let dst = &mut out[y * (wu as usize) * 4..(y + 1) * (wu as usize) * 4];
            for x in 0..wu as usize {
                let s = src.add(x * channels);
                let r = *s;
                let g = *s.add(1);
                let b = *s.add(2);
                let a = if channels == 4 { *s.add(3) } else { 255 };
                let d = x * 4;
                dst[d] = b;
                dst[d + 1] = g;
                dst[d + 2] = r;
                dst[d + 3] = a;
            }
        }

        heif_image_release(img);
        heif_image_handle_release(handle);
        heif_context_free(ctx);
        Ok((wu, hu, out))
    }
}

#[cfg(not(libheif_available))]
pub fn decode_heic(_path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    Err("未内置 HEIC 解码库".into())
}

// ---------------- LibRaw ----------------

#[cfg(libraw_available)]
mod raw {
    use super::*;

    /// LibRaw 的处理结果结构（libraw_types.h 的 libraw_processed_image_t）。
    #[repr(C)]
    pub struct ProcessedImage {
        pub image_type: c_uint,
        pub height: u16,
        pub width: u16,
        pub colors: u16,
        pub bits: u16,
        pub data_size: c_uint,
        pub data: [u8; 1],
    }

    pub const TYPE_BITMAP: c_uint = 2;

    unsafe extern "C" {
        pub fn libraw_init(flags: c_uint) -> *mut c_void;
        pub fn libraw_open_file(r: *mut c_void, path: *const c_char) -> c_int;
        pub fn libraw_unpack(r: *mut c_void) -> c_int;
        pub fn libraw_dcraw_process(r: *mut c_void) -> c_int;
        pub fn libraw_dcraw_make_mem_image(
            r: *mut c_void,
            errc: *mut c_int,
        ) -> *mut ProcessedImage;
        pub fn libraw_dcraw_clear_mem(img: *mut ProcessedImage);
        pub fn libraw_close(r: *mut c_void);
        pub fn libraw_strerror(code: c_int) -> *const c_char;
    }
}

/// 解各厂 RAW（CR2/CR3/NEF/ARW/DNG/RAF/ORF/RW2/PEF/SRW/CRW），返回 (w, h, BGRA8)。
#[cfg(libraw_available)]
pub fn decode_raw(path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    use raw::*;
    let cp = cpath(path).ok_or("路径含非法字符")?;
    unsafe {
        let r = libraw_init(0);
        if r.is_null() {
            return Err("libraw_init 失败".into());
        }
        let step = |rc: c_int| -> String {
            let p = libraw_strerror(rc);
            if p.is_null() {
                format!("LibRaw 错误 {rc}")
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        let rc = libraw_open_file(r, cp.as_ptr());
        if rc != 0 {
            let e = step(rc);
            libraw_close(r);
            return Err(format!("RAW 打不开：{e}"));
        }
        let rc = libraw_unpack(r);
        if rc != 0 {
            let e = step(rc);
            libraw_close(r);
            return Err(format!("RAW 解包失败：{e}"));
        }
        let rc = libraw_dcraw_process(r);
        if rc != 0 {
            let e = step(rc);
            libraw_close(r);
            return Err(format!("RAW 显影失败：{e}"));
        }
        let mut errc: c_int = 0;
        let img = libraw_dcraw_make_mem_image(r, &mut errc);
        if img.is_null() {
            libraw_close(r);
            return Err(format!("RAW 取位图失败（{errc}）"));
        }
        let it = &*img;
        if it.image_type != TYPE_BITMAP || it.colors < 3 {
            libraw_dcraw_clear_mem(img);
            libraw_close(r);
            return Err("RAW 输出不是 RGB 位图".into());
        }
        let w = it.width as u32;
        let h = it.height as u32;
        let colors = it.colors as usize;
        let bits = it.bits as usize;
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        let src = it.data.as_ptr();
        let n = (w as usize) * (h as usize);
        if bits > 8 {
            let p = src as *const u16;
            let max = ((1u32 << bits) - 1) as f32;
            for i in 0..n {
                let d = i * 4;
                for c in 0..3 {
                    let v = *p.add(i * colors + c) as f32 * 255.0 / max;
                    out[d + [2, 1, 0][c]] = v.clamp(0.0, 255.0) as u8;
                }
                out[d + 3] = 255;
            }
        } else {
            for i in 0..n {
                let d = i * 4;
                let s = src.add(i * colors);
                out[d] = *s.add(2);
                out[d + 1] = *s.add(1);
                out[d + 2] = *s;
                out[d + 3] = 255;
            }
        }
        libraw_dcraw_clear_mem(img);
        libraw_close(r);
        Ok((w, h, out))
    }
}

#[cfg(not(libraw_available))]
pub fn decode_raw(_path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
    Err("未内置 RAW 解码库".into())
}

// ---------------- 统一入口 ----------------

/// RAW 扩展名（各厂）。
pub const RAW_EXTS: &[&str] = &[
    "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef",
    "srw", "raw", "rwl", "3fr", "erf", "kdc", "mrw", "x3f",
];

pub fn is_raw_ext(ext: &str) -> bool {
    RAW_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

pub fn is_heif_ext(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "heic" | "heif")
}

/// 自带解码：命中 HEIC/RAW 才走这里，其它返回 None 交给 WIC。
pub fn decode_native(path: &Path) -> Option<Result<(u32, u32, Vec<u8>, f64), String>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let t0 = Instant::now();
    if is_heif_ext(&ext) && heif_available() {
        return Some(
            decode_heic(path).map(|(w, h, px)| (w, h, px, t0.elapsed().as_secs_f64() * 1000.0)),
        );
    }
    if is_raw_ext(&ext) && raw_available() {
        return Some(
            decode_raw(path).map(|(w, h, px)| (w, h, px, t0.elapsed().as_secs_f64() * 1000.0)),
        );
    }
    None
}
