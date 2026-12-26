//! 原型实测数据采集：全部数字都来自本机真实跑一遍，不接受估算。

use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;

#[derive(Serialize, Default, Debug, Clone)]
pub struct Metrics {
    pub exe_bytes: u64,
    pub window_inner: String,
    /// 进程启动 → 第一帧呈现（毫秒）
    pub cold_start_to_first_frame_ms: f64,
    /// 打开 8000×8000 JPEG：解码耗时（毫秒）
    pub big_decode_ms: f64,
    /// 打开 8000×8000 JPEG：从点击到整屏清晰（毫秒）
    pub big_to_full_quality_ms: f64,
    pub big_size: String,
    /// 100MP 图：解码耗时 / 到清晰
    pub huge_decode_ms: f64,
    pub huge_to_full_quality_ms: f64,
    pub huge_size: String,
    /// 左右切换（下一张，同为 8000×8000）：到首帧可用
    pub switch_next_ms: f64,
    /// 左右切换（两张普通小图之间）：到整屏清晰
    pub switch_small_ms: f64,
    /// 平移缩放帧率
    pub pan_fps_mean: f64,
    pub pan_fps_p1: f64,
    pub pan_frames: u32,
    pub pan_frame_ms_mean: f64,
    /// 内存峰值（PeakWorkingSetSize，MB）
    pub peak_working_set_mb: f64,
    /// 峰值时的图片与纹理池占用示意
    pub texture_pool_bytes: u64,
    pub notes: Vec<String>,
}

pub struct Bench {
    pub t0: Instant,
    pub m: Metrics,
    pub out: PathBuf,
    pub stage: Stage,
    pub frame_marks: Vec<f64>,
    pub last: Instant,
    pub switch_start: Option<Instant>,
}

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub enum Stage {
    WaitFirstFrame,
    Idle,
    Panning,
    Switching,
    SwitchSmallA,
    SwitchSmallB,
    PrePan,
    Done,
}

impl Bench {
    pub fn new(out: PathBuf) -> Self {
        let exe = std::env::current_exe().ok();
        let exe_bytes = exe
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        Self {
            t0: Instant::now(),
            m: Metrics { exe_bytes, ..Default::default() },
            out,
            stage: Stage::WaitFirstFrame,
            frame_marks: Vec::new(),
            last: Instant::now(),
            switch_start: None,
        }
    }

    pub fn cold_start_ms(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1000.0
    }

    pub fn peak_ws_mb(&self) -> f64 {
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

    pub fn finish(&mut self) -> std::io::Result<()> {
        self.m.peak_working_set_mb = self.peak_ws_mb();
        self.m.notes.push(format!("采集时间: {}", chrono_like_now()));
        self.m.notes.push("帧率统计为窗口内连续平移 120 帧的帧间隔倒数".into());
        let json = serde_json::to_string_pretty(&self.m).unwrap_or_else(|_| "{}".into());
        std::fs::write(&self.out, json)
    }
}

fn chrono_like_now() -> String {
    // 不引 chrono：用系统时间戳格式化到秒即可
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix {secs}")
}


