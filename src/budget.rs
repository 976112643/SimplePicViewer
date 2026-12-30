//! 大图解码预算：解码前检查像素上限、内存余量和临时磁盘空间。
//!
//! 目标是在分配像素缓冲之前拒绝超限或资源不足的图片，避免 WIC 解码阶段的
//! 巨额内存尖峰，以及 Rust 默认分配失败直接中止进程。

use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

/// 像素缓冲超过该阈值时走临时文件 + 内存映射模式。
/// 512 MB 约等于 1.34 亿像素，保证 70 MP 级图片仍走内存路径，不额外写盘。
pub const MAPPED_THRESHOLD_BYTES: u64 = 512 * 1024 * 1024;
/// 进程/渲染器基础占用预留。
pub const BASELINE_RESERVE: u64 = 256 * 1024 * 1024;
/// 内存检查安全余量。
pub const MEMORY_MARGIN: u64 = 128 * 1024 * 1024;
/// 临时磁盘安全余量。
pub const DISK_MARGIN: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum BudgetError {
    TooLarge { megapixels: f64, limit_mp: u32 },
    OutOfMemory { need_mb: u64, avail_mb: u64 },
    DiskFull { need_mb: u64, free_mb: u64 },
}

impl std::fmt::Display for BudgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BudgetError::TooLarge { megapixels, limit_mp } => write!(
                f,
                "这张图约 {} MP，超过当前 {} MP 上限，先不打开（可在设置里调）",
                megapixels.round() as u64,
                limit_mp
            ),
            BudgetError::OutOfMemory { need_mb, avail_mb } => write!(
                f,
                "内存不足：打开这张图预计需要约 {} MB，当前可用约 {} MB，已取消打开",
                need_mb, avail_mb
            ),
            BudgetError::DiskFull { need_mb, free_mb } => write!(
                f,
                "临时磁盘空间不足：大图缓存需要约 {} MB，当前剩余 {} MB",
                need_mb, free_mb
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodePlan {
    /// 是否走临时文件 + 内存映射。
    pub use_mapped: bool,
    /// 全分辨率 BGRA 像素缓冲字节数。
    pub needed_bytes: u64,
    /// 若当前图片+新图超过可用内存，是否应在解码前先释放当前图片。
    pub release_old_first: bool,
}

/// 估算打开该图时的额外内存峰值（含解码临时缓冲与进程基础预留）。
fn estimate_peak(needed_bytes: u64, use_mapped: bool) -> u64 {
    let temp = if use_mapped {
        // 映射模式下输出缓冲可回收，但 WIC 内部仍可能有解码/格式转换临时缓冲。
        needed_bytes / 2
    } else {
        (needed_bytes / 2).max(64 * 1024 * 1024)
    };
    needed_bytes
        .saturating_add(temp)
        .saturating_add(BASELINE_RESERVE)
        .saturating_add(MEMORY_MARGIN)
}

/// 纯函数预算判断，便于脱离系统状态做单元测试。
pub fn evaluate_budget(
    width: u32,
    height: u32,
    max_decode_mp: u32,
    current_doc_bytes: u64,
    avail_memory: u64,
    free_disk: Option<u64>,
    mapped_capable: bool,
) -> Result<DecodePlan, BudgetError> {
    if width == 0 || height == 0 {
        return Err(BudgetError::TooLarge {
            megapixels: 0.0,
            limit_mp: max_decode_mp,
        });
    }
    let pixels = width as u64 * height as u64;
    let limit_px = max_decode_mp as u64 * 1_000_000;
    if max_decode_mp > 0 && pixels > limit_px {
        return Err(BudgetError::TooLarge {
            megapixels: pixels as f64 / 1_000_000.0,
            limit_mp: max_decode_mp,
        });
    }

    let needed_bytes = pixels.saturating_mul(4);
    let use_mapped = mapped_capable && needed_bytes > MAPPED_THRESHOLD_BYTES;
    let peak = estimate_peak(needed_bytes, use_mapped);

    let mut release_old_first = false;
    if avail_memory < peak {
        // 当前图片释放后归还的内存可能补上缺口，此时先释放旧图再解码。
        if current_doc_bytes > 0 && avail_memory.saturating_add(current_doc_bytes) >= peak {
            release_old_first = true;
        } else {
            return Err(BudgetError::OutOfMemory {
                need_mb: peak / (1024 * 1024),
                avail_mb: avail_memory / (1024 * 1024),
            });
        }
    }

    if use_mapped {
        let required_disk = needed_bytes.saturating_add(DISK_MARGIN);
        if let Some(free) = free_disk {
            if free < required_disk {
                return Err(BudgetError::DiskFull {
                    need_mb: required_disk / (1024 * 1024),
                    free_mb: free / (1024 * 1024),
                });
            }
        }
    }

    Ok(DecodePlan { use_mapped, needed_bytes, release_old_first })
}

/// 读取系统当前可用内存（物理可用与可提交量的较小值）。
pub fn available_memory() -> u64 {
    let mut st = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut st) }.is_ok();
    if !ok {
        return u64::MAX;
    }
    st.ullAvailPhys.min(st.ullAvailPageFile)
}

pub fn decode_cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("SimplePicViewer").join("cache").join("decode")
}

/// 临时缓存所在磁盘的可用字节数。
pub fn free_disk_bytes() -> Option<u64> {
    let dir = decode_cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    let wide: Vec<u16> = dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut avail = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut avail),
            None,
            None,
        )
    }
    .is_ok();
    if ok {
        Some(avail)
    } else {
        None
    }
}

/// 按当前系统状态生成解码计划。
pub fn plan(
    width: u32,
    height: u32,
    max_decode_mp: u32,
    current_doc_bytes: u64,
    mapped_capable: bool,
) -> Result<DecodePlan, BudgetError> {
    let avail = available_memory();
    let free_disk = if mapped_capable {
        let needed = width as u64 * height as u64 * 4;
        if needed > MAPPED_THRESHOLD_BYTES {
            free_disk_bytes()
        } else {
            None
        }
    } else {
        None
    };
    evaluate_budget(
        width,
        height,
        max_decode_mp,
        current_doc_bytes,
        avail,
        free_disk,
        mapped_capable,
    )
}

/// 清理异常退出遗留的大图映射缓存文件（超过 1 小时且不属于当前进程）。
pub fn cleanup_stale_cache() {
    let dir = decode_cache_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let pid_prefix = format!("{}-", std::process::id());
    let now = std::time::SystemTime::now();
    for entry in rd.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if !name.ends_with(".bgra") || name.starts_with(&pid_prefix) {
            continue;
        }
        let old = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .map(|d| d.as_secs() > 3600)
            .unwrap_or(false);
        if old {
            let _ = std::fs::remove_file(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn rejects_over_limit() {
        let r = evaluate_budget(20000, 23466, 320, 0, 32 * 1024 * MB, None, true);
        match r {
            Err(BudgetError::TooLarge { megapixels, limit_mp }) => {
                assert!((megapixels - 469.32).abs() < 0.1);
                assert_eq!(limit_mp, 320);
            }
            other => panic!("应返回超限错误，实际 {other:?}"),
        }
    }

    #[test]
    fn picks_memory_for_small_image() {
        let r = evaluate_budget(11904, 5952, 320, 0, 8 * 1024 * MB, None, true).unwrap();
        assert!(!r.use_mapped);
        assert_eq!(r.needed_bytes, 283_410_432);
        assert!(!r.release_old_first);
    }

    #[test]
    fn picks_mapped_for_huge_image() {
        let need = 20000u64 * 23466 * 4;
        let peak = estimate_peak(need, true);
        let avail = peak + 512 * MB;
        let r = evaluate_budget(
            20000,
            23466,
            500,
            0,
            avail,
            Some(need + DISK_MARGIN + 1024 * MB),
            true,
        )
        .unwrap();
        assert!(r.use_mapped);
        assert_eq!(r.needed_bytes, need);
        assert!(!r.release_old_first);
    }

    #[test]
    fn rejects_low_memory() {
        let r = evaluate_budget(11904, 5952, 320, 0, 256 * MB, None, true);
        assert!(matches!(r, Err(BudgetError::OutOfMemory { .. })));
    }

    #[test]
    fn releases_old_if_freed_memory_is_enough() {
        // 当前图片约 400MB，系统剩余刚好不够，但释放旧图后够
        let need = 11904u64 * 5952 * 4;
        let peak = estimate_peak(need, false);
        let avail = peak - 200 * MB;
        let r = evaluate_budget(11904, 5952, 320, 400 * MB, avail, None, true).unwrap();
        assert!(r.release_old_first);
    }

    #[test]
    fn rejects_low_disk_for_mapped() {
        let need = 20000u64 * 23466 * 4;
        let peak = estimate_peak(need, true);
        let r = evaluate_budget(
            20000,
            23466,
            500,
            0,
            peak + 1024 * MB,
            Some(512 * MB),
            true,
        );
        assert!(matches!(r, Err(BudgetError::DiskFull { .. })));
    }

    #[test]
    fn plugin_not_mapped_capable_uses_memory_estimate() {
        let r = evaluate_budget(20000, 23466, 500, 0, 32 * 1024 * MB, None, false).unwrap();
        assert!(!r.use_mapped);
    }
}
