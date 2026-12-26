//! 写盘：只走「另存为 / 保存副本」，不覆盖原图；不做 EXIF 方向透传（新文件天然 Orientation=1）。

use std::path::Path;

use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatGif, GUID_ContainerFormatIco,
    GUID_ContainerFormatJpeg, GUID_ContainerFormatPng, GUID_ContainerFormatTiff, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::PCWSTR;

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

/// 支持写出的扩展名（第一版）。
pub const WRITE_EXTS: &[&str] = &["jpg", "png", "bmp", "tif", "gif", "ico"];

/// 把 BGRA8 位图写到一个**新文件**。
pub fn save_bgra(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<(), String> {
    if path.exists() {
        return Err("目标文件已存在：只允许写新文件/覆盖用户明确选择的另存为目标".into());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let guid = container_guid(&ext).ok_or_else(|| format!("不支持写出的格式: {ext}"))?;

    unsafe {
        let fac: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let stream = fac.CreateStream().map_err(|e| e.to_string())?;
        let wpath = wide(&path.display().to_string());
        stream.InitializeFromFilename(PCWSTR(wpath.as_ptr()), GENERIC_WRITE.0)
            .map_err(|e| format!("创建输出流失败: {e}"))?;

        let enc = fac.CreateEncoder(&guid, std::ptr::null()).map_err(|e| format!("创建编码器失败: {e}"))?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache).map_err(|e| e.to_string())?;

        let mut frame: Option<windows::Win32::Graphics::Imaging::IWICBitmapFrameEncode> = None;
        let mut props: Option<windows::Win32::System::Com::StructuredStorage::IPropertyBag2> = None;
        enc.CreateNewFrame(&mut frame, &mut props).map_err(|e| e.to_string())?;
        let frame = frame.ok_or("拿不到帧编码器")?;
        if let Some(p) = &props {
            frame.Initialize(p).map_err(|e| e.to_string())?;
        }
        frame.SetSize(w, h).map_err(|e| e.to_string())?;
        let mut pf = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut pf).map_err(|e| format!("设置像素格式失败: {e}"))?;

        let stride = w * 4;
        frame.WritePixels(h, stride, bgra)
            .map_err(|e| format!("写像素失败: {e}"))?;
        frame.Commit().map_err(|e| e.to_string())?;
        enc.Commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 另存为时生成「副本」文件名：`name_copy.jpg`、`name_copy_2.jpg`。
pub fn copy_path(origin: &Path, ext: &str) -> std::path::PathBuf {
    let stem = origin.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "image".into());
    let dir = origin.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::path::PathBuf::from("."));
    let mut cand = dir.join(format!("{stem}_copy.{ext}"));
    let mut n = 2;
    while cand.exists() {
        cand = dir.join(format!("{stem}_copy_{n}.{ext}"));
        n += 1;
    }
    cand
}

