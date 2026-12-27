//! 链接自带静态解码库（HEIC / RAW），不依赖用户安装任何系统扩展。
//!
//! 库文件由 `vendor\_tools\*.bat` 用 VS 自带 cmake + MSVC 编出（静态 CRT /MT），
//! 放在 `vendor\lib\`；头文件在 `vendor\include\`，Rust 侧只按 C ABI 声明。
//!
//! 三条库缺任何一条时不会失败，只是 HEIC/RAW 打开会退回系统 WIC 解码器
//! （`LIBRAW_AVAILABLE` / `LIBHEIF_AVAILABLE` 两个 cfg 控制源码里是否声明符号）。

use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let lib = root.join("vendor").join("lib");
    println!("cargo:rerun-if-changed={}", lib.display());

    let has = |name: &str| lib.join(name).exists();

    if has("LibRaw.lib") {
        println!("cargo:rustc-cfg=libraw_available");
        println!("cargo:rustc-link-search=native={}", lib.display());
        println!("cargo:rustc-link-lib=static=LibRaw");
        // LibRaw 内部用到 winsock（读网络路径时）
        println!("cargo:rustc-link-lib=ws2_32");
    }
    if has("libheif.lib") && has("libde265.lib") {
        println!("cargo:rustc-cfg=libheif_available");
        println!("cargo:rustc-link-search=native={}", lib.display());
        println!("cargo:rustc-link-lib=static=libheif");
        println!("cargo:rustc-link-lib=static=libde265");
    }
}
