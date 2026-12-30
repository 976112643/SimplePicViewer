//! 简单图片查看器（SimplePicViewer）。
//!
//! 纯 Rust：egui + wgpu 负责渲染，WIC 负责解码；
//! 大图走 512 瓦片 + 按需 mip 级 + 纹理池 LRU，与 egui 共享同一个 Device/Queue。
//!
//! 命令行（自动化用，正常使用直接双击）：
//! - `--bench <out.json> <huge> <big> <a> <b>` 第一阶段性能实测
//! - `--bench2 <out.json> <big> <thumbdir>` 第二阶段编辑/缩略图实测
//! - `--shot <dir> [img]` 出运行截图
//! - `--plugins [探针]` 插件链路自检；`--decode <文件...>` 解码自检（含自带 HEIC/RAW）
//! - `--version` 打印当前版本号（日期 + 当日版数，如 2026123003）
//! - `--assoc-reg <dir.json>` / `--assoc-unreg <dir.json>` 注册表写/清理（供脚本点验）
//! - `--assoc-dialog` 登记全部图片格式并打开默认应用引导卡片（同时拉起系统「默认应用」设置页）
//! - `--set-default` 登记全部图片格式并直接打开系统「默认应用」设置页（不开主窗口）
//! - `--present <fifo|auto|mailbox|fifo-default>` 呈现模式（也可用环境变量 `PICVIEWER_PRESENT`）：
//!   `fifo`（默认）= Fifo + 帧延迟上限 1；`auto` = AutoNoVsync + 1（无垂直同步，本机 Vulkan 走 Immediate）；
//!   `mailbox` = Mailbox + 1；`fifo-default` = 垂直同步 + 默认帧延迟（旧默认配置，回退用）

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assoc;
mod bench;
mod bench2;
mod budget;
mod decode;
mod edit;
mod encode;
mod glass;
mod mapped;
mod memprobe;
mod native;
mod plugins;
mod render;
mod settings;
mod system;
mod theme;
mod tiler;
mod update;
mod wndhook;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

static LOG_T0: Mutex<Option<Instant>> = Mutex::new(None);

/// 应用版本号（日期 + 当日版数，如 `2026123003`），由 build.rs 从仓库根目录 VERSION 注入。
pub const APP_VERSION: &str = env!("PICVIEWER_VERSION");

/// `--tab-once`：首帧往 egui 事件队列里塞一个 Tab 键事件（截图/自检用）。
/// 本机自动化环境无法注入系统级键盘事件，这条通路用来验证 Tab 处理分支本身。
pub static INJECT_TAB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `--tab-hold <ms>`：图片就绪后注入 Tab 按下并保持 ms 毫秒再注入松开（模拟「按住 Tab 看画廊」）。
pub static TAB_HOLD_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct TabHold {
    ms: u64,
    started: Option<Instant>,
}
static TAB_HOLD_REQ: Mutex<Option<TabHold>> = Mutex::new(None);

/// `--drop-sim <文件>`：窗口起来后往 egui 的 dropped_files 里塞一条拖放文件（模拟拖放打开）。
static DROP_SIM: Mutex<Option<PathBuf>> = Mutex::new(None);

fn injected_key(pressed: bool) -> eframe::egui::Event {
    eframe::egui::Event::Key {
        key: eframe::egui::Key::Tab,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: eframe::egui::Modifiers::NONE,
    }
}

/// 由 App::update 每帧调用：推进 --tab-hold / --drop-sim 自检注入（走真实事件路径）。
pub fn selfcheck_step(ctx: &eframe::egui::Context, ready: bool, frame_no: u64) {
    let mut holding = false;
    if let Ok(mut g) = TAB_HOLD_REQ.lock() {
        if let Some(h) = g.as_mut() {
            if ready && h.started.is_none() {
                ctx.input_mut(|i| i.events.push(injected_key(true)));
                h.started = Some(Instant::now());
                TAB_HOLD_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if let Some(t0) = h.started {
                if t0.elapsed().as_millis() as u64 >= h.ms {
                    ctx.input_mut(|i| i.events.push(injected_key(false)));
                    TAB_HOLD_ACTIVE.store(false, std::sync::atomic::Ordering::Relaxed);
                    *g = None;
                } else {
                    holding = true;
                }
            }
        }
    }
    if holding {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
    if frame_no >= 4 {
        let p = DROP_SIM.lock().ok().and_then(|mut g| g.take());
        if let Some(p) = p {
            ctx.input_mut(|i| {
                i.raw.dropped_files.push(eframe::egui::DroppedFile {
                    path: Some(p.clone()),
                    ..Default::default()
                })
            });
        }
    }
}

/// 极简日志：写到 `%TEMP%\simplepicviewer.log`，不弹窗、不影响界面。
pub fn log_line(s: &str) {
    use std::io::Write as _;
    let _ = LOG_T0;
    let path = std::env::temp_dir().join("simplepicviewer.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", s);
    }
}

fn main() -> eframe::Result<()> {
    // panic 也写进日志，避免窗口版看不到任何痕迹
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        log_line(&format!("PANIC {info}\n{bt}"));
    }));

    let mut args = std::env::args().skip(1).peekable();
    let mut open: Option<PathBuf> = None;
    let mut bench_out: Option<PathBuf> = None;
    let mut bench_files: Vec<PathBuf> = Vec::new();
    let mut bench2_out: Option<PathBuf> = None;
    let mut bench2_files: Vec<PathBuf> = Vec::new();
    let mut shot_dir: Option<PathBuf> = None;
    let mut shot_cat: Option<usize> = None;
    let mut assoc_mode: Option<(bool, PathBuf)> = None;
    let mut unreg_removed: Option<Vec<String>> = None;
    let mut plugins_mode: Option<Option<PathBuf>> = None;
    let mut decode_files: Vec<PathBuf> = Vec::new();
    let mut mem_out: Option<PathBuf> = None;
    let mut mem_files: Vec<PathBuf> = Vec::new();
    let mut present_arg: Option<String> = None;
    let mut assoc_dialog = false;
    let mut set_default = false;
    let mut update_check = false;

    while let Some(a) = args.next() {
        match a.as_str() {
            "--version" | "-V" => {
                println!("SimplePicViewer {}", APP_VERSION);
                return Ok(());
            }
            "--update-check" => update_check = true,
            "--present" => {
                present_arg = args.next();
            }
            "--bench" => {
                bench_out = args.next().map(PathBuf::from);
                while let Some(p) = args.peek() {
                    if p.starts_with("--") {
                        break;
                    }
                    bench_files.push(PathBuf::from(args.next().unwrap()));
                }
            }
            "--bench2" => {
                bench2_out = args.next().map(PathBuf::from);
                while let Some(p) = args.peek() {
                    if p.starts_with("--") {
                        break;
                    }
                    bench2_files.push(PathBuf::from(args.next().unwrap()));
                }
            }
            "--shot" => shot_dir = args.next().map(PathBuf::from),
            // 自检截图：指定最后一张设置页截图的分类索引（0 常规 / 1 文件关联 / 2 外观 / 3 插件 / 4 快捷键）
            "--shot-cat" => {
                shot_cat = args.next().and_then(|v| v.parse::<usize>().ok());
            }
            // 内存自检：--mem <out.json> <图片...>（按序打开采样 + 启动阶段打点）
            "--mem" => {
                mem_out = args.next().map(PathBuf::from);
                while let Some(p) = args.peek() {
                    if p.starts_with("--") {
                        break;
                    }
                    mem_files.push(PathBuf::from(args.next().unwrap()));
                }
            }
            "--tab-once" => {
                INJECT_TAB.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            "--assoc-dialog" => assoc_dialog = true,
            "--set-default" => set_default = true,
            "--tab-hold" => {
                let ms = args.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(800);
                *TAB_HOLD_REQ.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(TabHold { ms, started: None });
            }
            "--drop-sim" => {
                if let Some(p) = args.next() {
                    *DROP_SIM.lock().unwrap_or_else(|e| e.into_inner()) = Some(PathBuf::from(p));
                }
            }
            // 解码自检：--decode <文件...>
            "--decode" => {
                while let Some(p) = args.peek() {
                    if p.starts_with("--") {
                        break;
                    }
                    decode_files.push(PathBuf::from(args.next().unwrap()));
                }
            }
            // 插件自检：--plugins [探针文件]
            "--plugins" => {
                let probe = match args.peek() {
                    Some(p) if !p.starts_with("--") => args.next().map(PathBuf::from),
                    _ => None,
                };
                plugins_mode = Some(probe);
            }
            // 注册表点验：register=true/false，参数是「扩展名清单 json 文件」
            "--assoc-reg" => {
                if let Some(p) = args.next() {
                    assoc_mode = Some((true, PathBuf::from(p)));
                }
            }
            "--assoc-unreg" => {
                if let Some(p) = args.next() {
                    assoc_mode = Some((false, PathBuf::from(p)));
                    // 可选的第二个参数：要取消的扩展名清单
                    if let Some(q) = args.peek() {
                        if !q.starts_with("--") {
                            unreg_removed = Some(
                                std::fs::read_to_string(PathBuf::from(args.next().unwrap()))
                                    .ok()
                                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                                    .unwrap_or_default(),
                            );
                        }
                    }
                }
            }
            other => {
                if !other.starts_with("--") {
                    open = Some(PathBuf::from(other));
                }
            }
        }
    }

    // 更新检查自检（不打 GUI；用于排查网络/接口问题）
    if update_check {
        match update::check_latest(APP_VERSION) {
            Ok(Some(u)) => {
                println!(
                    "UPDATE {} -> {} source={} page={} asset={}",
                    APP_VERSION,
                    u.version,
                    u.source,
                    u.page_url,
                    u.asset_url.unwrap_or_else(|| "(无安装包资产)".into())
                );
            }
            Ok(None) => println!("UPDATE {} 已是最新版本", APP_VERSION),
            Err(e) => println!("UPDATE 检查失败：{e}"),
        }
        return Ok(());
    }

    // 解码自检（含自带 HEIC/RAW 库），不打 GUI
    if !decode_files.is_empty() {
        println!(
            "NATIVE heif={} raw={}",
            native::heif_available(),
            native::raw_available()
        );
        let settings = settings::Settings::load();
        let host = plugins::PluginHost::load_all(|id, d| settings.plugin_on(id, d));
        let mut bad = 0;
        for f in &decode_files {
            let t0 = Instant::now();
            let ext = f
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let plugin_id = host.decoder_for_ext(&ext).map(|p| p.manifest.id.clone());
            match decode::decode_file_with_host(&host, f) {
                Ok(d) => {
                    // 取样校验：全零像素说明解出来是空图
                    let px = d.pixels.as_slice();
                    let n = px.len() / 4;
                    let step = (n / 4096).max(1);
                    let mut nz = 0usize;
                    let mut sum = 0u64;
                    let mut i = 0usize;
                    while i < n {
                        let p = i * 4;
                        if px[p] | px[p + 1] | px[p + 2] != 0 {
                            nz += 1;
                        }
                        sum += px[p] as u64 + px[p + 1] as u64 + px[p + 2] as u64;
                        i += step;
                    }
                    println!(
                        "DECODE OK file={} plugin={} {}×{} orient={} px={} ms={:.1} samples={} nonzero={} sum={} total_ms={:.1}",
                        f.display(),
                        plugin_id.as_deref().unwrap_or("builtin"),
                        d.src_w,
                        d.src_h,
                        d.orientation,
                        n,
                        d.decode_ms,
                        (n / step).max(1),
                        nz,
                        sum,
                        t0.elapsed().as_secs_f64() * 1000.0
                    );
                }
                Err(e) => {
                    bad += 1;
                    println!(
                        "DECODE ERR file={} plugin={} {}",
                        f.display(),
                        plugin_id.as_deref().unwrap_or("builtin"),
                        e
                    );
                }
            }
        }
        println!("DECODE SUMMARY files={} err={}", decode_files.len(), bad);
        return Ok(());
    }

    // 关联注册/清理走纯命令行，不开窗口（脚本点验用）
    if let Some((reg, cfg)) = assoc_mode {        let exe = std::env::current_exe().unwrap_or_default();
        let exts: Vec<String> = std::fs::read_to_string(&cfg)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();
        let out = if reg {
            match assoc::register(&exe, &exts) {
                Ok(()) => format!("REGISTER OK exe={} exts={}", exe.display(), exts.join(",")),
                Err(e) => format!("REGISTER ERR {e}"),
            }
        } else {
            // 取消勾选：keep = 仍勾选的扩展名，removed = 取消勾选的扩展名。
            // 第二个参数可选；不给就认为全部取消（keep 为空）。
            let removed = unreg_removed.unwrap_or_else(|| exts.clone());
            let (res, still) = assoc::unregister(&exe, &exts, &removed);
            match res {
                Ok(()) => format!(
                    "UNREGISTER OK keep={} removed={} still={}",
                    exts.join(","),
                    removed.join(","),
                    still.join(",")
                ),
                Err(e) => format!("UNREGISTER ERR {e}"),
            }
        };
        println!("{out}");
        log_line(&out);
        return Ok(());
    }

    // 默认应用引导：
    // - `--set-default`：登记全部图片格式后直接拉起系统「默认应用」设置页，不开主窗口（脚本/快捷方式用）。
    // - `--assoc-dialog`：登记全部图片格式，主窗口直接停在默认应用引导卡片，并延时拉起系统设置页。
    // Windows 10/11 的 UserChoice 受系统保护，默认程序只能由用户在系统设置里确认；程序只登记能力，不写 UserChoice。
    if set_default || assoc_dialog {
        let exe = std::env::current_exe().unwrap_or_default();
        let exts = assoc::all_exts();
        let reg = assoc::register(&exe, &exts);
        assoc::notify_assoc_changed();
        let msg = format!(
            "[assoc] mode={} exe={} exts={} register={} uri={}",
            if set_default { "set-default" } else { "assoc-dialog" },
            exe.display(),
            exts.join(","),
            match &reg {
                Ok(()) => "OK".to_string(),
                Err(e) => format!("ERR {e}"),
            },
            assoc::default_apps_uri()
        );
        log_line(&msg);
        println!("{msg}");
        if set_default {
            assoc::open_default_apps_settings();
            return Ok(());
        }
        // 主窗口先显示引导卡片，稍后拉起系统「默认应用」设置页
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(1200));
            crate::assoc::open_default_apps_settings();
        });
    }

    // 插件链路自检：扫描 → api_version 校验 → 加载 → 调用（可选探针文件），不打 GUI
    if let Some(probe) = plugins_mode {
        let settings = settings::Settings::load();
        let host = plugins::PluginHost::load_all(|id, d| settings.plugin_on(id, d));
        let dir = plugins::PluginHost::plugins_dir();
        println!("PLUGINS_DIR {}", dir.display());
        for p in &host.plugins {
            println!(
                "OK id={} name={} version={} kind={} api={} ext={} enabled={}",
                p.manifest.id,
                p.manifest.name,
                p.manifest.version,
                p.manifest.kind,
                p.manifest.api_version,
                p.manifest.extensions.join(","),
                p.enabled
            );
        }
        for (id, why) in &host.skipped {
            println!("SKIPPED id={id} reason={why}");
        }
        if let Some(f) = probe {
            let ext = f
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            match host.decoder_for_ext(&ext) {
                Some(p) => match p.decode(&f) {
                    Ok((w, h, px)) => println!(
                        "DECODE OK plugin={} {}×{} bytes={}",
                        p.manifest.id,
                        w,
                        h,
                        px.len()
                    ),
                    Err(e) => println!("DECODE ERR plugin={} {e}", p.manifest.id),
                },
                None => {
                    if host.has_decoder_for_ext(&ext) {
                        println!("DECODE SKIP 插件已关闭 ext=.{ext}（可在 设置 → 插件 中开启）");
                    } else {
                        println!("DECODE SKIP 没有处理 .{ext} 的插件（应回退内置解码）");
                    }
                }
            }
        }
        return Ok(());
    }

    let app_args = app::Args { open, bench_out, bench_files, bench2_out, bench2_files, shot_dir, shot_cat, mem_out, mem_files, assoc_prompt: assoc_dialog };

    // 内存自检：在 eframe 之前先记一个点（此时只有进程本体 + 已加载 DLL）
    if app_args.mem_out.is_some() {
        memprobe::enable();
        memprobe::stage("main: 进入 eframe 之前");
    }

    // wgpu 设备显存分配策略：egui-wgpu 的默认值是 MemoryHints::Performance，
    // 在 DX12 后端会让 gpu-allocator 一次性建 256MB（显存）+ 64MB（主机可见）的堆块，
    // 空窗口也要先付这 320MB 的提交量。改成 MemoryUsage 后堆块按 8MB / 4MB 起步、不够再扩，
    // 瓦片本身只有 1MB 一块，够用。
    let mut wgpu_options = eframe::egui_wgpu::WgpuConfiguration::default();
    // 固定 DX12 + DirectComposition 合成交换链（见 vendor/wgpu-hal 补丁，交换链固定用
    // DXGI_ALPHA_MODE_PREMULTIPLIED 创建）：支持预乘透明（玻璃效果），且不会被 NVIDIA
    // Overlay 当作游戏会话在全屏时判定为游戏并弹 Alt+Z 提示；同时避开 Vulkan 透明交换链
    // 在 NVIDIA 提示出现时整窗泛白的驱动问题。
    wgpu_options.supported_backends = eframe::wgpu::Backends::DX12;
    let egui_descriptor = wgpu_options.device_descriptor.clone();
    wgpu_options.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut desc = egui_descriptor(adapter);
        desc.memory_hints = eframe::wgpu::MemoryHints::MemoryUsage;
        desc
    });

    // 呈现模式 / 帧延迟（解决 Windows wgpu 默认 FIFO 排队 3 帧造成的拖动与交互延迟）：
    // - fifo（默认）：Fifo + desired_maximum_frame_latency = 1（垂直同步但帧延迟上限 1）。
    //   实测本机 Vulkan（GTX 1650 / 621.24）：fifo 在原生拖动时约 60fps、CPU 31ms/2s；
    //   而 AutoNoVsync（Immediate）与 Mailbox 在系统移动循环里会空转跑到 ~600fps、
    //   单核占用 73–80%，故默认取 fifo，仍保留帧延迟上限 1 的低延迟队列。
    // - auto：AutoNoVsync + 1（无垂直同步；Vulkan 支持 Immediate 时落到 Immediate，可能撕裂/高 CPU）。
    // - mailbox：Mailbox + 1（不撕、单帧队列；同样在拖动时高 CPU）。
    // - fifo-default：AutoVsync + 默认帧延迟（旧默认配置，保留作回退）。
    let present_mode_str = present_arg
        .or_else(|| std::env::var("PICVIEWER_PRESENT").ok())
        .unwrap_or_else(|| "fifo".to_string())
        .trim()
        .to_ascii_lowercase();
    let (pm, latency, mode_norm) = match present_mode_str.as_str() {
        "" | "fifo" | "fifo1" => (eframe::wgpu::PresentMode::Fifo, Some(1u32), "fifo"),
        "auto" | "low" => (
            eframe::wgpu::PresentMode::AutoNoVsync,
            Some(1u32),
            "auto",
        ),
        "mailbox" => (eframe::wgpu::PresentMode::Mailbox, Some(1u32), "mailbox"),
        "fifo-default" | "legacy" | "fifo2" => {
            (eframe::wgpu::PresentMode::AutoVsync, None, "fifo-default")
        }
        other => {
            log_line(&format!(
                "[present] 未知模式 {other:?}，回退默认 fifo（可选 fifo/auto/mailbox/fifo-default）"
            ));
            (eframe::wgpu::PresentMode::Fifo, Some(1u32), "fifo")
        }
    };
    wgpu_options.present_mode = pm;
    wgpu_options.desired_maximum_frame_latency = latency;
    log_line(&format!(
        "[present] mode={mode_norm} requested={pm:?} desired_maximum_frame_latency={latency:?}"
    ));

    // 窗口 / 任务栏 / Alt+Tab 图标：与 assets\icon.ico 同源的 256 RGBA（由 make_icon.py 一并导出）
    let icon_rgba = include_bytes!("../assets/icon_256.rgba").to_vec();
    let window_icon = eframe::egui::IconData { rgba: icon_rgba, width: 256, height: 256 };

    // 启动窗口尺寸 / 位置：没有历史记录时默认约 1100×720（按主显示器工作区自适应并居中）；
    // 有历史记录时恢复上次的普通窗口尺寸，并夹到当前显示器工作区内（不小于最小尺寸）。
    wndhook::enable_dpi_awareness();
    let startup_settings = settings::Settings::load();
    let (win_size, win_pos) = startup_window_geometry(&startup_settings);
    log_line(&format!(
        "[window] startup size={}x{} pos={:?} saved={}x{}",
        win_size[0], win_size[1], win_pos, startup_settings.window_w, startup_settings.window_h
    ));
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size(win_size)
        .with_min_inner_size([WIN_MIN_W, WIN_MIN_H])
        .with_transparent(true)
        .with_decorations(false)
        .with_icon(window_icon)
        .with_title("简单图片查看器");
    if let Some(p) = win_pos {
        viewport = viewport.with_position(p);
    }

    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        wgpu_options,
        ..Default::default()
    };

    eframe::run_native(
        "简单图片查看器",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, app_args)))),
    )
}

/// 窗口默认尺寸（逻辑像素，约 1100×720）与最小尺寸。
const WIN_DEFAULT_W: f32 = 1100.0;
const WIN_DEFAULT_H: f32 = 720.0;
const WIN_MIN_W: f32 = 560.0;
const WIN_MIN_H: f32 = 420.0;

/// 计算启动窗口尺寸与居中位置（逻辑 points）。
/// 返回 `(尺寸, 可选位置)`；位置以主显示器工作区居中。
fn startup_window_geometry(s: &settings::Settings) -> ([f32; 2], Option<[f32; 2]>) {
    let scale = (wndhook::system_dpi() as f32 / 96.0).max(0.5);
    let (work_l, work_t, work_w, work_h) = match wndhook::primary_work_area() {
        Some((l, t, r, b)) => {
            let overlap_w = (r - l) as f32;
            let overlap_h = (b - t) as f32;
            (
                l as f32 / scale,
                t as f32 / scale,
                overlap_w / scale,
                overlap_h / scale,
            )
        }
        None => (0.0, 0.0, 1280.0, 800.0),
    };
    if work_w <= 0.0 || work_h <= 0.0 {
        return ([WIN_DEFAULT_W, WIN_DEFAULT_H], None);
    }
    // 预留少量边距，窗口不顶满工作区。
    let pad = (work_w.min(work_h) * 0.03).clamp(8.0, 48.0);
    let hi_w = (work_w - pad * 2.0).max(1.0);
    let hi_h = (work_h - pad * 2.0).max(1.0);
    let has_saved = s.window_w >= WIN_MIN_W && s.window_h >= WIN_MIN_H;
    let base_w = if has_saved { s.window_w } else { WIN_DEFAULT_W };
    let base_h = if has_saved { s.window_h } else { WIN_DEFAULT_H };
    let w = base_w.clamp(WIN_MIN_W.min(hi_w), hi_w);
    let h = base_h.clamp(WIN_MIN_H.min(hi_h), hi_h);
    let x = work_l + (work_w - w) * 0.5;
    let y = work_t + (work_h - h) * 0.5;
    ([w.round(), h.round()], Some([x.round(), y.round()]))
}
