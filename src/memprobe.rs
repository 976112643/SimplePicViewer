//! 内存自检（命令行 `--mem <out.json> <图片...>`）。
//!
//! 两件事：
//! 1. 启动各阶段打点（`stage`）——看清启动后内存是在哪一步涨上去的；
//! 2. 按给定顺序逐张打开图片并采样（`MemRun`）——看切换大图后内存是否回落。
//!
//! 不带 `--mem` 时全部为空操作，正常运行不产生任何开销。

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

static ENABLED: AtomicBool = AtomicBool::new(false);
static BORN: Mutex<Option<Instant>> = Mutex::new(None);
static STAGES: Mutex<Vec<Sample>> = Mutex::new(Vec::new());
static TIMER_FIRED: Mutex<usize> = Mutex::new(0);

/// 空闲时间点打点表（毫秒, 标签）
const TIMER_MARKS: [(u64, &str); 3] = [(1000, "t+1.0s"), (3000, "t+3.0s"), (6000, "t+6.0s")];

#[derive(Serialize, Clone, Debug)]
pub struct Sample {
    pub label: String,
    pub ws_mb: f64,
    pub private_mb: f64,
    pub peak_ws_mb: f64,
    pub at_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 读本进程内存：WorkingSet64 / PrivateBytes / PeakWorkingSet（MB）。
pub fn read_mem() -> (f64, f64, f64) {
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            c.cb,
        )
        .as_bool();
        if ok {
            (
                c.WorkingSetSize as f64 / 1048576.0,
                c.PrivateUsage as f64 / 1048576.0,
                c.PeakWorkingSetSize as f64 / 1048576.0,
            )
        } else {
            (0.0, 0.0, 0.0)
        }
    }
}

/// 打开阶段打点（只开一次 `--mem` 时才生效）。
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
    let mut b = BORN.lock().unwrap_or_else(|e| e.into_inner());
    if b.is_none() {
        *b = Some(Instant::now());
    }
}

fn born_ms() -> f64 {
    let b = BORN.lock().unwrap_or_else(|e| e.into_inner());
    b.map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0)
}

pub fn stage(label: &str) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let (ws, priv_mb, peak) = read_mem();
    let mut v = STAGES.lock().unwrap_or_else(|e| e.into_inner());
    v.push(Sample {
        label: label.to_string(),
        ws_mb: ws,
        private_mb: priv_mb,
        peak_ws_mb: peak,
        at_ms: born_ms(),
        detail: None,
    });
}

pub fn stage_detail(label: &str, detail: String) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let (ws, priv_mb, peak) = read_mem();
    let mut v = STAGES.lock().unwrap_or_else(|e| e.into_inner());
    v.push(Sample {
        label: label.to_string(),
        ws_mb: ws,
        private_mb: priv_mb,
        peak_ws_mb: peak,
        at_ms: born_ms(),
        detail: Some(detail),
    });
}

/// 让主循环每帧调用：到点补记 t+1s / t+3s / t+6s 的空闲态。
pub fn timer_stage() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let el = born_ms() as u64;
    let mut fired = TIMER_FIRED.lock().unwrap_or_else(|e| e.into_inner());
    while *fired < TIMER_MARKS.len() && el >= TIMER_MARKS[*fired].0 {
        let label = TIMER_MARKS[*fired].1;
        *fired += 1;
        drop(fired);
        stage(label);
        fired = TIMER_FIRED.lock().unwrap_or_else(|e| e.into_inner());
    }
}

pub fn stages() -> Vec<Sample> {
    STAGES.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn reset_stages_for_test_only() {
    STAGES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// `--mem` 自动切图采样状态机。
pub struct MemRun {
    pub out: PathBuf,
    pub files: Vec<PathBuf>,
    /// 当前第几步（0 起）
    pub step: usize,
    /// 进入当前步的时刻（用于「就绪后稳定 settle_ms 再采样」）
    pub entered: Instant,
    /// 当前步 doc 就绪的相对时刻（ms），None 表示还没就绪
    pub ready_ms: Option<u64>,
    /// 就绪后等待多久再采样
    pub settle_ms: u64,
    pub samples: Vec<Sample>,
    pub notes: Vec<String>,
    pub finished: bool,
    pub wall0: Instant,
}

impl MemRun {
    pub fn new(out: PathBuf, files: Vec<PathBuf>, settle_ms: u64) -> Self {
        Self {
            out,
            files,
            step: 0,
            entered: Instant::now(),
            ready_ms: None,
            settle_ms,
            samples: Vec::new(),
            notes: Vec::new(),
            finished: false,
            wall0: Instant::now(),
        }
    }
}

pub fn wait_hint() -> Duration {
    Duration::from_millis(100)
}

fn short_name(p: &std::path::Path) -> String {
    p.file_name().and_then(|s| s.to_str()).unwrap_or("?").to_string()
}

/// 落盘：JSON 含启动阶段打点 + 每步采样 + 备注。
pub fn write_report(run: &MemRun, extra_notes: &[String]) {
    let exe_bytes = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let mut notes = run.notes.clone();
    notes.extend(extra_notes.iter().cloned());
    let doc = serde_json::json!({
        "exe_bytes": exe_bytes,
        "stages": stages(),
        "steps": run.samples,
        "notes": notes,
    });
    let text = serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".into());
    let _ = std::fs::write(&run.out, text);
}

pub fn sample(label: &str, detail: Option<String>, wall: &Instant, t0: &Instant) -> Sample {
    let (ws, private_mb, peak) = read_mem();
    Sample {
        label: label.to_string(),
        ws_mb: (ws * 10.0).round() / 10.0,
        private_mb: (private_mb * 10.0).round() / 10.0,
        peak_ws_mb: (peak * 10.0).round() / 10.0,
        at_ms: (wall.elapsed().as_secs_f64() * 1000.0).round(),
        detail,
    }
}

pub fn file_short(p: &std::path::Path) -> String {
    short_name(p)
}