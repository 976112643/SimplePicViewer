//! Windows 主窗口玻璃（亚克力 / 模糊）效果。
//!
//! - Windows 11 22H2（build ≥ 22621）：使用 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)` 的系统
//!   亚克力（`DWMSBT_TRANSIENTWINDOW`，跟随主题设置深/浅色，关闭时置 `DWMSBT_NONE`）；
//! - Windows 10 1809 及以上（本机 19045）：`SetWindowCompositionAttribute` 的 `ACCENT_ENABLE_BLURBEHIND`
//!   模糊背景（不带 tint，色调由 egui 的半透明主题配色控制；避免 Win10 亚克力在拖动/缩放时的卡顿与
//!   材质切换闪烁）；
//! - 更低版本、远程桌面会话或 DWM 未开启：安全降级为普通背景，不报错。
//!
//! 透明通道依赖 wgpu 交换链的 `PreMultiplied` 合成模式（wgpu 22 下仅 Vulkan 后端声明支持，
//! DX12 后端只有 Opaque）。启动时用临时表面探测当前后端的 alpha 能力，不支持时玻璃开关保持禁用。

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

const DWMWA_USE_IMMERSIVE_DARK_MODE: i32 = 20;
const DWMWA_SYSTEMBACKDROP_TYPE: i32 = 38;
const DWMSBT_NONE: i32 = 1;
const DWMSBT_TRANSIENTWINDOW: i32 = 3; // 系统亚克力

const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const WCA_ACCENT_POLICY: u32 = 19;
const SM_REMOTESESSION: i32 = 0x1000;

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WinCompAttrData {
    attrib: u32,
    data: *mut c_void,
    size: usize,
}

#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

type SetWindowCompositionAttributeFn = unsafe extern "system" fn(isize, *mut WinCompAttrData) -> i32;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: isize, attr: i32, pv: *const c_void, cb: u32) -> i32;
    fn DwmIsCompositionEnabled(enabled: *mut i32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
    fn LoadLibraryA(name: *const u8) -> isize;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetProcAddress(module: isize, name: *const u8) -> isize;
    fn GetModuleHandleW(name: *const u16) -> isize;
}

/// 系统 build 号（缓存；0 = 尚未读取）。
static BUILD: AtomicU32 = AtomicU32::new(0);

pub fn build_number() -> u32 {
    let b = BUILD.load(Ordering::Relaxed);
    if b != 0 {
        return b;
    }
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        csd: [0; 128],
    };
    let build = unsafe {
        if RtlGetVersion(&mut info) == 0 && info.build != 0 {
            info.build
        } else {
            0
        }
    };
    BUILD.store(build, Ordering::Relaxed);
    build
}

pub fn is_remote_session() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}

pub fn composition_enabled() -> bool {
    let mut en: i32 = 0;
    let hr = unsafe { DwmIsCompositionEnabled(&mut en) };
    hr == 0 && en != 0
}

fn swca() -> Option<SetWindowCompositionAttributeFn> {
    static FN: OnceLock<Option<SetWindowCompositionAttributeFn>> = OnceLock::new();
    *FN.get_or_init(|| unsafe {
        let module = LoadLibraryA(c"user32.dll".as_ptr() as *const u8);
        if module == 0 {
            return None;
        }
        let proc = GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr() as *const u8);
        if proc == 0 {
            None
        } else {
            Some(std::mem::transmute::<isize, SetWindowCompositionAttributeFn>(proc))
        }
    })
}

fn swca_set(hwnd: isize, state: u32, flags: u32, gradient_color: u32) -> bool {
    let Some(f) = swca() else {
        return false;
    };
    let mut policy = AccentPolicy { state, flags, gradient_color, animation_id: 0 };
    let mut data = WinCompAttrData {
        attrib: WCA_ACCENT_POLICY,
        data: &mut policy as *mut AccentPolicy as *mut c_void,
        size: std::mem::size_of::<AccentPolicy>(),
    };
    unsafe { f(hwnd, &mut data) != 0 }
}

/// 系统层面（不含图形后端）是否具备玻璃条件。
pub fn platform_support() -> Result<(), &'static str> {
    if build_number() < 17763 {
        return Err("需要 Windows 10 1809 或更高版本");
    }
    if is_remote_session() {
        return Err("远程桌面会话不支持玻璃效果");
    }
    if !composition_enabled() {
        return Err("系统未开启桌面合成（DWM）");
    }
    if build_number() < 22621 && swca().is_none() {
        return Err("系统不支持窗口模糊接口");
    }
    Ok(())
}

/// 开启 / 关闭主窗口玻璃效果；返回是否成功应用。
/// `dark`：当前主题是否为深色（Win11 决定亚克力底色的明暗）。
pub fn apply(hwnd: isize, on: bool, dark: bool) -> bool {
    if hwnd == 0 {
        return false;
    }
    if !on {
        // 两个路径都清理一遍，保证从 Win11 亚克力切回普通背景不留残余。
        let none = DWMSBT_NONE;
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &none as *const i32 as *const c_void,
                4,
            );
        }
        if let Some(_) = swca() {
            let _ = swca_set(hwnd, ACCENT_DISABLED, 0, 0);
        }
        return true;
    }

    if build_number() >= 22621 {
        let dark_i: i32 = if dark { 1 } else { 0 };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_i as *const i32 as *const c_void,
                4,
            );
        }
        let kind: i32 = DWMSBT_TRANSIENTWINDOW;
        let hr = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &kind as *const i32 as *const c_void,
                4,
            )
        };
        if hr == 0 {
            return true;
        }
        // Win11 上 Dwm 属性不可用时回退到 SWCA。
    }

    // Windows 10：模糊背景（平滑、无拖动卡顿）；色调由 egui 半透明主题负责。
    swca_set(hwnd, ACCENT_ENABLE_BLURBEHIND, 2, 0)
}

/// 用临时 wgpu 表面探测当前窗口/后端是否支持 `PreMultiplied` 透明合成。
pub fn probe_transparent_surface(hwnd: isize, backend: eframe::wgpu::Backend) -> bool {
    use eframe::wgpu;
    use eframe::wgpu::rwh::{
        RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
    };
    if hwnd == 0 {
        return false;
    }
    let Some(nz) = std::num::NonZeroIsize::new(hwnd) else {
        return false;
    };
    let backends = match backend {
        wgpu::Backend::Vulkan => wgpu::Backends::VULKAN,
        wgpu::Backend::Dx12 => wgpu::Backends::DX12,
        wgpu::Backend::Gl => wgpu::Backends::GL,
        _ => wgpu::Backends::PRIMARY,
    };
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..Default::default() });
    let mut wh = Win32WindowHandle::new(nz);
    // Vulkan 后端的窗口表面创建要求带 Win32 hinstance。
    let hinst = unsafe { GetModuleHandleW(std::ptr::null()) };
    wh.hinstance = std::num::NonZeroIsize::new(hinst);
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
        raw_window_handle: RawWindowHandle::Win32(wh),
    };
    let surface = match unsafe { instance.create_surface_unsafe(target) } {
        Ok(s) => s,
        Err(_) => return false,
    };
    let options = wgpu::RequestAdapterOptions {
        compatible_surface: Some(&surface),
        ..Default::default()
    };
    let adapter = block_on(instance.request_adapter(&options));
    let Some(adapter) = adapter else {
        return false;
    };
    let caps = surface.get_capabilities(&adapter);
    caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied)
}

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};
    let mut fut = pin!(fut);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
}