//! SVG 解码插件（ABI v1）。
//!
//! 布局严格对齐 `crates/plugin_api`：
//! - 所有跨 ABI 结构 `#[repr(C)]`，首字段 `struct_size`、次字段 `api_version`；
//! - 入口符号 `iv_plugin_entry` 返回静态 `PluginRoot` 指针；
//! - `decode_file` 全程 `catch_unwind`，panic 绝不跨 FFI；
//! - 输出 BGRA8、行优先、stride = width * 4；缓冲由本插件分配，`free_image` 同分配器释放。

#![allow(non_snake_case)]

use plugin_api::{
    API_VERSION, IV_ERR_DECODE, IV_ERR_IO, IV_ERR_PANIC, IV_ERR_UNSUPPORTED, IV_OK,
    DecoderVtable, IvImage, KIND_DECODER, PluginRoot,
};
use std::panic::catch_unwind;
use std::ptr;

/// 单边边长上限；超过则按等比缩放，而不是返回超限错误。
const MAX_SIDE: f32 = 8192.0;

static PLUGIN_NAME: &str = "SVG Decoder";
static PLUGIN_VERSION: &str = "0.1.0";
static EXTENSIONS: &str = "svg";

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
    let content = std::fs::read(path_str).map_err(|_| IV_ERR_IO)?;

    let opt = resvg::usvg::Options::default();
    // 系统字体解析器（懒加载），保证 SVG 文字能正常成字形。
    let font_resolver = resvg::usvg::FontdbResolver::system();
    let resolvers = resvg::usvg::Resolvers {
        image_href: resvg::usvg::ImageHrefResolver::default(),
        font: &font_resolver,
    };
    let tree = resvg::usvg::Tree::from_data(&content, &opt, &resolvers)
        .map_err(|_| IV_ERR_DECODE)?;

    let size = tree.size();
    let natural_w = size.width();
    let natural_h = size.height();
    if natural_w <= 0.0 || natural_h <= 0.0 {
        return Err(IV_ERR_DECODE);
    }

    // 单边超过 MAX_SIDE 时等比缩到上限以内；普通超限也按缩放处理。
    let scale = (MAX_SIDE / natural_w).min(MAX_SIDE / natural_h).min(1.0);
    let target_w = (natural_w * scale).round().max(1.0) as u32;
    let target_h = (natural_h * scale).round().max(1.0) as u32;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h).ok_or(IV_ERR_DECODE)?;
    let transform =
        resvg::tiny_skia::Transform::from_scale(target_w as f32 / natural_w, target_h as f32 / natural_h);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let width = pixmap.width();
    let height = pixmap.height();
    let stride = width.checked_mul(4).ok_or(IV_ERR_DECODE)?;

    // tiny-skia 内部是预乘 RGBA；取出解预乘后的 RGBA，再交换 R/B 得到 BGRA8。
    let rgba = pixmap.take_demultiplied();
    let total = (stride as usize) * (height as usize);
    if rgba.len() != total {
        return Err(IV_ERR_DECODE);
    }

    let mut buf: Vec<u8> = Vec::with_capacity(total);
    for px in rgba.chunks_exact(4) {
        buf.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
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
