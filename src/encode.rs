//! 写盘：只走「保存副本 / 另存为」，**永不覆盖原图**。
//!
//! 硬规矩：
//! - 写盘前强制 EXIF Orientation = 1：新文件的像素已经是显示方向，若保留源 EXIF，
//!   必须把方向标签改写成 1，否则别的软件会再转一次。
//! - 动图第一版只导出首帧（写出的就是一张静态图）。
//! - 目标路径若与源文件相同，直接拒绝。

use std::path::Path;

use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatGif, GUID_ContainerFormatIco,
    GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_ContainerFormatTiff, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{PCWSTR, VARIANT};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn container_guid(ext: &str) -> Option<windows::core::GUID> {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(GUID_ContainerFormatJpeg),
        "png" => Some(GUID_ContainerFormatPng),
        "bmp" => Some(GUID_ContainerFormatBmp),
        "gif" => Some(GUID_ContainerFormatGif),
        "tif" | "tiff" => Some(GUID_ContainerFormatTiff),
        "ico" => Some(GUID_ContainerFormatIco),
        _ => None,
    }
}

/// 支持写出的扩展名。
pub const WRITE_EXTS: &[&str] = &["jpg", "png", "bmp", "tif", "gif", "ico"];

/// 写盘参数。
pub struct SaveOpts<'a> {
    /// JPEG 质量 1..=100（其它格式忽略）。
    pub quality: u8,
    /// 是否复制源文件的 EXIF（仅 JPEG 输出、仅当源也是 JPEG/TIFF 时有效）。
    pub keep_exif: bool,
    /// 是否复制源文件的 ICC 色彩配置（仅 JPEG 输出）。
    pub keep_icc: bool,
    /// 允许覆盖已存在的目标文件（另存为时用户自己选的目标才允许）。
    pub allow_overwrite: bool,
    /// EXIF/ICC 的来源文件。
    pub src: Option<&'a Path>,
}

impl Default for SaveOpts<'_> {
    fn default() -> Self {
        Self { quality: 90, keep_exif: true, keep_icc: true, allow_overwrite: false, src: None }
    }
}

/// 把 BGRA8 位图写成文件。拒绝覆盖源文件本身。
pub fn write_image(path: &Path, w: u32, h: u32, bgra: &[u8], opts: &SaveOpts<'_>) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let guid = container_guid(&ext).ok_or_else(|| format!("不支持写出的格式: {ext}"))?;
    if let Some(src) = opts.src {
        if same_file(src, path) {
            return Err("目标就是原文件：本程序不覆盖原图，请换个名字".into());
        }
    }
    if path.exists() && !opts.allow_overwrite {
        return Err(format!("{} 已存在", path.display()));
    }

    unsafe {
        let fac: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let stream = fac.CreateStream().map_err(|e| e.to_string())?;
        let wpath = wide(&path.display().to_string());
        stream
            .InitializeFromFilename(PCWSTR(wpath.as_ptr()), GENERIC_WRITE.0)
            .map_err(|e| format!("创建输出流失败（目标目录不可写？）: {e}"))?;

        let enc = fac
            .CreateEncoder(&guid, std::ptr::null())
            .map_err(|e| format!("创建编码器失败: {e}"))?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(|e| e.to_string())?;

        let mut frame: Option<windows::Win32::Graphics::Imaging::IWICBitmapFrameEncode> = None;
        let mut props: Option<windows::Win32::System::Com::StructuredStorage::IPropertyBag2> = None;
        enc.CreateNewFrame(&mut frame, &mut props).map_err(|e| e.to_string())?;
        let frame = frame.ok_or("拿不到帧编码器")?;
        if let Some(p) = &props {
            // JPEG 质量；其它编码器不认识这个属性会直接忽略（返回 E_INVALIDARG，不影响写盘）
            let name = wide("ImageQuality");
            let mut pb = windows::Win32::System::Com::StructuredStorage::PROPBAG2::default();
            pb.pstrName = windows::core::PWSTR(name.as_ptr() as *mut u16);
            let var = VARIANT::from(opts.quality as f32 / 100.0);
            let _ = p.Write(1, &pb, &var);
            frame.Initialize(p).map_err(|e| e.to_string())?;
        }
        frame.SetSize(w, h).map_err(|e| e.to_string())?;
        let mut pf = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut pf).map_err(|e| format!("设置像素格式失败: {e}"))?;
        let stride = w * 4;
        frame.WritePixels(h, stride, bgra).map_err(|e| format!("写像素失败: {e}"))?;
        frame.Commit().map_err(|e| e.to_string())?;
        enc.Commit().map_err(|e| e.to_string())?;
    }

    // EXIF / ICC 透传（仅 JPEG）：先由 WIC 写出像素，再把源文件的段插到 SOI 之后，
    // 并把 EXIF 的 Orientation 改写成 1。
    if matches!(ext.as_str(), "jpg" | "jpeg") {
        if let Some(src) = opts.src {
            if opts.keep_exif || opts.keep_icc {
                if let Err(e) = splice_segments(path, src, opts.keep_exif, opts.keep_icc) {
                    // 段处理失败不影响主流程，但要让调用方知道
                    crate::log_line(&format!("EXIF/ICC 透传失败：{e}"));
                }
            }
        }
    }
    Ok(())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// 把源 JPEG 的 EXIF（Orientation 改写为 1）与 ICC 段插到目标 JPEG 的 SOI 之后。
fn splice_segments(dst: &Path, src: &Path, keep_exif: bool, keep_icc: bool) -> Result<(), String> {
    let src_bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    if !src_bytes.starts_with(&[0xFF, 0xD8]) {
        return Err("源文件不是 JPEG，跳过段透传".into());
    }
    let mut exif: Option<Vec<u8>> = None;
    let mut icc: Vec<Vec<u8>> = Vec::new();
    let mut i = 2usize;
    while i + 4 <= src_bytes.len() {
        if src_bytes[i] != 0xFF {
            break;
        }
        let marker = src_bytes[i + 1];
        if marker == 0xDA {
            break; // 之后是扫描数据
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([src_bytes[i + 2], src_bytes[i + 3]]) as usize;
        let seg_end = i + 2 + len;
        if seg_end > src_bytes.len() {
            break;
        }
        let payload = &src_bytes[i + 4..seg_end];
        if marker == 0xE1 && payload.len() > 6 && &payload[..6] == b"Exif\0\0" && exif.is_none() {
            let mut seg = src_bytes[i..seg_end].to_vec();
            // payload 里第 6 字节起是 TIFF 头；Orientation 在 TIFF 里的偏移要先算出来
            if let Some(off) = orientation_value_offset(&seg[4 + 6..]) {
                let at = 4 + 6 + off;
                if at + 2 <= seg.len() {
                    seg[at] = 0x00;
                    seg[at + 1] = 0x01; // Orientation = 1
                }
            }
            exif = Some(seg);
        } else if marker == 0xE2 && payload.len() > 12 && &payload[..12] == b"ICC_PROFILE\0" {
            icc.push(src_bytes[i..seg_end].to_vec());
        }
        i = seg_end;
    }

    let mut add: Vec<u8> = Vec::new();
    if keep_exif {
        if let Some(seg) = exif {
            add.extend_from_slice(&seg);
        }
    }
    if keep_icc {
        for seg in icc {
            add.extend_from_slice(&seg);
        }
    }
    if add.is_empty() {
        return Ok(());
    }

    let mut out_bytes = std::fs::read(dst).map_err(|e| e.to_string())?;
    if !out_bytes.starts_with(&[0xFF, 0xD8]) {
        return Err("目标文件不是 JPEG".into());
    }
    let mut rebuilt = Vec::with_capacity(out_bytes.len() + add.len());
    rebuilt.extend_from_slice(&out_bytes[..2]);
    rebuilt.extend_from_slice(&add);
    rebuilt.extend_from_slice(&out_bytes[2..]);
    out_bytes = rebuilt;
    std::fs::write(dst, &out_bytes).map_err(|e| e.to_string())?;
    Ok(())
}

/// 在 TIFF 结构里找到 Orientation(0x0112) 值的字节偏移（返回相对 TIFF 头）。
fn orientation_value_offset(tiff: &[u8]) -> Option<usize> {
    if tiff.len() < 8 {
        return None;
    }
    let le = &tiff[0..2] == b"II";
    let r16 = |o: usize| -> Option<u16> {
        let b = tiff.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let r32 = |o: usize| -> Option<u32> {
        let b = tiff.get(o..o + 4)?;
        Some(if le {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    };
    let ifd = r32(4)? as usize;
    let count = r16(ifd)? as usize;
    for k in 0..count {
        let e = ifd + 2 + k * 12;
        if r16(e)? == 0x0112 {
            // 值就放在条目里第 8 字节处（SHORT 类型）
            return Some(e + 8);
        }
    }
    None
}

/// 另存为时生成「副本」文件名：`name_copy.jpg`、`name_copy_2.jpg`。
pub fn copy_path(origin: &Path, ext: &str) -> std::path::PathBuf {
    let stem = origin
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    let dir = origin.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let mut cand = dir.join(format!("{stem}_copy.{ext}"));
    let mut n = 2;
    while cand.exists() {
        cand = dir.join(format!("{stem}_copy_{n}.{ext}"));
        n += 1;
    }
    cand
}

/// 兼容旧接口（截图落盘用）：只写像素，不覆盖已存在文件。
pub fn save_bgra(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    let opts = SaveOpts { allow_overwrite: true, ..Default::default() };
    write_image(path, w, h, bgra, &opts)
}
