//! 1) 链接自带静态解码库（HEIC / RAW），不依赖用户安装任何系统扩展。
//!
//! 库文件由 `vendor\_tools\*.bat` 用 VS 自带 cmake + MSVC 编出（静态 CRT /MT），
//! 放在 `vendor\lib\`；头文件在 `vendor\include\`，Rust 侧只按 C ABI 声明。
//!
//! 三条库缺任何一条时不会失败，只是 HEIC/RAW 打开会退回系统 WIC 解码器
//! （`LIBRAW_AVAILABLE` / `LIBHEIF_AVAILABLE` 两个 cfg 控制源码里是否声明符号）。
//!
//! 2) 把 `assets\icon.ico` 编进 exe 资源（资源管理器 / 任务栏 / 快捷方式 / 卸载项都读它）：
//! 用 Windows SDK 自带的 rc.exe 生成 .res，再作为链接输入交给 link.exe。

use std::path::{Path, PathBuf};

fn find_rc(root: &Path) -> Option<PathBuf> {
    // 优先用 Windows Kits 里版本号最高的一份 x64 rc.exe
    let kits = [
        PathBuf::from("C:\\Program Files (x86)\\Windows Kits\\10\\bin"),
        PathBuf::from("C:\\Program Files\\Windows Kits\\10\\bin"),
    ];
    let mut best: Option<(Vec<u32>, PathBuf)> = None;
    for base in kits {
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        for e in rd.flatten() {
            let ver: Vec<u32> = e
                .file_name()
                .to_string_lossy()
                .split('.')
                .filter_map(|s| s.parse::<u32>().ok())
                .collect();
            let rc = e.path().join("x64").join("rc.exe");
            if !rc.exists() {
                continue;
            }
            if best.as_ref().map(|(v, _)| ver > *v).unwrap_or(true) {
                best = Some((ver, rc));
            }
        }
    }
    if let Some((_, p)) = best {
        return Some(p);
    }
    // 退路：rc.exe 在 PATH 里
    let out = std::process::Command::new("where").arg("rc.exe").output().ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout);
        let first = s.lines().next()?.trim().to_string();
        let p = PathBuf::from(first);
        if p.exists() {
            return Some(p);
        }
    }
    let _ = root;
    None
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
    let lib = root.join("vendor").join("lib");
    println!("cargo:rerun-if-changed={}", lib.display());

    // 版本号唯一来源：仓库根目录 VERSION（格式 YYYYMMDDNN）。
    let version_file = root.join("VERSION");
    println!("cargo:rerun-if-changed={}", version_file.display());
    let app_version = std::fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "0.0.0-0".to_string());
    println!("cargo:rustc-env=PICVIEWER_VERSION={app_version}");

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

    // ---- exe 资源图标 ----
    let ico = root.join("assets").join("icon.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && ico.exists() {
        if let Some(rc_exe) = find_rc(&root) {
            let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_else(|_| ".".into()));
            let rc_file = out_dir.join("app_icon.rc");
            let res_file = out_dir.join("app_icon.res");
            // 1 = 最小图标资源 ID；rc.exe 的 .rc 字符串里反斜杠要写成双反斜杠
            let esc = ico.display().to_string().replace('\\', "\\\\");
            let _ = std::fs::write(&rc_file, format!("1 ICON \"{}\"\n", esc));
            let st = std::process::Command::new(&rc_exe)
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_file)
                .arg(&rc_file)
                .status();
            match st {
                Ok(s) if s.success() && res_file.exists() => {
                    println!("cargo:rustc-link-arg-bins={}", res_file.display());
                }
                other => {
                    println!("cargo:warning=rc.exe 生成图标资源失败: {other:?}");
                }
            }
        } else {
            println!("cargo:warning=未找到 rc.exe，exe 将不带资源图标");
        }
    }
}