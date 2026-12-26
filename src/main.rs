//! 本机自用看图工具（第一阶段原型）。
//!
//! 纯 Rust：egui + wgpu 负责渲染，WIC 负责解码；
//! 大图走 512 瓦片 + 按需 mip 级 + 纹理池 LRU，与 egui 共享同一个 Device/Queue。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assoc;
mod bench;
mod decode;
mod encode;
mod plugins;
mod render;
mod settings;
mod theme;
mod tiler;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    let mut open: Option<PathBuf> = None;
    let mut bench_out: Option<PathBuf> = None;
    let mut bench_files: Vec<PathBuf> = Vec::new();
    let mut shot_dir: Option<PathBuf> = None;

    while let Some(a) = args.next() {
        match a.as_str() {
            "--bench" => {
                bench_out = args.next().map(PathBuf::from);
                while let Some(p) = args.peek() {
                    if p.starts_with("--") {
                        break;
                    }
                    bench_files.push(PathBuf::from(args.next().unwrap()));
                }
            }
            "--shot" => shot_dir = args.next().map(PathBuf::from),
            other => {
                if !other.starts_with("--") {
                    open = Some(PathBuf::from(other));
                }
            }
        }
    }

    let app_args = app::Args { open, bench_out, bench_files, shot_dir };

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1400.0, 900.0])
            .with_min_inner_size([560.0, 420.0])
            .with_decorations(false)
            .with_title("\u{56fe}\u{7247}\u{770b}\u{5668}"),
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "picviewer",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, app_args)))),
    )
}
