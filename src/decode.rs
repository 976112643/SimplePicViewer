//! WIC 解码（系统内置编解码器）。
//!
//! - 只用 WIC，不引第三方解码库；HEIC/RAW 等通过插件补（插件同样走 BGRA8 交付）。
//! - 统一输出 BGRA8、行优先、stride = w*4。
//! - EXIF 方向用自带的迷你 EXIF 解析（JPEG APP1 / TIFF IFD0），不依赖 WIC 元数据 PROPVARIANT。

use std::path::Path;
use std::time::Instant;

use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, IWICPalette,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::core::PCWSTR;

pub struct Decoded {
    pub src_w: u32,
    pub src_h: u32,
    pub orientation: u16,
    pub pixels: Vec<u8>,
    pub decode_ms: f64,
}

fn com_init() {
    unsafe {
        // 已在 STA 线程时会返回 RPC_E_CHANGED_MODE，忽略即可。
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect()
}

/// 用 WIC 解码一帧到 BGRA8。
pub fn decode_wic(path: &Path) -> Result<Decoded, String> {
    com_init();
    let t0 = Instant::now();
    let fac = factory().map_err(|e| format!("WIC 工厂创建失败: {e}"))?;
    let wpath = wide(path);

    let decoder = unsafe {
        fac.CreateDecoderFromFilename(
            PCWSTR(wpath.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )
    }
    .map_err(|e| format!("打不开文件（WIC 无对应解码器或文件损坏）: {e}"))?;

    let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| format!("取帧失败: {e}"))?;
    let conv = unsafe { fac.CreateFormatConverter() }.map_err(|e| format!("转换器创建失败: {e}"))?;
    unsafe {
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|e| format!("像素格式转换失败: {e}"))?;

    let (mut w, mut h) = (0u32, 0u32);
    unsafe { conv.GetSize(&mut w, &mut h) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0".into());
    }

    let stride = w * 4;
    let mut buf = vec![0u8; (stride as usize) * (h as usize)];
    unsafe { conv.CopyPixels(std::ptr::null(), stride, &mut buf) }.map_err(|e| format!("拷贝像素失败: {e}"))?;

    // 关掉 COM 对象引用，尽快释放 WIC 内部缓冲。
    drop(conv);
    drop(frame);
    drop(decoder);
    drop(fac);

    let orientation = exif_orientation(path).unwrap_or(1);
    Ok(Decoded { src_w: w, src_h: h, orientation, pixels: buf, decode_ms: t0.elapsed().as_secs_f64() * 1000.0 })
}

/// 缩略图解码：走 WIC 的 BitmapScaler，只解码到 max_side 边长以内。
/// 返回 (宽, 高, BGRA8)。
pub fn decode_thumb(path: &Path, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    com_init();
    let fac = factory().ok()?;
    let wpath = wide(path);
    let decoder = unsafe {
        fac.CreateDecoderFromFilename(
            PCWSTR(wpath.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )
    }
    .ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;

    let (mut w, mut h) = (0u32, 0u32);
    unsafe { frame.GetSize(&mut w, &mut h) }.ok()?;
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (max_side as f32 / w as f32).min(max_side as f32 / h as f32).min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);

    let scaler = unsafe { fac.CreateBitmapScaler() }.ok()?;
    unsafe { scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant) }.ok()?;

    let conv = unsafe { fac.CreateFormatConverter() }.ok()?;
    unsafe {
        conv.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .ok()?;

    let (mut cw, mut ch) = (0u32, 0u32);
    unsafe { conv.GetSize(&mut cw, &mut ch) }.ok()?;
    if cw == 0 || ch == 0 {
        return None;
    }
    let stride = cw * 4;
    let mut buf = vec![0u8; (stride as usize) * (ch as usize)];
    unsafe { conv.CopyPixels(std::ptr::null(), stride, &mut buf) }.ok()?;
    Some((cw, ch, buf))
}

/// 迷你 EXIF：返回 Orientation（1..8）。失败返回 None。
pub fn exif_orientation(path: &Path) -> Option<u16> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 12 {
        return None;
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        // JPEG：找 APP1
        let mut i = 2usize;
        while i + 4 <= data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                i += 2;
                continue;
            }
            let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
            if marker == 0xE1 && i + 4 + 6 <= data.len() && &data[i + 4..i + 10] == b"Exif\0\0" {
                let tiff = &data[i + 10..(i + 2 + len).min(data.len())];
                return parse_tiff_orientation(tiff);
            }
            if len < 2 {
                break;
            }
            i += 2 + len;
        }
        None
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        parse_tiff_orientation(&data)
    } else {
        None
    }
}

fn parse_tiff_orientation(t: &[u8]) -> Option<u16> {
    if t.len() < 8 {
        return None;
    }
    let le = &t[0..2] == b"II";
    let r16 = |o: usize| -> Option<u16> {
        let b = t.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let r32 = |o: usize| -> Option<u32> {
        let b = t.get(o..o + 4)?;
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
        let tag = r16(e)?;
        if tag == 0x0112 {
            return r16(e + 8);
        }
    }
    None
}

/// 格式能力表：读 / 写分别标注，界面与文档都从这里取。
#[derive(Clone, Copy, Debug)]
pub struct FormatCap {
    pub ext: &'static str,
    pub name: &'static str,
    pub read: bool,
    pub write: bool,
    pub note: &'static str,
}

pub const FORMATS: &[FormatCap] = &[
    FormatCap { ext: "jpg", name: "JPEG", read: true, write: true, note: "WIC 内置，质量参数可调" },
    FormatCap { ext: "jpeg", name: "JPEG", read: true, write: true, note: "" },
    FormatCap { ext: "png", name: "PNG", read: true, write: true, note: "" },
    FormatCap { ext: "bmp", name: "BMP", read: true, write: true, note: "" },
    FormatCap { ext: "gif", name: "GIF", read: true, write: true, note: "第一版只取首帧，不做编辑" },
    FormatCap { ext: "tif", name: "TIFF", read: true, write: true, note: "" },
    FormatCap { ext: "tiff", name: "TIFF", read: true, write: true, note: "" },
    FormatCap { ext: "webp", name: "WebP", read: true, write: false, note: "写入依赖系统编解码器，缺失时自动隐藏" },
    FormatCap { ext: "ico", name: "ICO", read: true, write: true, note: "" },
    FormatCap { ext: "dds", name: "DDS", read: true, write: false, note: "" },
    FormatCap { ext: "heic", name: "HEIC", read: true, write: false, note: "系统装了 HEIF 扩展即读；否则走 heic 解码插件" },
    FormatCap { ext: "heif", name: "HEIF", read: true, write: false, note: "同上" },
    FormatCap { ext: "avif", name: "AVIF", read: true, write: false, note: "系统装了 AV1 扩展即读" },
    FormatCap { ext: "jxl", name: "JPEG XL", read: false, write: false, note: "需插件" },
    FormatCap { ext: "raw", name: "RAW（各厂）", read: true, write: false, note: "系统 RAW 编解码器或 raw 插件" },
    FormatCap { ext: "svg", name: "SVG", read: true, write: false, note: "由自带 svg 解码插件提供" },
];

pub fn caps_for(ext: &str) -> Option<&'static FormatCap> {
    FORMATS.iter().find(|f| f.ext.eq_ignore_ascii_case(ext))
}

/// 挂到「打开方式 / 默认应用」里的图片扩展名列表。
pub const ASSOC_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "ico", "heic", "heif", "avif", "dds",
];
