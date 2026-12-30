//! WIC 解码（系统内置编解码器）。
//!
//! - 只用 WIC，不引第三方解码库；HEIC/RAW 等通过插件补（插件同样走 BGRA8 交付）。
//! - 统一输出 BGRA8、行优先、stride = w*4。
//! - EXIF 方向用自带的迷你 EXIF 解析（JPEG APP1 / TIFF IFD0），不依赖 WIC 元数据 PROPVARIANT。

use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat128bppRGBAFloat, GUID_WICPixelFormat24bppBGR,
    GUID_WICPixelFormat24bppRGB, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppBGR,
    GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat32bppRGBA, GUID_WICPixelFormat64bppRGBA,
    IWICImagingFactory, IWICPalette, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::core::{GUID, PCWSTR};

use crate::mapped::{MappedImage, PixelSource, alloc_zeroed_bytes};

pub struct Decoded {
    pub src_w: u32,
    pub src_h: u32,
    pub orientation: u16,
    pub pixels: PixelSource,
    pub decode_ms: f64,
    /// 源格式是否可能含 alpha（None = 未知，需要扫描像素确认）。
    pub has_alpha_hint: Option<bool>,
}

/// 只读文件头得到的尺寸信息，用于解码前的上限/内存/磁盘预算检查。
#[derive(Clone, Copy, Debug)]
pub struct ImageMeta {
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
    pub has_alpha: Option<bool>,
    /// 解码结果是否支持写入内存映射文件（WIC 路径支持，插件/自带原生解码暂不支持）。
    pub mapped_capable: bool,
}

/// 解码参数。
#[derive(Clone, Copy, Debug)]
pub struct DecodeOptions {
    /// 大图解码到临时映射文件，避免整图常驻堆内存。
    pub use_mapped: bool,
    /// 允许的最大像素数（0 或 u64::MAX 表示不限制）。
    pub max_pixels: u64,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self { use_mapped: false, max_pixels: u64::MAX }
    }
}

impl DecodeOptions {
    pub fn limited(max_decode_mp: u32, use_mapped: bool) -> Self {
        Self {
            use_mapped,
            max_pixels: (max_decode_mp as u64).saturating_mul(1_000_000),
        }
    }

    fn check_limit(&self, w: u32, h: u32) -> Result<(), String> {
        if self.max_pixels != u64::MAX
            && self.max_pixels > 0
            && (w as u64) * (h as u64) > self.max_pixels
        {
            return Err("这张图超过当前解码上限，先不打开（可在设置里调）".into());
        }
        Ok(())
    }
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

fn alpha_hint_of_guid(g: &GUID) -> Option<bool> {
    if *g == GUID_WICPixelFormat32bppBGRA
        || *g == GUID_WICPixelFormat32bppPBGRA
        || *g == GUID_WICPixelFormat32bppRGBA
        || *g == GUID_WICPixelFormat64bppRGBA
        || *g == GUID_WICPixelFormat128bppRGBAFloat
    {
        Some(true)
    } else if *g == GUID_WICPixelFormat24bppBGR
        || *g == GUID_WICPixelFormat24bppRGB
        || *g == GUID_WICPixelFormat32bppBGR
    {
        Some(false)
    } else {
        None
    }
}

/// 只读文件头拿尺寸与 alpha 线索，不分配像素缓冲。
pub fn probe_wic(path: &Path) -> Result<ImageMeta, String> {
    com_init();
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
    .map_err(|e| format!("打不开文件: {e}"))?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| format!("取帧失败: {e}"))?;
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { frame.GetSize(&mut w, &mut h) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0".into());
    }
    let has_alpha = unsafe { frame.GetPixelFormat() }
        .ok()
        .and_then(|g| alpha_hint_of_guid(&g));
    Ok(ImageMeta {
        width: w,
        height: h,
        orientation: exif_orientation(path).unwrap_or(1),
        has_alpha,
        mapped_capable: true,
    })
}

/// 预算用预探测（不分配像素）：插件提供可选 probe，WIC 走文件头读取。
pub fn probe_file_with_host(
    host: &crate::plugins::PluginHost,
    path: &Path,
) -> Option<ImageMeta> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(p) = host.decoder_for_ext(&ext) {
        if let Some((w, h)) = p.probe_size(path) {
            return Some(ImageMeta {
                width: w,
                height: h,
                orientation: exif_orientation(path).unwrap_or(1),
                has_alpha: None,
                mapped_capable: false,
            });
        }
        return None;
    }
    if host.has_decoder_for_ext(&ext) || is_plugin_only_ext(&ext) {
        return None;
    }
    if (crate::native::is_heif_ext(&ext) && crate::native::heif_available())
        || (crate::native::is_raw_ext(&ext) && crate::native::raw_available())
    {
        return probe_wic(path).ok().map(|mut m| {
            m.mapped_capable = false;
            m
        });
    }
    probe_wic(path).ok()
}

/// 用 WIC 解码一帧到 BGRA8。
pub fn decode_wic_with_options(path: &Path, opts: DecodeOptions) -> Result<Decoded, String> {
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
    .map_err(|e| format!("打不开文件: {e}"))?;

    let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| format!("取帧失败: {e}"))?;
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { frame.GetSize(&mut w, &mut h) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0".into());
    }
    // 转换器初始化前先做一次上限检查；正常路径 App 已在探测阶段拦截。
    opts.check_limit(w, h)?;
    let has_alpha_hint = unsafe { frame.GetPixelFormat() }
        .ok()
        .and_then(|g| alpha_hint_of_guid(&g));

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

    unsafe { conv.GetSize(&mut w, &mut h) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0".into());
    }
    opts.check_limit(w, h)?;

    let stride = w.checked_mul(4).ok_or_else(|| "图像宽度过大".to_string())?;
    let len_u64 = (stride as u64)
        .checked_mul(h as u64)
        .ok_or_else(|| "图像像素缓冲长度溢出".to_string())?;
    if len_u64 > usize::MAX as u64 {
        return Err("图像像素缓冲超出当前进程可寻址范围".into());
    }

    let pixels = if opts.use_mapped {
        let mut mapped = MappedImage::create(len_u64)?;
        unsafe { conv.CopyPixels(std::ptr::null(), stride, mapped.as_mut_slice()) }
            .map_err(|e| format!("拷贝像素失败: {e}"))?;
        PixelSource::Mapped(Arc::new(mapped))
    } else {
        let mut buf = alloc_zeroed_bytes(len_u64 as usize)?;
        unsafe { conv.CopyPixels(std::ptr::null(), stride, &mut buf) }
            .map_err(|e| format!("拷贝像素失败: {e}"))?;
        PixelSource::from_vec(buf)
    };

    // 关掉 COM 对象引用，尽快释放 WIC 内部缓冲。
    drop(conv);
    drop(frame);
    drop(decoder);
    drop(fac);

    let orientation = exif_orientation(path).unwrap_or(1);
    Ok(Decoded {
        src_w: w,
        src_h: h,
        orientation,
        pixels,
        decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
        has_alpha_hint,
    })
}

pub fn decode_wic(path: &Path) -> Result<Decoded, String> {
    decode_wic_with_options(path, DecodeOptions::default())
}

/// P2 首屏代理图：WIC BitmapScaler 流式缩放到 max_side 以内并转 BGRA。
/// 峰值内存只与输出尺寸相关，不分配整图缓冲；仅用于大图首屏预览，高清仍由映射整图提供。
pub fn decode_proxy_wic(path: &Path, max_side: u32) -> Result<Decoded, String> {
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
    .map_err(|e| format!("打不开文件: {e}"))?;
    let frame = unsafe { decoder.GetFrame(0) }.map_err(|e| format!("取帧失败: {e}"))?;
    let (mut w, mut h) = (0u32, 0u32);
    unsafe { frame.GetSize(&mut w, &mut h) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0".into());
    }
    let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
    if scale >= 1.0 {
        return Err("图片尺寸不需要代理图".into());
    }
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);

    let scaler = unsafe { fac.CreateBitmapScaler() }.map_err(|e| format!("缩放器创建失败: {e}"))?;
    unsafe { scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant) }
        .map_err(|e| format!("初始化缩放器失败: {e}"))?;
    let conv = unsafe { fac.CreateFormatConverter() }.map_err(|e| format!("转换器创建失败: {e}"))?;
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
    .map_err(|e| format!("像素格式转换失败: {e}"))?;
    let (mut cw, mut ch) = (0u32, 0u32);
    unsafe { conv.GetSize(&mut cw, &mut ch) }.map_err(|e| format!("取尺寸失败: {e}"))?;
    if cw == 0 || ch == 0 {
        return Err("代理图尺寸为 0".into());
    }
    let stride = cw.checked_mul(4).ok_or_else(|| "图像宽度过大".to_string())?;
    let len = (stride as usize)
        .checked_mul(ch as usize)
        .ok_or_else(|| "代理图像素缓冲长度溢出".to_string())?;
    let mut buf = alloc_zeroed_bytes(len)?;
    unsafe { conv.CopyPixels(std::ptr::null(), stride, &mut buf) }
        .map_err(|e| format!("拷贝代理图像素失败: {e}"))?;
    drop(conv);
    drop(scaler);
    drop(frame);
    drop(decoder);
    drop(fac);
    let orientation = exif_orientation(path).unwrap_or(1);
    Ok(Decoded {
        src_w: cw,
        src_h: ch,
        orientation,
        pixels: PixelSource::from_vec(buf),
        decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
        has_alpha_hint: None,
    })
}

/// 统一解码入口（含插件分发）：有启用的解码插件时优先走插件，插件关闭/缺失给明确提示，
/// 其余走内建 HEIC/RAW 与 WIC。
pub fn decode_file_with_host_opts(
    host: &crate::plugins::PluginHost,
    path: &Path,
    opts: DecodeOptions,
) -> Result<Decoded, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(p) = host.decoder_for_ext(&ext) {
        let t0 = Instant::now();
        let (w, h, pixels) = p.decode(path)?;
        opts.check_limit(w, h)?;
        return Ok(Decoded {
            src_w: w,
            src_h: h,
            orientation: 1,
            pixels: PixelSource::from_vec(pixels),
            decode_ms: t0.elapsed().as_secs_f64() * 1000.0,
            has_alpha_hint: None,
        });
    }
    if host.has_decoder_for_ext(&ext) {
        return Err(format!(
            "处理 .{ext} 的解码插件已被关闭，请在 设置 → 插件 中开启后重试"
        ));
    }
    if is_plugin_only_ext(&ext) {
        return Err("未找到 PSD/PSB 解码插件（plugins\\psd_decoder），请重新安装或检查插件目录".into());
    }
    decode_file_with_options(path, opts)
}

pub fn decode_file_with_host(
    host: &crate::plugins::PluginHost,
    path: &Path,
) -> Result<Decoded, String> {
    decode_file_with_host_opts(host, path, DecodeOptions::default())
}

/// 只由插件提供解码能力的扩展名（内建 WIC / HEIC / RAW 均不能读）。
pub fn is_plugin_only_ext(ext: &str) -> bool {
    matches!(ext, "psd" | "psb")
}

/// 统一解码入口：HEIC / RAW 先走自带的静态库，其余（含回退）走 WIC。
pub fn decode_file_with_options(path: &Path, opts: DecodeOptions) -> Result<Decoded, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(r) = crate::native::decode_native(path) {
        match r {
            Ok((w, h, pixels, ms)) => {
                opts.check_limit(w, h)?;
                return Ok(Decoded {
                    src_w: w,
                    src_h: h,
                    orientation: if crate::native::is_raw_ext(&ext) {
                        exif_orientation(path).unwrap_or(1)
                    } else {
                        1
                    },
                    pixels: PixelSource::from_vec(pixels),
                    decode_ms: ms,
                    has_alpha_hint: None,
                });
            }
            Err(_e) if crate::native::is_heif_ext(&ext) => {
                // 自带库失败仍给系统扩展一次机会（装了 HEIF 扩展的机器能兜住）
            }
            Err(e) => {
                // RAW：系统 RAW 编解码器也可能能用，失败再报自带库的错
                return decode_wic_with_options(path, opts).map_err(|_| e);
            }
        }
    }
    decode_wic_with_options(path, opts)
}

pub fn decode_file(path: &Path) -> Result<Decoded, String> {
    decode_file_with_options(path, DecodeOptions::default())
}

/// 缩略图解码（含插件分发）：插件扩展名优先走解码插件，关闭或缺失时不回退 WIC。
pub fn decode_thumb_with_host(
    host: &crate::plugins::PluginHost,
    path: &Path,
    max_side: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.has_decoder_for_ext(&ext) {
        let p = host.decoder_for_ext(&ext)?;
        let (w, h, bgra) = p.decode(path).ok()?;
        let (tw, th, small) = scale_box(w, h, &bgra, max_side);
        return Some((tw, th, small));
    }
    if is_plugin_only_ext(&ext) {
        return None;
    }
    decode_thumb(path, max_side)
}

/// 缩略图解码：走 WIC 的 BitmapScaler，只解码到 max_side 边长以内。
/// 返回 (宽, 高, BGRA8)。HEIC/RAW 先整体解码再盒式缩，保证缩略图浮层里也能看到预览。
pub fn decode_thumb(path: &Path, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    // 缩略图与主视图保持同一显示方向：EXIF Orientation 在缩放后统一转正。
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(Ok((w, h, px, _))) = crate::native::decode_native(path) {
        let o = if crate::native::is_raw_ext(&ext) { exif_orientation(path).unwrap_or(1) } else { 1 };
        let (tw, th, small) = scale_box(w, h, &px, max_side);
        return Some(crate::tiler::apply_orientation_bgra(tw, th, &small, o));
    }
    let o = exif_orientation(path).unwrap_or(1);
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
    let mut buf = alloc_zeroed_bytes((stride as usize) * (ch as usize)).ok()?;
    unsafe { conv.CopyPixels(std::ptr::null(), stride, &mut buf) }.ok()?;
    Some(crate::tiler::apply_orientation_bgra(cw, ch, &buf, o))
}

/// 盒式缩小（只用于缩略图，质量够看且够快）。
fn scale_box(w: u32, h: u32, bgra: &[u8], max_side: u32) -> (u32, u32, Vec<u8>) {
    let scale = (max_side as f32 / w as f32)
        .min(max_side as f32 / h as f32)
        .min(1.0);
    if scale >= 1.0 {
        return (w, h, bgra.to_vec());
    }
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    let mut out = vec![0u8; (tw as usize) * (th as usize) * 4];
    let step_x = w as f32 / tw as f32;
    let step_y = h as f32 / th as f32;
    for y in 0..th {
        let y0 = (y as f32 * step_y) as u32;
        let y1 = (((y as f32 + 1.0) * step_y) as u32).max(y0 + 1).min(h);
        for x in 0..tw {
            let x0 = (x as f32 * step_x) as u32;
            let x1 = (((x as f32 + 1.0) * step_x) as u32).max(x0 + 1).min(w);
            let (mut b, mut g, mut r, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let s = ((sy * w + sx) * 4) as usize;
                    b += bgra[s] as u32;
                    g += bgra[s + 1] as u32;
                    r += bgra[s + 2] as u32;
                    a += bgra[s + 3] as u32;
                    n += 1;
                }
            }
            let n = n.max(1);
            let d = ((y * tw + x) * 4) as usize;
            out[d] = (b / n) as u8;
            out[d + 1] = (g / n) as u8;
            out[d + 2] = (r / n) as u8;
            out[d + 3] = (a / n) as u8;
        }
    }
    (tw, th, out)
}

/// 只读文件头部若干字节（EXIF 方向、TIFF IFD0 通常都在文件开头附近）。
fn read_head(path: &Path, max_bytes: usize) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let mut n = 0usize;
    loop {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => {
                n += k;
                if n >= max_bytes {
                    break;
                }
            }
            Err(_) => return None,
        }
    }
    buf.truncate(n);
    Some(buf)
}

/// 迷你 EXIF：返回 Orientation（1..8）。失败返回 None。
pub fn exif_orientation(path: &Path) -> Option<u16> {
    let data = read_head(path, 4 * 1024 * 1024)?;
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
    FormatCap { ext: "heic", name: "HEIC", read: true, write: false, note: "自带 libheif 解码，不依赖系统扩展" },
    FormatCap { ext: "heif", name: "HEIF", read: true, write: false, note: "同上" },
    FormatCap { ext: "avif", name: "AVIF", read: true, write: false, note: "系统装了 AV1 扩展即读" },
    FormatCap { ext: "jxl", name: "JPEG XL", read: false, write: false, note: "需插件" },
    FormatCap { ext: "raw", name: "RAW（各厂）", read: true, write: false, note: "自带 LibRaw 解码（cr2/cr3/nef/arw/dng/raf/orf/rw2…）" },
    FormatCap { ext: "cr2", name: "Canon RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "cr3", name: "Canon RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "crw", name: "Canon RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "nef", name: "Nikon RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "nrw", name: "Nikon RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "arw", name: "Sony RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "srf", name: "Sony RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "sr2", name: "Sony RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "dng", name: "DNG", read: true, write: false, note: "自带 LibRaw（未启用 ZLIB，部分无损 DNG 不支持）" },
    FormatCap { ext: "raf", name: "Fuji RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "orf", name: "Olympus RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "rw2", name: "Panasonic RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "pef", name: "Pentax RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "srw", name: "Samsung RAW", read: true, write: false, note: "自带 LibRaw" },
    FormatCap { ext: "svg", name: "SVG", read: true, write: false, note: "由自带 svg 解码插件提供" },
    FormatCap { ext: "psd", name: "Photoshop PSD", read: true, write: false, note: "由自带 psd 解码插件提供（RGB/RGBA、16 位、灰度、CMYK）" },
    FormatCap { ext: "psb", name: "Photoshop PSB", read: true, write: false, note: "由自带 psd 解码插件提供（大文档，取合成图）" },
];

pub fn caps_for(ext: &str) -> Option<&'static FormatCap> {
    FORMATS.iter().find(|f| f.ext.eq_ignore_ascii_case(ext))
}

/// 挂到「打开方式 / 默认应用」里的图片扩展名列表。
pub const ASSOC_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "bmp", "gif", "tif", "tiff", "webp", "ico", "heic", "heif", "avif", "dds",
    "cr2", "cr3", "nef", "arw", "dng", "raf", "orf", "rw2", "psd", "psb",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::{SaveOpts, write_image};

    #[test]
    fn proxy_decode_scales_down_and_outputs_bgra() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("_target/proxy_rt");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("proxy_rt.png");
        let (w, h) = (256u32, 128u32);
        let mut src = vec![0u8; (w * h * 4) as usize];
        for i in (0..src.len()).step_by(4) {
            src[i] = 200;
            src[i + 1] = 120;
            src[i + 2] = 40;
            src[i + 3] = 255;
        }
        let opts = SaveOpts { quality: 100, keep_exif: false, keep_icc: false, allow_overwrite: true, src: None };
        write_image(&p, w, h, &src, &opts).unwrap();
        assert!(decode_proxy_wic(&p, w).is_err(), "尺寸不超过 max_side 时不需要代理图");
        let d = decode_proxy_wic(&p, 64).unwrap();
        assert_eq!((d.src_w, d.src_h), (64, 32));
        assert_eq!(d.pixels.len(), 64 * 32 * 4);
        assert!(!d.pixels.is_mapped());
        let s = d.pixels.as_slice();
        assert!(s[0] > 150 && s[1] > 80 && s[2] > 20, "BGRA 颜色应接近源图: {:?}", &s[0..4]);
        assert!(s[3] > 200);
        let _ = std::fs::remove_file(&p);
    }
}
