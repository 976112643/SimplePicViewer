//! 插件 ABI（v1）。
//!
//! 设计约束：
//! - 所有跨 ABI 结构都是 `#[repr(C)]`，且首字段是 `struct_size`，第二字段是 `api_version`。
//! - 宿主先校验 `struct_size` 与 `api_version`，任一不符即跳过该插件（不加载、不报错弹窗）。
//! - 插件内部自行 `catch_unwind`，panic 绝不允许跨 FFI 边界。
//! - 图像数据统一 BGRA8、行优先、stride 显式给出。

#![allow(non_snake_case)]

use core::ffi::c_void;

/// ABI 版本。宿主与插件必须完全一致。
pub const API_VERSION: u32 = 1;

/// 插件类型。
pub const KIND_DECODER: u32 = 0;
pub const KIND_EXPORTER: u32 = 1;
pub const KIND_TOOL: u32 = 2;

/// 入口符号名：`extern "C" fn() -> *const PluginRoot`。
pub const ENTRY_SYMBOL: &[u8] = b"iv_plugin_entry\0";

/// 可选的尺寸探测符号：`unsafe extern "C" fn(path, path_len, *mut width, *mut height) -> i32`。
/// 插件导出后，宿主可在解码前拿到宽高做上限/内存预算；未导出时退回解码后检查。
pub const PROBE_SYMBOL: &[u8] = b"iv_plugin_probe\0";

/// 解码结果码。
pub const IV_OK: i32 = 0;
pub const IV_ERR_UNSUPPORTED: i32 = -1;
pub const IV_ERR_IO: i32 = -2;
pub const IV_ERR_DECODE: i32 = -3;
pub const IV_ERR_PANIC: i32 = -4;
pub const IV_ERR_TOO_LARGE: i32 = -5;

/// 一张 BGRA8 位图。`data` 由插件分配，必须用同一插件的 `free_image` 释放。
#[repr(C)]
pub struct IvImage {
    pub struct_size: u32,
    pub width: u32,
    pub height: u32,
    /// 行字节数（>= width * 4）。
    pub stride: u32,
    pub data: *mut u8,
    pub data_len: usize,
}

impl IvImage {
    pub fn empty() -> Self {
        Self {
            struct_size: core::mem::size_of::<Self>() as u32,
            width: 0,
            height: 0,
            stride: 0,
            data: core::ptr::null_mut(),
            data_len: 0,
        }
    }
}

/// 解码函数：读取 `path` 指向的 UTF-8 路径（非 NUL 结尾），成功时填充 `out`。
pub type DecodeFileFn =
    unsafe extern "C" fn(path: *const u8, path_len: usize, out: *mut IvImage) -> i32;

/// 释放 `IvImage` 内部缓冲区。
pub type FreeImageFn = unsafe extern "C" fn(image: *mut IvImage);

/// 解码器虚表。
#[repr(C)]
pub struct DecoderVtable {
    pub struct_size: u32,
    pub api_version: u32,
    pub decode_file: Option<DecodeFileFn>,
    pub free_image: Option<FreeImageFn>,
    /// 逗号分隔的小写扩展名，例如 `"svg"`。
    pub extensions: *const u8,
    pub extensions_len: u32,
    /// 是否声明支持动图首帧（第一版恒为 0）。
    pub flags: u32,
}

/// 插件根信息。`iv_plugin_entry` 返回指向静态 `PluginRoot` 的指针。
#[repr(C)]
pub struct PluginRoot {
    pub struct_size: u32,
    pub api_version: u32,
    pub kind: u32,
    pub name: *const u8,
    pub name_len: u32,
    pub version: *const u8,
    pub version_len: u32,
    /// `kind == KIND_DECODER` 时有效。
    pub decoder: *const DecoderVtable,
    /// `kind == KIND_EXPORTER` 时的子进程入口（相对插件目录的文件名）。
    pub entry_exe: *const u8,
    pub entry_exe_len: u32,
}

/// 供插件使用：把静态 `&str` 转成 `(*const u8, len)`。
pub fn str_slice(s: &'static str) -> (*const u8, u32) {
    (s.as_ptr(), s.len() as u32)
}

/// 导出器子进程协议：stdin 先读 24 字节头，再读像素。
pub const EXPORT_HEADER_LEN: usize = 24;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ExportHeader {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32, // 0 = BGRA8
    pub quality: u32,
    pub reserved: u32,
}

impl ExportHeader {
    pub fn to_bytes(&self) -> [u8; EXPORT_HEADER_LEN] {
        let mut out = [0u8; EXPORT_HEADER_LEN];
        out[0..4].copy_from_slice(&self.width.to_le_bytes());
        out[4..8].copy_from_slice(&self.height.to_le_bytes());
        out[8..12].copy_from_slice(&self.stride.to_le_bytes());
        out[12..16].copy_from_slice(&self.format.to_le_bytes());
        out[16..20].copy_from_slice(&self.quality.to_le_bytes());
        out[20..24].copy_from_slice(&self.reserved.to_le_bytes());
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < EXPORT_HEADER_LEN {
            return None;
        }
        Some(Self {
            width: u32::from_le_bytes(b[0..4].try_into().ok()?),
            height: u32::from_le_bytes(b[4..8].try_into().ok()?),
            stride: u32::from_le_bytes(b[8..12].try_into().ok()?),
            format: u32::from_le_bytes(b[12..16].try_into().ok()?),
            quality: u32::from_le_bytes(b[16..20].try_into().ok()?),
            reserved: u32::from_le_bytes(b[20..24].try_into().ok()?),
        })
    }
}

/// 判断指针是否满足最小结构长度 + 版本匹配。
///
/// # Safety
/// 调用方必须保证 `ptr` 指向可读内存。
pub unsafe fn check_header(ptr: *const c_void, expect_size: usize, expect_version: u32) -> bool {
    if ptr.is_null() {
        return false;
    }
    let base = ptr as *const u32;
    let size = unsafe { core::ptr::read_unaligned(base) } as usize;
    let ver = unsafe { core::ptr::read_unaligned(base.add(1)) };
    size >= expect_size && ver == expect_version
}
