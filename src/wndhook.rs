//! 原生窗口拖动 / 边缘缩放。
//!
//! 自绘标题栏（`with_decorations(false)`）默认拿不到 Windows 的标题栏拖动与边框缩放行为。
//! 这里在应用启动时子类化主窗口的 WndProc，处理 `WM_NCHITTEST`：
//! - 标题栏区域（不含右侧窗口按钮 / 全屏 / 设置按钮）返回 `HTCAPTION`，拖动、双击最大化/还原、
//!   贴靠分屏全部由系统原生完成，不再用 egui 逐帧追鼠标；
//! - 窗口四边 / 四角（非最大化、非全屏时）返回 `HTLEFT` / `HTRIGHT` / `HTTOP` / `HTBOTTOM` 及四角，
//!   缩放走系统原生循环；
//! - 其余区域返回 `HTCLIENT`，交给 egui 正常处理。
//!
//! 标题栏可拖动区右边界（按钮组左缘）由 `app.rs` 的 `title_bar()` 每帧按实际布局上报。

#![allow(dead_code)]

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};

const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_NCPAINT: u32 = 0x0085;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_MOVING: u32 = 0x0216;
const WM_ENTERSIZEMOVE: u32 = 0x0231;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const SC_MOVE: usize = 0xF010;
const SC_SIZE: usize = 0xF000;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const GWLP_WNDPROC: i32 = -4;
const GWL_STYLE: i32 = -16;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_THICKFRAME: u32 = 0x0004_0000;
const SPI_GETWORKAREA: u32 = 0x0030;
const SM_CXDOUBLECLK: i32 = 36;
const SM_CYDOUBLECLK: i32 = 37;

const HTCLIENT: isize = 1;
const HTCAPTION: isize = 2;
const HTLEFT: isize = 10;
const HTRIGHT: isize = 11;
const HTTOP: isize = 12;
const HTTOPLEFT: isize = 13;
const HTTOPRIGHT: isize = 14;
const HTBOTTOM: isize = 15;
const HTBOTTOMLEFT: isize = 16;
const HTBOTTOMRIGHT: isize = 17;

#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// `WM_NCCALCSIZE`（wParam=TRUE）时的参数：`NCCALCSIZE_PARAMS`。
#[repr(C)]
struct NcCalcSizeParams {
    rgrc: [Rect; 3],
    lppos: *mut core::ffi::c_void,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    dw_flags: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn ScreenToClient(hwnd: isize, point: *mut Point) -> i32;
    fn GetClientRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn IsZoomed(hwnd: isize) -> i32;
    fn GetDoubleClickTime() -> u32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SendMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetMessageTime() -> i32;
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn MonitorFromRect(rect: *const Rect, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, pv: *mut Rect, win_ini: u32) -> i32;
    fn GetDpiForSystem() -> u32;
    fn SetProcessDpiAwarenessContext(ctx: isize) -> i32;
    fn GetWindowDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
    fn FillRect(hdc: isize, rect: *const Rect, brush: isize) -> i32;
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    fn RedrawWindow(hwnd: isize, rect: *const core::ffi::c_void, rgn: isize, flags: u32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
}

/// 原生命中测试 / 系统移动缩放的调试日志（仅环境变量 `PICVIEWER_WND_LOG=<文件>` 时开启，默认零开销）。
static WND_LOG: std::sync::Mutex<Option<std::io::BufWriter<std::fs::File>>> =
    std::sync::Mutex::new(None);

fn wnd_log_enabled() -> bool {
    WND_LOG.lock().map(|g| g.is_some()).unwrap_or(false)
}

fn wlog(s: &str) {
    if let Ok(mut g) = WND_LOG.lock() {
        if let Some(f) = g.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    }
}

fn ht_name(v: isize) -> &'static str {
    match v {
        HTCLIENT => "HTCLIENT",
        HTCAPTION => "HTCAPTION",
        HTLEFT => "HTLEFT",
        HTRIGHT => "HTRIGHT",
        HTTOP => "HTTOP",
        HTTOPLEFT => "HTTOPLEFT",
        HTTOPRIGHT => "HTTOPRIGHT",
        HTBOTTOM => "HTBOTTOM",
        HTBOTTOMLEFT => "HTBOTTOMLEFT",
        HTBOTTOMRIGHT => "HTBOTTOMRIGHT",
        _ => "OTHER",
    }
}

fn sc_name(cmd: usize) -> &'static str {
    match cmd {
        SC_SIZE => "SC_SIZE 系统缩放",
        SC_MOVE => "SC_MOVE 系统移动",
        0xF020 => "SC_MINIMIZE 最小化",
        SC_MAXIMIZE => "SC_MAXIMIZE 最大化",
        SC_RESTORE => "SC_RESTORE 还原",
        0xF060 => "SC_CLOSE 关闭",
        _ => "其他系统命令",
    }
}

// ---- 输入消息排队延迟采样（`PICVIEWER_LATENCY_LOG` 实验用） ----
// 在 WndProc 收到鼠标消息时用 `GetMessageTime()` 取系统记录的生成时刻，与当前 tick 差值即该消息在队列里
// 等待被处理的时间。FIFO 呈现排队时事件循环被 Present 阻塞更长，延迟会明显抬高；低延迟呈现则接近 0。
static MSG_N: AtomicU64 = AtomicU64::new(0);
static MSG_SUM_US: AtomicU64 = AtomicU64::new(0);
static MSG_MAX_US: AtomicU64 = AtomicU64::new(0);
static MSG_BUCKETS: [AtomicU64; 6] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn note_msg_latency() {
    let now_ms = unsafe { GetTickCount64() } as u32;
    let msg_ms = unsafe { GetMessageTime() } as u32;
    let d_ms = now_ms.wrapping_sub(msg_ms);
    if d_ms > 2000 {
        return; // 非排队消息（或计数器异常）不计入
    }
    let us = d_ms as u64 * 1000;
    MSG_N.fetch_add(1, Ordering::Relaxed);
    MSG_SUM_US.fetch_add(us, Ordering::Relaxed);
    MSG_MAX_US.fetch_max(us, Ordering::Relaxed);
    let b = if d_ms <= 2 {
        0
    } else if d_ms <= 5 {
        1
    } else if d_ms <= 10 {
        2
    } else if d_ms <= 16 {
        3
    } else if d_ms <= 33 {
        4
    } else {
        5
    };
    MSG_BUCKETS[b].fetch_add(1, Ordering::Relaxed);
}

/// 取走上一统计窗口内的鼠标消息排队延迟统计（n, avg_ms, max_ms, 6 档计数并清零）。
pub fn take_msg_latency() -> (u64, f64, f64, [u64; 6]) {
    let n = MSG_N.swap(0, Ordering::Relaxed);
    let sum = MSG_SUM_US.swap(0, Ordering::Relaxed);
    let max = MSG_MAX_US.swap(0, Ordering::Relaxed);
    let mut buckets = [0u64; 6];
    for i in 0..6 {
        buckets[i] = MSG_BUCKETS[i].swap(0, Ordering::Relaxed);
    }
    let avg_ms = if n > 0 { (sum as f64 / n as f64) / 1000.0 } else { 0.0 };
    (n, avg_ms, (max as f64) / 1000.0, buckets)
}

/// 上一次标题栏按下的 (时刻, 屏幕坐标)：用于识别标题栏双击最大化 / 还原
/// （winit 注册的窗口类没有 CS_DBLCLKS，系统不会发 WM_NCLBUTTONDBLCLK，这里自己判定）。
static LAST_CAPTION_DOWN: std::sync::Mutex<Option<(std::time::Instant, i32, i32)>> =
    std::sync::Mutex::new(None);

fn screen_xy(lparam: isize) -> (i32, i32) {
    let x = (lparam & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

static HWND: AtomicIsize = AtomicIsize::new(0);
static OLD_WNDPROC: AtomicIsize = AtomicIsize::new(0);
/// 标题栏高度（物理像素）
static TITLE_H_PX: AtomicI32 = AtomicI32::new(32);
/// 标题栏可拖动区右边界（客户区物理像素 x）：右侧按钮组从这里开始，不算拖动区
static DRAG_RIGHT_PX: AtomicI32 = AtomicI32::new(0);
/// 边缘缩放热区厚度（物理像素）
static EDGE_PX: AtomicI32 = AtomicI32::new(6);
/// 全屏时关闭标题栏拖动与边缘缩放
static ENABLED: AtomicBool = AtomicBool::new(false);
/// 是否处于系统移动/缩放模态循环（`WM_ENTERSIZEMOVE` .. `WM_EXITSIZEMOVE`）
static IN_SIZE_MOVE: AtomicBool = AtomicBool::new(false);
/// 窗口顶部 / 底部 1px 非客户区（用于让 DWM 绘制系统阴影）的填充色（COLORREF 0x00BBGGRR），
/// 跟随主题背景色，避免深色主题下露出系统默认浅色描边。
static FRAME_COLOR: AtomicI32 = AtomicI32::new(0x0021_1D1B);

/// 主题切换时更新 1px 非客户区描边色（r, g, b）。
pub fn set_frame_color(r: u8, g: u8, b: u8) {
    let c = ((b as i32) << 16) | ((g as i32) << 8) | (r as i32);
    FRAME_COLOR.store(c, Ordering::Relaxed);
    let h = HWND.load(Ordering::Relaxed);
    if h != 0 {
        // RDW_FRAME(0x20) | RDW_INVALIDATE(0x01)
        unsafe {
            let _ = RedrawWindow(h, std::ptr::null(), 0, 0x21);
        }
    }
}

fn paint_frame(hwnd: isize) {
    let mut wrc = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut wrc) } == 0 {
        return;
    }
    let w = wrc.right - wrc.left;
    let h = wrc.bottom - wrc.top;
    if w <= 0 || h <= 2 {
        return;
    }
    let hdc = unsafe { GetWindowDC(hwnd) };
    if hdc == 0 {
        return;
    }
    let brush = unsafe { CreateSolidBrush(FRAME_COLOR.load(Ordering::Relaxed) as u32) };
    let brush = unsafe { CreateSolidBrush(FRAME_COLOR.load(Ordering::Relaxed) as u32) };
    if brush != 0 {
        // 只填充顶部 1px 非客户区（底部 1px 在窗口外，不画，避免覆盖客户区内容）。
        let top = Rect { left: 0, top: 0, right: w, bottom: 1 };
        unsafe {
            FillRect(hdc, &top as *const Rect, brush);
            DeleteObject(brush);
        }
    }
    unsafe {
        ReleaseDC(hwnd, hdc);
    }
}

/// 是否正在拖动 / 缩放窗口（系统模态循环中）。
pub fn in_size_move() -> bool {
    IN_SIZE_MOVE.load(Ordering::Relaxed)
}

/// 主显示器工作区（物理像素，left, top, right, bottom）。
pub fn primary_work_area() -> Option<(i32, i32, i32, i32)> {
    let mut rc = Rect::default();
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rc, 0) };
    if ok != 0 && rc.right > rc.left && rc.bottom > rc.top {
        Some((rc.left, rc.top, rc.right, rc.bottom))
    } else {
        None
    }
}

/// 系统 DPI（主显示器，96 = 100%）。
pub fn system_dpi() -> u32 {
    let dpi = unsafe { GetDpiForSystem() };
    if dpi == 0 { 96 } else { dpi }
}

/// 在查询屏幕尺寸前先开启 Per-Monitor V2 DPI 感知（与 winit 内部设置一致；重复调用安全）。
pub fn enable_dpi_awareness() {
    unsafe {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
        let _ = SetProcessDpiAwarenessContext(-4);
    }
}

/// 主窗口句柄（0 = 未安装）。
pub fn hwnd() -> isize {
    HWND.load(Ordering::Relaxed)
}

/// 安装 WndProc 子类；返回是否成功。
pub fn install(window: isize) -> bool {
    if window == 0 {
        return false;
    }
    if OLD_WNDPROC.load(Ordering::Relaxed) != 0 {
        return HWND.load(Ordering::Relaxed) == window;
    }
    HWND.store(window, Ordering::Relaxed);
    let old = unsafe {
        SetWindowLongPtrW(window, GWLP_WNDPROC, subclass_proc as *const () as usize as isize)
    };
    if old == 0 {
        HWND.store(0, Ordering::Relaxed);
        crate::log_line("[wndhook] SetWindowLongPtrW 失败");
        return false;
    }
    OLD_WNDPROC.store(old, Ordering::Relaxed);
    crate::log_line(&format!("[wndhook] installed hwnd=0x{window:X}"));
    if let Ok(p) = std::env::var("PICVIEWER_WND_LOG") {
        if !p.is_empty() {
            if let Ok(f) = std::fs::File::create(&p) {
                *WND_LOG.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(std::io::BufWriter::new(f));
                wlog("# wndhook NCHITTEST / native move log");
            }
        }
    }
    true
}

/// 每帧由 `App::update` 上报命中参数。
/// - `ppp`：像素密度（points → physical pixels）
/// - `drag_right_pt`：标题栏可拖动区右边界（客户区 points；按钮组左缘）
/// - `title_h_pt`：标题栏高度（points）
/// - `enabled`：false = 全屏（不做标题栏/边缘命中）
pub fn set_layout(ppp: f32, drag_right_pt: f32, title_h_pt: f32, enabled: bool) {
    if !ppp.is_finite() || ppp <= 0.0 {
        return;
    }
    TITLE_H_PX.store((title_h_pt * ppp).round().max(1.0) as i32, Ordering::Relaxed);
    DRAG_RIGHT_PX.store((drag_right_pt * ppp).round() as i32, Ordering::Relaxed);
    EDGE_PX.store((6.0 * ppp).round().max(1.0) as i32, Ordering::Relaxed);
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// 窗口当前是否最大化（用于标题栏最大/还原按钮切换，与系统状态保持一致）。
pub fn is_zoomed() -> bool {
    let h = HWND.load(Ordering::Relaxed);
    if h == 0 {
        return false;
    }
    unsafe { IsZoomed(h) != 0 }
}

fn hit_test(hwnd: isize, lparam: isize) -> Option<isize> {
    // lParam：屏幕坐标（低 16 位 x，高 16 位 y，均为有符号 16 位）
    let (sx, sy) = screen_xy(lparam);
    let mut pt = Point { x: sx, y: sy };
    let mut rc = Rect::default();
    unsafe {
        if ScreenToClient(hwnd, &mut pt) == 0 {
            return None;
        }
        if GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }
    }
    let cw = rc.right - rc.left;
    let ch = rc.bottom - rc.top;
    if cw <= 0 || ch <= 0 || pt.x < 0 || pt.y < 0 || pt.x >= cw || pt.y >= ch {
        return Some(HTCLIENT);
    }
    let maximized = unsafe { IsZoomed(hwnd) != 0 };
    let edge = EDGE_PX.load(Ordering::Relaxed).max(1);
    if !maximized {
        let left = pt.x < edge;
        let right = pt.x >= cw - edge;
        let top = pt.y < edge;
        let bottom = pt.y >= ch - edge;
        if left && top {
            return Some(HTTOPLEFT);
        }
        if right && top {
            return Some(HTTOPRIGHT);
        }
        if left && bottom {
            return Some(HTBOTTOMLEFT);
        }
        if right && bottom {
            return Some(HTBOTTOMRIGHT);
        }
        if left {
            return Some(HTLEFT);
        }
        if right {
            return Some(HTRIGHT);
        }
        if top {
            return Some(HTTOP);
        }
        if bottom {
            return Some(HTBOTTOM);
        }
    }
    // 标题栏可拖动区：按钮组左侧的整条标题栏
    let title_h = TITLE_H_PX.load(Ordering::Relaxed);
    let drag_right = DRAG_RIGHT_PX.load(Ordering::Relaxed);
    if drag_right > 0 && pt.y < title_h && pt.x < drag_right {
        return Some(HTCAPTION);
    }
    Some(HTCLIENT)
}

unsafe extern "system" fn subclass_proc(
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    if wnd_log_enabled() && hwnd == HWND.load(Ordering::Relaxed) && ENABLED.load(Ordering::Relaxed)
    {
        match msg {
            WM_SYSCOMMAND => {
                let cmd = wparam & 0xFFF0;
                wlog(&format!(
                    "SYSCOMMAND 0x{cmd:X} ({})",
                    sc_name(cmd)
                ));
            }
            WM_NCLBUTTONDBLCLK if wparam == HTCAPTION as usize => {
                wlog("NCLBUTTONDBLCLK HTCAPTION -> 系统最大化/还原");
            }
            _ => {}
        }
    }
    // 原生窗口阴影：无边框窗口（保留 WS_CAPTION | WS_THICKFRAME 样式，仅把客户区扩展到整窗）
    // 需要给 DWM 留出至少 1px 非客户区，DWM 才会绘制系统阴影。做法与 winit 的
    // `with_undecorated_shadow` 一致：在 WM_NCCALCSIZE 里把客户区上下各收 1px；
    // 最大化时客户区对齐显示器工作区（不留边、无阴影）；全屏时样式里已没有
    // WS_CAPTION / WS_THICKFRAME，继续交给 winit / 系统处理（无阴影）。
    if msg == WM_NCCALCSIZE && wparam != 0 && hwnd == HWND.load(Ordering::Relaxed) {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        if style & WS_CAPTION != 0 && style & WS_THICKFRAME != 0 {
            let params = unsafe { &mut *(lparam as *mut NcCalcSizeParams) };
            if unsafe { IsZoomed(hwnd) } != 0 {
                // 最大化：客户区对齐显示器工作区，铺满可用桌面、不留边、无阴影。
                let mon = unsafe { MonitorFromRect(&params.rgrc[0], 0) };
                if mon != 0 {
                    let mut info = MonitorInfo {
                        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                        rc_monitor: Rect::default(),
                        rc_work: Rect::default(),
                        dw_flags: 0,
                    };
                    if unsafe { GetMonitorInfoW(mon, &mut info) } != 0 {
                        params.rgrc[0] = info.rc_work;
                    }
                }
            } else {
                // 普通状态：客户区整体下移 1px 并同长下延，顶部留出 1px 非客户区让 DWM 绘制系统阴影
            // （与 winit 无边框阴影做法一致）；底部多出的 1px 在窗口外，不影响可见内容。
                params.rgrc[0].top += 1;
                params.rgrc[0].bottom += 1;
            }
            return 0;
        }
    }
    if msg == WM_NCPAINT && hwnd == HWND.load(Ordering::Relaxed) {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        if style & WS_CAPTION != 0 && style & WS_THICKFRAME != 0 && unsafe { IsZoomed(hwnd) } == 0 {
            // 顶部 1px 非客户区改用主题色自绘，避免系统默认浅色描边。
            paint_frame(hwnd);
            return 0;
        }
    }
    if msg == WM_ENTERSIZEMOVE {
        IN_SIZE_MOVE.store(true, Ordering::Relaxed);
    } else if msg == WM_EXITSIZEMOVE {
        IN_SIZE_MOVE.store(false, Ordering::Relaxed);
    }
    if msg == WM_NCHITTEST
        && ENABLED.load(Ordering::Relaxed)
        && hwnd == HWND.load(Ordering::Relaxed)
    {
        if let Some(v) = hit_test(hwnd, lparam) {
            if wnd_log_enabled() {
                let (sx, sy) = screen_xy(lparam);
                let mut pt = Point { x: sx, y: sy };
                unsafe {
                    ScreenToClient(hwnd, &mut pt);
                }
                wlog(&format!(
                    "NCHITTEST client=({},{}) -> {} title_h={} drag_right={}",
                    pt.x,
                    pt.y,
                    ht_name(v),
                    TITLE_H_PX.load(Ordering::Relaxed),
                    DRAG_RIGHT_PX.load(Ordering::Relaxed)
                ));
            }
            return v;
        }
    }
    // 标题栏双击：最大化 / 还原（系统默认的 WM_NCLBUTTONDBLCLK 不会发到这个窗口类）
    if msg == WM_NCLBUTTONDOWN
        && wparam == HTCAPTION as usize
        && ENABLED.load(Ordering::Relaxed)
        && hwnd == HWND.load(Ordering::Relaxed)
    {
        let now = std::time::Instant::now();
        let (sx, sy) = screen_xy(lparam);
        let dbl_time = unsafe { GetDoubleClickTime() } as u64;
        let cx = unsafe { GetSystemMetrics(SM_CXDOUBLECLK) }.max(4);
        let cy = unsafe { GetSystemMetrics(SM_CYDOUBLECLK) }.max(4);
        let is_dbl = {
            let mut last = LAST_CAPTION_DOWN.lock().unwrap_or_else(|e| e.into_inner());
            let is_dbl = match *last {
                Some((t, x, y)) => {
                    now.duration_since(t).as_millis() as u64 <= dbl_time
                        && (sx - x).abs() <= cx
                        && (sy - y).abs() <= cy
                }
                None => false,
            };
            *last = if is_dbl { None } else { Some((now, sx, sy)) };
            is_dbl
        };
        if wnd_log_enabled() {
            wlog(&format!(
                "NCLBUTTONDOWN HTCAPTION screen=({sx},{sy}) dbl={} -> {}",
                is_dbl as u8,
                if is_dbl { "SC_MAXIMIZE/SC_RESTORE" } else { "交给系统移动循环" }
            ));
        }
        if is_dbl {
            let cmd = if unsafe { IsZoomed(hwnd) } != 0 { SC_RESTORE } else { SC_MAXIMIZE };
            unsafe {
                SendMessageW(hwnd, WM_SYSCOMMAND, cmd, 0);
            }
            return 0;
        }
    }
    if wnd_log_enabled() {
        match msg {
            WM_ENTERSIZEMOVE => {
                // WM_ENTERSIZEMOVE 的 wParam 系统保留为 0；具体命令看前面的 WM_SYSCOMMAND
                wlog("ENTERSIZEMOVE (系统移动/缩放模态循环)");
            }
            WM_MOVING => {
                let rc = lparam as *const Rect;
                if !rc.is_null() {
                    let r = unsafe { &*rc };
                    wlog(&format!(
                        "MOVING rect=({},{})-({},{}) {}x{}",
                        r.left,
                        r.top,
                        r.right,
                        r.bottom,
                        r.right - r.left,
                        r.bottom - r.top
                    ));
                }
            }
            WM_EXITSIZEMOVE => wlog("EXITSIZEMOVE"),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL => note_msg_latency(),
            _ => {}
        }
    } else if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL) {
        note_msg_latency();
    }
    let old = OLD_WNDPROC.load(Ordering::Relaxed);
    if old == 0 {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    } else {
        unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) }
    }
}