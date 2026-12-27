//! 第二阶段实测：编辑（裁切 / 改尺寸 / 另存）耗时与内存、大目录缩略图性能。
//! 所有数字都由本机真实跑一遍得到，写盘到 JSON。

use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;

#[derive(Serialize, Default, Debug, Clone)]
pub struct Metrics2 {
    pub exe_bytes: u64,
    pub window_inner: String,
    pub image: String,
    pub image_size: String,
    /// 打开目标图到整屏清晰
    pub open_to_full_ms: f64,
    /// 裁切（100MP，裁成中央 60%）应用耗时
    pub crop_apply_ms: f64,
    pub crop_result: String,
    /// 撤销一步（重放 op 列表）耗时
    pub crop_undo_ms: f64,
    /// 改尺寸：Lanczos3 缩到 4000px 长边
    pub resize_lanczos_ms: f64,
    pub resize_result: String,
    /// 改尺寸：Nearest 同尺寸目标（对照）
    pub resize_nearest_ms: f64,
    /// 另存为 JPEG q90
    pub save_jpeg_ms: f64,
    pub save_jpeg_bytes: u64,
    /// 另存为 PNG
    pub save_png_ms: f64,
    pub save_png_bytes: u64,
    /// 编辑全程内存峰值（MB）
    pub edit_peak_ws_mb: f64,
    /// 大目录缩略图：文件数
    pub thumbs_files: u32,
    /// Tab 打开到首批（一屏）缩略图就绪
    pub thumbs_first_screen_ms: f64,
    pub thumbs_first_screen_count: u32,
    /// 再翻一屏（下一批 32 张）就绪耗时，验证虚拟化不是一次全解
    pub thumbs_scroll_page_ms: f64,
    /// 整个过程实际解码的缩略图张数（应远小于文件总数）
    pub thumbs_decoded_total: u32,
    pub notes: Vec<String>,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Stage2 {
    Open,
    Crop,
    CropUndo,
    Resize,
    SaveJpeg,
    SavePng,
    ThumbsOpen,
    ThumbsFirst,
    ThumbsScroll,
    Done,
}

pub struct Bench2 {
    pub t0: Instant,
    pub m: Metrics2,
    pub out: PathBuf,
    pub stage: Stage2,
    pub mark: Instant,
}

impl Bench2 {
    pub fn new(out: PathBuf) -> Self {
        let exe_bytes = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Self {
            t0: Instant::now(),
            m: Metrics2 { exe_bytes, ..Default::default() },
            out,
            stage: Stage2::Open,
            mark: Instant::now(),
        }
    }

    pub fn lap_ms(&mut self) -> f64 {
        let d = self.mark.elapsed().as_secs_f64() * 1000.0;
        self.mark = Instant::now();
        d
    }

    pub fn peak_ws_mb(&self) -> f64 {
        peak_ws_mb()
    }

    pub fn finish(&mut self) -> std::io::Result<()> {
        self.m.edit_peak_ws_mb = self.peak_ws_mb();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.m.notes.push(format!("采集时间: unix {secs}"));
        self.m
            .notes
            .push("编辑耗时含像素重算（多线程 CPU（Lanczos 按行分块并行，上限 16 线程）），未含界面渲染".into());
        let json = serde_json::to_string_pretty(&self.m).unwrap_or_else(|_| "{}".into());
        std::fs::write(&self.out, json)
    }
}

pub fn peak_ws_mb() -> f64 {
    unsafe {
        use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb).as_bool() {
            c.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}
