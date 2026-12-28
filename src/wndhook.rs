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

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};

const WM_NCHITTEST: u32 = 0x0084;
const WM_NCLBUTTONDOWN: u32 = 0x00A1;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const GWLP_WNDPROC: i32 = -4;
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
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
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
    if msg == WM_NCHITTEST
        && ENABLED.load(Ordering::Relaxed)
        && hwnd == HWND.load(Ordering::Relaxed)
    {
        if let Some(v) = hit_test(hwnd, lparam) {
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
        if is_dbl {
            let cmd = if unsafe { IsZoomed(hwnd) } != 0 { SC_RESTORE } else { SC_MAXIMIZE };
            unsafe {
                SendMessageW(hwnd, WM_SYSCOMMAND, cmd, 0);
            }
            return 0;
        }
    }
    let old = OLD_WNDPROC.load(Ordering::Relaxed);
    if old == 0 {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    } else {
        unsafe { CallWindowProcW(old, hwnd, msg, wparam, lparam) }
    }
}