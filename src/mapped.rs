//! 大图像素存储：普通图片用内存，大图用临时文件 + 内存映射。
//!
//! 映射文件在 `%LOCALAPPDATA%\SimplePicViewer\cache\decode\` 下创建，
//! `MappedImage` 析构时按「解除映射 → 关闭句柄 → 删除文件」清理。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows::core::PCWSTR;

static MAP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 安全分配一块清零的字节缓冲；分配失败返回错误而不是直接中止进程。
pub fn alloc_zeroed_bytes(len: usize) -> Result<Vec<u8>, String> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let mut buf: Vec<u8> = Vec::new();
    buf.try_reserve_exact(len)
        .map_err(|_| format!("内存不足，无法分配约 {} MB 的图片缓冲", len / (1024 * 1024)))?;
    buf.resize(len, 0);
    Ok(buf)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

pub struct MappedImage {
    view: *mut u8,
    len: usize,
    mapping: HANDLE,
    file: HANDLE,
    path: PathBuf,
}

// 映射区在生命周期内只读/初始化写入，跨线程访问由上层同步；句柄只用于析构清理。
unsafe impl Send for MappedImage {}
unsafe impl Sync for MappedImage {}

impl MappedImage {
    /// 创建指定长度的临时映射文件（单位：字节）。
    pub fn create(len: u64) -> Result<Self, String> {
        if len == 0 || len > usize::MAX as u64 {
            return Err("大图缓存尺寸无效".into());
        }
        let len = len as usize;
        let dir = crate::budget::decode_cache_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("创建大图缓存目录失败：{e}"))?;
        let seq = MAP_SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = dir.join(format!(
            "{}-{}-{}.bgra",
            std::process::id(),
            ts,
            seq
        ));
        let wpath = wide(&path);
        let file = unsafe {
            CreateFileW(
                PCWSTR(wpath.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ,
                None,
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .map_err(|e| format!("创建大图临时文件失败：{e}"))?;

        let mapping = unsafe {
            CreateFileMappingW(
                file,
                None,
                PAGE_READWRITE,
                (len as u64 >> 32) as u32,
                len as u32,
                None,
            )
        };
        let mapping = match mapping {
            Ok(h) => h,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(file);
                }
                let _ = std::fs::remove_file(&path);
                return Err(format!("创建大图内存映射失败：{e}"));
            }
        };

        let view = unsafe { MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, len) };
        if view.Value.is_null() {
            unsafe {
                let _ = CloseHandle(mapping);
                let _ = CloseHandle(file);
            }
            let _ = std::fs::remove_file(&path);
            return Err("映射大图缓存视图失败".into());
        }

        Ok(Self {
            view: view.Value as *mut u8,
            len,
            mapping,
            file,
            path,
        })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn as_slice(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.view, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.view, self.len) }
    }
}

impl Drop for MappedImage {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view as *mut core::ffi::c_void,
            });
            let _ = CloseHandle(self.mapping);
            let _ = CloseHandle(self.file);
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 已解码图片的像素后端：小图放在内存，大图放在临时映射文件。
#[derive(Clone)]
pub enum PixelSource {
    Memory(Arc<Vec<u8>>),
    Mapped(Arc<MappedImage>),
}

impl PixelSource {
    pub fn from_vec(v: Vec<u8>) -> Self {
        PixelSource::Memory(Arc::new(v))
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            PixelSource::Memory(v) => v.as_slice(),
            PixelSource::Mapped(m) => m.as_slice(),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            PixelSource::Memory(v) => v.len(),
            PixelSource::Mapped(m) => m.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn is_mapped(&self) -> bool {
        matches!(self, PixelSource::Mapped(_))
    }

    /// 内存后端可直接复用 Arc；映射后端返回 None。
    pub fn memory_arc(&self) -> Option<Arc<Vec<u8>>> {
        match self {
            PixelSource::Memory(v) => Some(v.clone()),
            PixelSource::Mapped(_) => None,
        }
    }

    /// 复制为普通 Vec（用于编辑、旋转等必须持有可写工作缓冲的场景），失败返回错误。
    pub fn try_to_vec(&self) -> Result<Vec<u8>, String> {
        let src = self.as_slice();
        let mut out: Vec<u8> = Vec::new();
        out.try_reserve_exact(src.len())
            .map_err(|_| "内存不足，无法展开大图像素缓冲".to_string())?;
        out.extend_from_slice(src);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{DecodeOptions, decode_file_with_options};
    use crate::encode::{SaveOpts, write_image};

    fn cache_files() -> Vec<PathBuf> {
        let dir = crate::budget::decode_cache_dir();
        let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("bgra"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    #[test]
    fn allocation_failure_returns_error() {
        let r = alloc_zeroed_bytes(usize::MAX);
        assert!(r.is_err());
    }

    #[test]
    fn mapped_decode_roundtrip_and_cleanup() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("_target/mapped_rt");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("mapped_rt.png");
        let (w, h) = (37u32, 23u32);
        let mut src = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                src[i] = (x * 7) as u8;
                src[i + 1] = (y * 11) as u8;
                src[i + 2] = ((x + y) * 5) as u8;
                src[i + 3] = 255;
            }
        }
        let opts = SaveOpts {
            quality: 100,
            keep_exif: false,
            keep_icc: false,
            allow_overwrite: true,
            src: None,
        };
        write_image(&p, w, h, &src, &opts).unwrap();

        let before = cache_files();
        let d = decode_file_with_options(
            &p,
            DecodeOptions { use_mapped: true, max_pixels: u64::MAX },
        )
        .unwrap();
        assert!(d.pixels.is_mapped(), "应走映射后端");
        assert_eq!((d.src_w, d.src_h), (w, h));
        assert_eq!(d.pixels.len(), src.len());
        assert_eq!(d.pixels.as_slice(), src.as_slice(), "映射解码像素应与源图一致");
        let during = cache_files();
        assert!(during.len() > before.len(), "映射期间应存在临时缓存文件");
        drop(d);
        let after = cache_files();
        assert_eq!(after, before, "Doc 释放后临时映射文件应被删除");
        let _ = std::fs::remove_file(&p);
    }
}
