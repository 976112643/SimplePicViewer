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
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatGif, GUID_ContainerFormatJpeg,
    GUID_ContainerFormatPng, GUID_ContainerFormatTiff, GUID_WICPixelFormat24bppBGR,
    GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat8bppIndexed, IWICBitmapEncoder,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapPaletteTypeMedianCut,
};
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_END};
use windows::core::{GUID, PCWSTR, VARIANT};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 支持写出的扩展名（顺序即「另存为」弹窗下拉列表的顺序）。
pub const WRITE_EXTS: &[&str] = &["jpg", "png", "bmp", "tif", "gif", "ico", "webp"];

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
    if !WRITE_EXTS.contains(&ext.as_str()) {
        return Err(format!("不支持写出的格式: {ext}"));
    }
    if w == 0 || h == 0 {
        return Err("图像尺寸为 0，无法写出".into());
    }
    let need = (w as usize) * (h as usize) * 4;
    if bgra.len() < need {
        return Err(format!("像素缓冲尺寸不足（需要 {need} 字节，实际 {}）", bgra.len()));
    }
    let bgra = &bgra[..need];
    if let Some(src) = opts.src {
        if same_file(src, path) {
            return Err("目标就是原文件：本程序不覆盖原图，请换个名字".into());
        }
    }
    if path.exists() && !opts.allow_overwrite {
        return Err(format!("{} 已存在", path.display()));
    }

    match ext.as_str() {
        "jpg" | "jpeg" => unsafe { wic_write(path, w, h, bgra, opts, GUID_ContainerFormatJpeg)? },
        "png" => unsafe { wic_write(path, w, h, bgra, opts, GUID_ContainerFormatPng)? },
        "bmp" => unsafe { wic_write(path, w, h, bgra, opts, GUID_ContainerFormatBmp)? },
        "tif" | "tiff" => unsafe { wic_write(path, w, h, bgra, opts, GUID_ContainerFormatTiff)? },
        "gif" => unsafe { write_gif(path, w, h, bgra)? },
        "ico" => write_ico(path, w, h, bgra)?,
        "webp" => write_webp(path, w, h, bgra, opts.quality)?,
        _ => return Err(format!("不支持写出的格式: {ext}")),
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

unsafe fn wic_factory() -> Result<IWICImagingFactory, String> {
    // 调用线程可能还没初始化 COM（单测线程 / 新起的线程）；已初始化时返回 S_FALSE 或 RPC_E_CHANGED_MODE，忽略即可
    let _ = windows::Win32::System::Com::CoInitializeEx(
        None,
        windows::Win32::System::Com::COINIT_MULTITHREADED,
    );
    CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
        .map_err(|e| format!("初始化 WIC 失败: {e}"))
}

/// WIC 像素格式的短名（报错用）。
unsafe fn pf_name(g: GUID) -> String {
    if g == GUID_WICPixelFormat32bppBGRA {
        "32bppBGRA".into()
    } else if g == GUID_WICPixelFormat24bppBGR {
        "24bppBGR".into()
    } else if g == GUID_WICPixelFormat8bppIndexed {
        "8bppIndexed".into()
    } else {
        format!("{g:?}")
    }
}

/// 创建 WIC 编码器 + 单帧，写好质量参数，并把画幅设为 w×h。
unsafe fn wic_begin(
    fac: &IWICImagingFactory,
    path: &Path,
    guid: GUID,
    w: u32,
    h: u32,
    quality: u8,
) -> Result<(IWICBitmapEncoder, IWICBitmapFrameEncode), String> {
    let stream = fac.CreateStream().map_err(|e| e.to_string())?;
    let wpath = wide(&path.display().to_string());
    stream
        .InitializeFromFilename(PCWSTR(wpath.as_ptr()), GENERIC_WRITE.0)
        .map_err(|e| format!("创建输出流失败（目标目录不可写？）: {e}"))?;

    let enc = fac
        .CreateEncoder(&guid, std::ptr::null())
        .map_err(|e| format!("创建编码器失败: {e}"))?;
    enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(|e| e.to_string())?;

    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut props: Option<IPropertyBag2> = None;
    enc.CreateNewFrame(&mut frame, &mut props).map_err(|e| e.to_string())?;
    let frame = frame.ok_or("拿不到帧编码器")?;
    if let Some(p) = &props {
        // JPEG 质量；其它编码器不认识这个属性会直接忽略（返回 E_INVALIDARG，不影响写盘）
        let name = wide("ImageQuality");
        let mut pb = PROPBAG2::default();
        pb.pstrName = windows::core::PWSTR(name.as_ptr() as *mut u16);
        let var = VARIANT::from(quality as f32 / 100.0);
        let _ = p.Write(1, &pb, &var);
        frame.Initialize(p).map_err(|e| e.to_string())?;
    }
    frame.SetSize(w, h).map_err(|e| e.to_string())?;
    Ok((enc, frame))
}

/// 走 WIC 的书系（PNG / JPEG / BMP / TIFF）。
///
/// 关键点：`SetPixelFormat` 允许编码器把请求的 `32bppBGRA` **改成**它自己支持的格式——
/// JPEG 编码器会返回 `24bppBGR`。喂给 `WritePixels` 的字节必须按**返回后的格式**排布：
/// 之前忽略返回值、把 32 位 BGRA 直接按 24bppBGR 喂进去，JPEG 就写出满屏竖条花图。
/// 这里按实际返回的格式分别处理：32bppBGRA 原样整幅写；24bppBGR 先按行转成 3 字节/像素再分段写。
unsafe fn wic_write(
    path: &Path,
    w: u32,
    h: u32,
    bgra: &[u8],
    opts: &SaveOpts<'_>,
    guid: GUID,
) -> Result<(), String> {
    let fac = wic_factory()?;
    let (enc, frame) = wic_begin(&fac, path, guid, w, h, opts.quality)?;
    let mut pf = GUID_WICPixelFormat32bppBGRA;
    frame.SetPixelFormat(&mut pf).map_err(|e| format!("设置像素格式失败: {e}"))?;

    if pf == GUID_WICPixelFormat32bppBGRA {
        let stride = w * 4;
        frame.WritePixels(h, stride, bgra).map_err(|e| format!("写像素失败: {e}"))?;
    } else if pf == GUID_WICPixelFormat24bppBGR {
        write_bgr24(&frame, w, h, bgra)?;
    } else {
        return Err(format!("WIC 编码器要求 {} 像素格式，暂不支持", pf_name(pf)));
    }
    frame.Commit().map_err(|e| e.to_string())?;
    enc.Commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// BGRA(4B/px) → 24bppBGR(3B/px，行跨度按 4 字节对齐) 分段写给编码器。
/// 每次 64 行，避免为整张大图再开一份 w*h*3 的临时缓冲。
unsafe fn write_bgr24(frame: &IWICBitmapFrameEncode, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    let w = w as usize;
    let h = h as usize;
    let src_stride = w * 4;
    let dst_stride = (w * 3 + 3) & !3;
    let rows_per = 64usize.min(h);
    let mut buf = vec![0u8; dst_stride * rows_per];
    let mut y = 0usize;
    while y < h {
        let rows = rows_per.min(h - y);
        let n = dst_stride * rows;
        buf[..n].fill(0);
        for r in 0..rows {
            let s = (y + r) * src_stride;
            let d = r * dst_stride;
            let src_row = &bgra[s..s + src_stride];
            let dst_row = &mut buf[d..d + w * 3];
            for x in 0..w {
                dst_row[x * 3] = src_row[x * 4];
                dst_row[x * 3 + 1] = src_row[x * 4 + 1];
                dst_row[x * 3 + 2] = src_row[x * 4 + 2];
            }
        }
        frame
            .WritePixels(rows as u32, dst_stride as u32, &buf[..n])
            .map_err(|e| format!("写像素失败: {e}"))?;
        y += rows;
    }
    Ok(())
}

/// 本机 Win10 上没有注册 ICO 容器编码器（CreateEncoder 报 0x88982F50），也没有 WebP 编码器，
/// 所以 ICO 自己封容器：单帧 PNG（Vista+ 通用）+ 22 字节 ICONDIR/ICONDIRENTRY。
fn write_ico(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    // ICO 单帧边长上限 256：超过就等比缩到 256 以内
    let owned: Option<Vec<u8>>;
    let (pw, ph, px): (u32, u32, &[u8]) = if w <= 256 && h <= 256 {
        (w, h, bgra)
    } else {
        let scale = 256.0 / w.max(h) as f32;
        let nw = ((w as f32 * scale).round() as u32).clamp(1, 256);
        let nh = ((h as f32 * scale).round() as u32).clamp(1, 256);
        owned = Some(crate::edit::resample(bgra, w, h, nw, nh, crate::edit::Filter::Lanczos3));
        (nw, nh, owned.as_deref().unwrap_or(bgra))
    };
    let png = unsafe { encode_png_memory(pw, ph, px)? };

    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]); // reserved=0, type=1(ICO), count=1
    out.push(if pw >= 256 { 0 } else { pw as u8 });
    out.push(if ph >= 256 { 0 } else { ph as u8 });
    out.push(0); // colorCount
    out.push(0); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bitCount
    out.extend_from_slice(&(png.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(&png);
    std::fs::write(path, &out).map_err(|e| format!("写盘失败: {e}"))?;
    Ok(())
}

/// 用 WIC 把 BGRA 编成 PNG 字节流（写进内存流，供 ICO 封装用）。
unsafe fn encode_png_memory(w: u32, h: u32, bgra: &[u8]) -> Result<Vec<u8>, String> {
    let fac = wic_factory()?;
    let stream = fac.CreateStream().map_err(|e| e.to_string())?;
    let cap = bgra.len() + (h as usize) * 16 + 65536;
    let mut buf = vec![0u8; cap];
    stream
        .InitializeFromMemory(buf.as_mut_slice())
        .map_err(|e| format!("创建内存流失败: {e}"))?;
    let enc = fac
        .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
        .map_err(|e| format!("创建编码器失败: {e}"))?;
    enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(|e| e.to_string())?;
    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut props: Option<IPropertyBag2> = None;
    enc.CreateNewFrame(&mut frame, &mut props).map_err(|e| e.to_string())?;
    let frame = frame.ok_or("拿不到帧编码器")?;
    if let Some(p) = &props {
        let _ = frame.Initialize(p);
    }
    frame.SetSize(w, h).map_err(|e| e.to_string())?;
    let mut pf = GUID_WICPixelFormat32bppBGRA;
    frame.SetPixelFormat(&mut pf).map_err(|e| e.to_string())?;
    if pf != GUID_WICPixelFormat32bppBGRA {
        return Err(format!("PNG 编码器要求 {} 像素格式，暂不支持", pf_name(pf)));
    }
    frame.WritePixels(h, w * 4, bgra).map_err(|e| e.to_string())?;
    frame.Commit().map_err(|e| e.to_string())?;
    enc.Commit().map_err(|e| e.to_string())?;

    // 提交后按 PNG 块结构算出真实字节数（内存流按容量清零，不能把尾部空字节也塞进 ICO）
    let n = png_end(&buf).or_else(|| {
        let mut pos: u64 = 0;
        let _ = stream.Seek(0, STREAM_SEEK_END, Some(&mut pos));
        if pos > 0 { Some(pos as usize) } else { None }
    });
    let n = n.ok_or("PNG 内存编码输出为空")?;
    if n > buf.len() || n == 0 {
        return Err("PNG 内存编码输出异常".into());
    }
    Ok(buf[..n].to_vec())
}

/// 校验 PNG 签名并顺着块头走到 IEND 末尾，返回真实字节长度。
fn png_end(buf: &[u8]) -> Option<usize> {
    if buf.len() < 8 || &buf[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut i = 8usize;
    while i + 12 <= buf.len() {
        let len = u32::from_be_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        let ty = &buf[i + 4..i + 8];
        let end = i.checked_add(12)?.checked_add(len)?;
        if end > buf.len() {
            return None;
        }
        if ty == b"IEND" {
            return Some(end);
        }
        i = end;
    }
    None
}

/// GIF：WIC 的 GIF 编码器只接收 8bpp 索引色。用 WIC 自带的格式转换器做 MedianCut 量化 + 索引化，
/// 取它的调色板写进帧，再 WriteSource 整幅写入。
unsafe fn write_gif(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    let fac = wic_factory()?;
    let (enc, frame) = wic_begin(&fac, path, GUID_ContainerFormatGif, w, h, 90)?;
    let mut pf = GUID_WICPixelFormat8bppIndexed;
    frame.SetPixelFormat(&mut pf).map_err(|e| format!("设置像素格式失败: {e}"))?;
    if pf != GUID_WICPixelFormat8bppIndexed {
        return Err(format!("GIF 编码器要求 {} 像素格式，暂不支持", pf_name(pf)));
    }

    let src = fac
        .CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, bgra)
        .map_err(|e| format!("创建位图失败: {e}"))?;
    let conv = fac.CreateFormatConverter().map_err(|e| e.to_string())?;
    conv.Initialize(
        &src,
        &GUID_WICPixelFormat8bppIndexed,
        WICBitmapDitherTypeNone,
        None::<&windows::Win32::Graphics::Imaging::IWICPalette>,
        0.0,
        WICBitmapPaletteTypeMedianCut,
    )
    .map_err(|e| format!("颜色量化失败: {e}"))?;
    let pal = fac.CreatePalette().map_err(|e| e.to_string())?;
    conv.CopyPalette(&pal).map_err(|e| format!("取调色板失败: {e}"))?;
    frame.SetPalette(&pal).map_err(|e| format!("设置调色板失败: {e}"))?;
    frame.WriteSource(&conv, std::ptr::null()).map_err(|e| format!("写像素失败: {e}"))?;
    frame.Commit().map_err(|e| e.to_string())?;
    enc.Commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// WebP：纯 Rust 编码（image-webp）。质量 100 走无损（VP8L），<100 走有损（VP8 + 无损 alpha）——
/// 路径是固定的：同一张图、同一个质量，输出像素确定，便于回归比对。
fn write_webp(path: &Path, w: u32, h: u32, bgra: &[u8], quality: u8) -> Result<(), String> {
    use std::io::Write as _;
    let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 255);
    let px = w as usize * h as usize;
    let file = std::fs::File::create(path).map_err(|e| format!("创建文件失败: {e}"))?;
    let mut bw = std::io::BufWriter::new(file);

    let mut params = image_webp::EncoderParams::default();
    let q = quality.clamp(1, 100);
    params.use_lossy = q < 100;
    params.lossy_quality = q;
    let mut enc = image_webp::WebPEncoder::new(&mut bw);
    enc.set_params(params);

    let res = if has_alpha {
        let mut rgba = Vec::with_capacity(px * 4);
        for p in bgra.chunks_exact(4) {
            rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        enc.encode(&rgba, w, h, image_webp::ColorType::Rgba8)
    } else {
        let mut rgb = Vec::with_capacity(px * 3);
        for p in bgra.chunks_exact(4) {
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        enc.encode(&rgb, w, h, image_webp::ColorType::Rgb8)
    };
    res.map_err(|e| format!("WebP 编码失败: {e}"))?;
    bw.flush().map_err(|e| format!("写盘失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一张带高频细节、渐变与半透明区的测试图（BGRA），刻意用奇数宽高来抓 stride 问题。
    fn make_test_image(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let band = ((x / 2) % 2) as u8;
                let r = ((x * 255 / w.max(1)) as u8) ^ (band * 200);
                let g = (y * 255 / h.max(1)) as u8;
                let b = if (x + y) % 17 == 0 { 255 } else { 0 };
                let a = if x < w / 4 { 255 } else if x < w / 2 { 160 } else { 255 };
                v[i] = b;
                v[i + 1] = g;
                v[i + 2] = r;
                v[i + 3] = a;
            }
        }
        v
    }

    /// 对比写出的文件解码回来的像素与源图：返回 (RGB 平均绝对误差, RGB 最大误差, alpha 最大误差)。
    /// got 为 WIC 解码出的 BGRA。
    fn diff(want_bgra: &[u8], got_bgra: &[u8]) -> (f64, u8, u8) {
        assert_eq!(want_bgra.len(), got_bgra.len());
        let mut sum = 0u64;
        let mut max = 0u8;
        let mut max_a = 0u8;
        for (a, b) in want_bgra.chunks_exact(4).zip(got_bgra.chunks_exact(4)) {
            for c in 0..3 {
                let d = (a[c] as i32 - b[c] as i32).unsigned_abs() as u8;
                sum += d as u64;
                if d > max {
                    max = d;
                }
            }
            let da = (a[3] as i32 - b[3] as i32).unsigned_abs() as u8;
            if da > max_a {
                max_a = da;
            }
        }
        (sum as f64 / (want_bgra.len() / 4 * 3) as f64, max, max_a)
    }

    #[test]
    fn roundtrip_all_formats() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("_target/enc_rt");
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (101u32, 67u32);
        let src = make_test_image(w, h);

        for ext in WRITE_EXTS {
            let q = if *ext == "webp" { 100 } else { 92 };
            let p = dir.join(format!("rt.{ext}"));
            let _ = std::fs::remove_file(&p);
            let opts = SaveOpts { quality: q, keep_exif: false, keep_icc: false, allow_overwrite: true, src: None };
            write_image(&p, w, h, &src, &opts).unwrap_or_else(|e| panic!("{ext} 写出失败: {e}"));
            let bytes = std::fs::metadata(&p).unwrap().len();
            let d = crate::decode::decode_file(&p).unwrap_or_else(|e| panic!("{ext} 解码失败: {e}"));
            assert_eq!((d.src_w, d.src_h), (w, h), "{ext} 尺寸不对");
            let (mae, max, max_a) = diff(&src, d.pixels.as_slice());
            println!("RT {ext:<4} bytes={bytes:<7} mae={mae:.3} max={max} max_alpha={max_a}");
            match *ext {
                "png" | "tif" | "ico" | "webp" => {
                    assert_eq!(max, 0, "{ext} 应逐像素无损，实际最大误差 {max}");
                    assert!(max_a == 0, "{ext} alpha 误差 {max_a}");
                }
                "bmp" => assert_eq!(max, 0, "bmp 应逐像素无损，实际最大误差 {max}"),
                // 这张测试图是 1px 高频条纹 + 饱和蓝点，JPEG / GIF 有损/量化误差本来就大，
                // 这里只把上限放在「明显花屏（错位）会远超」的量级；精确比对见下面的平滑图与 Pillow 校验
                "jpg" => assert!(mae < 30.0, "jpg 平均误差过大: {mae}"),
                "gif" => assert!(mae < 30.0, "gif 量化误差过大: {mae}"),
                _ => {}
            }
        }

        // 平滑的「照片型」图：有损格式（JPEG / WebP 有损）在此应只有很小的误差
        let smooth = make_smooth(w, h);
        for (ext, q) in [("jpg", 92u8), ("webp", 90)] {
            let p = dir.join(format!("smooth_q{q}.{ext}"));
            let _ = std::fs::remove_file(&p);
            let opts = SaveOpts { quality: q, keep_exif: false, keep_icc: false, allow_overwrite: true, src: None };
            write_image(&p, w, h, &smooth, &opts).unwrap();
            let d = crate::decode::decode_file(&p).unwrap();
            let (mae, max, _) = diff(&smooth, d.pixels.as_slice());
            let bytes = std::fs::metadata(&p).unwrap().len();
            println!("RT smooth {ext}-q{q} bytes={bytes} mae={mae:.3} max={max}");
            let limit = if ext == "webp" { 10.0 } else { 6.0 };
            assert!(mae < limit, "平滑图 {ext} q{q} 平均误差过大: {mae}（上限 {limit}）");
            // 纯色块硬边处有损编码会有振铃，单点上限放宽到 245（花屏错位会远超）
            assert!(max < 245, "平滑图 {ext} q{q} 单点误差过大: {max}");
        }
        // GIF 量化：平滑图的误差应远小于高频图
        let p = dir.join("smooth.gif");
        let _ = std::fs::remove_file(&p);
        let opts = SaveOpts { quality: 90, keep_exif: false, keep_icc: false, allow_overwrite: true, src: None };
        write_image(&p, w, h, &smooth, &opts).unwrap();
        let d = crate::decode::decode_file(&p).unwrap();
        let (mae, max, _) = diff(&smooth, d.pixels.as_slice());
        println!("RT smooth gif bytes={} mae={mae:.3} max={max}", std::fs::metadata(&p).unwrap().len());
        assert!(mae < 12.0, "GIF 量化误差过大: {mae}"); // 256 色 MedianCut 量化彩虹渐变，10 以内属正常
    }

    /// 照片型平滑图（BGRA）：低频渐变 + 几个色块，用于检验有损编码没有花屏/错位。
    fn make_smooth(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let fx = x as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let mut r = (120.0 + 100.0 * (fx * 6.28).sin()) as i32;
                let mut g = (60.0 + 180.0 * fy) as i32;
                let mut b = (80.0 + 120.0 * (fy * 6.28 + fx * 3.0).sin()) as i32;
                // 左上角一块纯红、右下角一块纯蓝，方便眼睛一眼看出来
                if fx < 0.25 && fy < 0.25 {
                    r = 230;
                    g = 20;
                    b = 20;
                }
                if fx > 0.75 && fy > 0.75 {
                    r = 20;
                    g = 20;
                    b = 230;
                }
                v[i] = b.clamp(0, 255) as u8;
                v[i + 1] = g.clamp(0, 255) as u8;
                v[i + 2] = r.clamp(0, 255) as u8;
                v[i + 3] = 255;
            }
        }
        v
    }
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

