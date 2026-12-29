//! PSD / PSB 解码插件（ABI v1）。
//!
//! 布局严格对齐 `crates/plugin_api`：
//! - 所有跨 ABI 结构 `#[repr(C)]`，首字段 `struct_size`、次字段 `api_version`；
//! - 入口符号 `iv_plugin_entry` 返回静态 `PluginRoot` 指针；
//! - `decode_file` 全程 `catch_unwind`，panic 绝不跨 ABI；
//! - 输出 BGRA8、行优先、stride = width * 4；缓冲由本插件分配，`free_image` 同分配器释放。
//!
//! 解码范围：PSD（version 1）与 PSB（version 2）的合成图（暂存于文件尾部的合并图像数据）。
//! 支持 8/16 位 RGB、RGBA、灰度、CMYK，原始 / RLE / ZIP 压缩；带图层文件直接跳过图层区读取
//! 合成图，保持 PSD 的像素方向（不翻转）。尺寸与内存上限在解析前校验，返回明确错误码。

#![allow(non_snake_case)]

mod psd;

use plugin_api::{
    API_VERSION, IV_ERR_DECODE, IV_ERR_IO, IV_ERR_PANIC, IV_ERR_TOO_LARGE, IV_ERR_UNSUPPORTED,
    IV_OK, DecoderVtable, IvImage, KIND_DECODER, PluginRoot,
};
use std::panic::catch_unwind;
use std::ptr;

static PLUGIN_NAME: &str = "PSD Decoder";
static PLUGIN_VERSION: &str = "0.1.0";
static EXTENSIONS: &str = "psd,psb";

// foreign ABI 结构里含裸指针，类型本身未实现 Sync；这里用透明包装本地声明 Sync。
#[repr(transparent)]
struct SyncVtable(DecoderVtable);
unsafe impl Sync for SyncVtable {}

#[repr(transparent)]
struct SyncRoot(PluginRoot);
unsafe impl Sync for SyncRoot {}

static VTABLE: SyncVtable = SyncVtable(DecoderVtable {
    struct_size: core::mem::size_of::<DecoderVtable>() as u32,
    api_version: API_VERSION,
    decode_file: Some(decode_file),
    free_image: Some(free_image),
    extensions: EXTENSIONS.as_ptr(),
    extensions_len: EXTENSIONS.len() as u32,
    flags: 0,
});

static ROOT: SyncRoot = SyncRoot(PluginRoot {
    struct_size: core::mem::size_of::<PluginRoot>() as u32,
    api_version: API_VERSION,
    kind: KIND_DECODER,
    name: PLUGIN_NAME.as_ptr(),
    name_len: PLUGIN_NAME.len() as u32,
    version: PLUGIN_VERSION.as_ptr(),
    version_len: PLUGIN_VERSION.len() as u32,
    decoder: &VTABLE.0,
    entry_exe: ptr::null(),
    entry_exe_len: 0,
});

/// 插件入口：返回静态 PluginRoot 指针。
#[unsafe(no_mangle)]
pub extern "C" fn iv_plugin_entry() -> *const PluginRoot {
    &ROOT.0
}

/// 内部解码实现；返回 IvImage（成功）或错误码。
fn decode_inner(path: *const u8, path_len: usize) -> Result<IvImage, i32> {
    if path.is_null() || path_len == 0 {
        return Err(IV_ERR_UNSUPPORTED);
    }

    let raw = unsafe { std::slice::from_raw_parts(path, path_len) };
    let path_str = std::str::from_utf8(raw).map_err(|_| IV_ERR_UNSUPPORTED)?;

    let file = std::fs::File::open(path_str).map_err(|_| IV_ERR_IO)?;
    let file_len = file.metadata().map_err(|_| IV_ERR_IO)?.len();
    let reader = std::io::BufReader::new(file);

    let (width, height, buf) = psd::decode_reader(reader, file_len).map_err(|e| e.code())?;
    let stride = width.checked_mul(4).ok_or(IV_ERR_TOO_LARGE)?;
    let expected = (stride as usize).checked_mul(height as usize).ok_or(IV_ERR_TOO_LARGE)?;
    if buf.len() != expected || width == 0 || height == 0 {
        return Err(IV_ERR_DECODE);
    }

    let data_len = buf.len();
    let boxed: Box<[u8]> = buf.into_boxed_slice();
    let data = Box::into_raw(boxed) as *mut u8;

    Ok(IvImage {
        struct_size: core::mem::size_of::<IvImage>() as u32,
        width,
        height,
        stride,
        data,
        data_len,
    })
}

/// 解码 FFI 边界：全程 catch_unwind，panic 回 IV_ERR_PANIC，绝不跨 ABI。
#[unsafe(no_mangle)]
unsafe extern "C" fn decode_file(path: *const u8, path_len: usize, out: *mut IvImage) -> i32 {
    let result = catch_unwind(std::panic::AssertUnwindSafe(|| decode_inner(path, path_len)));
    match result {
        Ok(Ok(img)) => {
            if out.is_null() {
                return IV_ERR_DECODE;
            }
            unsafe { *out = img };
            IV_OK
        }
        Ok(Err(code)) => code,
        Err(_) => IV_ERR_PANIC,
    }
}

/// 释放 `IvImage` 缓冲：必须用与分配时相同的全局分配器。
#[unsafe(no_mangle)]
unsafe extern "C" fn free_image(image: *mut IvImage) {
    if image.is_null() {
        return;
    }
    let img = unsafe { &mut *image };
    if !img.data.is_null() && img.data_len > 0 {
        let slice = unsafe { std::slice::from_raw_parts_mut(img.data, img.data_len) };
        let boxed: Box<[u8]> = unsafe { Box::from_raw(slice) };
        drop(boxed);
    }
    img.data = ptr::null_mut();
    img.data_len = 0;
}