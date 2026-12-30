//! 插件宿主：`<exe 目录>\plugins\<id>\plugin.toml` + 同名 dylib / 子进程入口。
//!
//! 加载规则（与 docs/PLUGIN_ABI.md 一致）：
//! - `plugin.toml` 有 `id / name / version / kind / api_version / entry`；
//! - `api_version` 必须是编译期常量 `plugin_api::API_VERSION`，否则跳过（不报错弹窗，只记一条日志）；
//! - dylib 必须导出 `iv_plugin_entry`，返回的 `PluginRoot.struct_size / api_version` 双校验；
//! - 调用一律包 `catch_unwind`，panic 不跨 ABI。

use std::path::{Path, PathBuf};

use plugin_api::{
    API_VERSION, DecoderVtable, ENTRY_SYMBOL, IV_ERR_DECODE, IV_ERR_IO, IV_ERR_PANIC,
    IV_ERR_TOO_LARGE, IV_ERR_UNSUPPORTED, IV_OK, KIND_DECODER, KIND_EXPORTER, KIND_TOOL,
    PROBE_SYMBOL, PluginRoot, check_header,
};
use serde::Deserialize;

/// 插件返回的错误码 → 用户可读文案。
fn rc_message(rc: i32) -> String {
    let msg = match rc {
        IV_ERR_UNSUPPORTED => "插件不支持该文件（颜色模式、位深或压缩方式不受支持）",
        IV_ERR_IO => "插件读取文件失败",
        IV_ERR_DECODE => "文件内容损坏或不是有效的图片文件",
        IV_ERR_PANIC => "插件解码时发生内部错误",
        IV_ERR_TOO_LARGE => "图像尺寸超过解码上限",
        _ => "插件返回未知错误",
    };
    format!("{msg}（错误码 {rc}）")
}

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    pub api_version: u32,
    pub entry: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub enabled_by_default: bool,
    #[serde(default)]
    pub description: String,
}

pub struct Plugin {
    pub manifest: Manifest,
    pub dir: PathBuf,
    pub enabled: bool,
    lib: Option<libloading::Library>,
    root: *const PluginRoot,
}

// 插件句柄只在本进程内使用；dylib 内部状态由插件自己保证线程安全（文档要求）。
unsafe impl Send for Plugin {}
unsafe impl Sync for Plugin {}

impl Plugin {
    pub fn kind(&self) -> &str {
        &self.manifest.kind
    }

    fn decoder(&self) -> Option<&DecoderVtable> {
        if self.root.is_null() {
            return None;
        }
        let d = unsafe { (*self.root).decoder };
        if d.is_null() {
            None
        } else {
            Some(unsafe { &*d })
        }
    }

    /// 用该插件解码：返回（宽、高、BGRA）。
    pub fn decode(&self, path: &Path) -> Result<(u32, u32, Vec<u8>), String> {
        let vt = self.decoder().ok_or_else(|| "插件未提供解码器".to_string())?;
        let f = vt.decode_file.ok_or_else(|| "插件 decode_file 为空".to_string())?;
        let free = vt.free_image;
        let utf8 = path.to_string_lossy().into_owned();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            let mut img = plugin_api::IvImage::empty();
            let rc = f(utf8.as_ptr(), utf8.len(), &mut img);
            if rc != IV_OK {
                if let Some(free) = free {
                    free(&mut img);
                }
                return Err(rc_message(rc));
            }
            let expected = (img.width as usize)
                .checked_mul(img.height as usize)
                .and_then(|n| n.checked_mul(4));
            if img.data.is_null() || img.data_len == 0 {
                if let Some(free) = free {
                    free(&mut img);
                }
                return Err("插件返回空图像".to_string());
            }
            if img.width == 0 || img.height == 0 || expected != Some(img.data_len) {
                let detail = format!(
                    "插件返回图像尺寸与像素长度不匹配：{}×{} / {} 字节",
                    img.width, img.height, img.data_len
                );
                if let Some(free) = free {
                    free(&mut img);
                }
                return Err(detail);
            }
            let (w, h) = (img.width, img.height);
            let slice = std::slice::from_raw_parts(img.data, img.data_len);
            let data_len = img.data_len;
            let mut out: Vec<u8> = Vec::new();
            if out.try_reserve_exact(data_len).is_err() {
                if let Some(free) = free {
                    free(&mut img);
                }
                return Err("内存不足，无法分配插件返回的图片缓冲".to_string());
            }
            out.extend_from_slice(slice);
            if let Some(free) = free {
                free(&mut img);
            }
            Ok((w, h, out))
        }));
        match res {
            Ok(v) => v,
            Err(_) => Err("插件内部 panic（已拦截，未跨 ABI）".into()),
        }
    }

    /// 可选尺寸探测：插件导出 `iv_plugin_probe` 时可在不分配像素的情况下拿宽高。
    pub fn probe_size(&self, path: &Path) -> Option<(u32, u32)> {
        let lib = self.lib.as_ref()?;
        let sym: libloading::Symbol<
            unsafe extern "C" fn(*const u8, usize, *mut u32, *mut u32) -> i32,
        > = unsafe { lib.get(PROBE_SYMBOL) }.ok()?;
        let utf8 = path.to_string_lossy().into_owned();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            let (mut w, mut h) = (0u32, 0u32);
            let rc = sym(utf8.as_ptr(), utf8.len(), &mut w, &mut h);
            if rc == IV_OK && w > 0 && h > 0 {
                Some((w, h))
            } else {
                None
            }
        }));
        res.ok().flatten()
    }
}

pub struct PluginHost {
    pub plugins: Vec<Plugin>,
    /// 被跳过的插件及原因，设置页里直接显示。
    pub skipped: Vec<(String, String)>,
}

impl PluginHost {
    pub fn plugins_dir() -> PathBuf {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        exe.parent().map(|p| p.join("plugins")).unwrap_or_else(|| PathBuf::from("plugins"))
    }

    pub fn load_all(enabled_of: impl Fn(&str, bool) -> bool) -> Self {
        let mut host = Self { plugins: Vec::new(), skipped: Vec::new() };
        let dir = Self::plugins_dir();
        let Ok(rd) = std::fs::read_dir(&dir) else { return host };
        for entry in rd.flatten() {
            let pdir = entry.path();
            if !pdir.is_dir() {
                continue;
            }
            let toml_path = pdir.join("plugin.toml");
            let Ok(txt) = std::fs::read_to_string(&toml_path) else { continue };
            let manifest: Manifest = match toml::from_str(&txt) {
                Ok(m) => m,
                Err(e) => {
                    host.skipped.push((pdir.display().to_string(), format!("plugin.toml 解析失败: {e}")));
                    continue;
                }
            };
            if manifest.api_version != API_VERSION {
                host.skipped.push((manifest.id.clone(), format!("api_version {} != {}", manifest.api_version, API_VERSION)));
                continue;
            }
            let kind_ok = matches!(manifest.kind.as_str(), "decoder" | "exporter" | "tool");
            if !kind_ok {
                host.skipped.push((manifest.id.clone(), format!("未知 kind: {}", manifest.kind)));
                continue;
            }
            if manifest.kind == "exporter" || manifest.kind == "tool" {
                // 子进程类插件不需要 dylib：只登记，用到时按 entry 启动。
                let enabled = enabled_of(&manifest.id, manifest.enabled_by_default);
                host.plugins.push(Plugin { manifest, dir: pdir, enabled, lib: None, root: std::ptr::null() });
                continue;
            }

            let lib_path = pdir.join(&manifest.entry);
            let lib = match unsafe { libloading::Library::new(&lib_path) } {
                Ok(l) => l,
                Err(e) => {
                    host.skipped.push((manifest.id.clone(), format!("加载 {} 失败: {e}", lib_path.display())));
                    continue;
                }
            };
            let root = unsafe {
                let sym: libloading::Symbol<unsafe extern "C" fn() -> *const PluginRoot> =
                    match lib.get(ENTRY_SYMBOL) {
                        Ok(s) => s,
                        Err(e) => {
                            drop(lib);
                            host.skipped.push((manifest.id.clone(), format!("缺少 iv_plugin_entry: {e}")));
                            continue;
                        }
                    };
                sym() as *const PluginRoot
            };
            if !unsafe { check_header(root as *const core::ffi::c_void, std::mem::size_of::<PluginRoot>(), API_VERSION) } {
                host.skipped.push((manifest.id.clone(), "PluginRoot 结构长度或 api_version 不匹配".into()));
                continue;
            }
            // 解码器虚表也做一次双校验。
            let dec_ok = unsafe {
                let d = (*root).decoder;
                d.is_null() || check_header(d as *const core::ffi::c_void, std::mem::size_of::<DecoderVtable>(), API_VERSION)
            };
            if !dec_ok {
                host.skipped.push((manifest.id.clone(), "DecoderVtable 校验失败".into()));
                continue;
            }
            let enabled = enabled_of(&manifest.id, manifest.enabled_by_default);
            host.plugins.push(Plugin { manifest, dir: pdir, enabled, lib: Some(lib), root });
        }
        host
    }

    /// 是否存在任何声明了该扩展名的解码插件（不论当前是否启用）。
    pub fn has_decoder_for_ext(&self, ext: &str) -> bool {
        self.plugins.iter().any(|p| {
            p.kind() == "decoder"
                && p.manifest.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext))
        })
    }

    /// 按扩展名找一个启用的解码插件。
    pub fn decoder_for_ext(&self, ext: &str) -> Option<&Plugin> {
        self.plugins.iter().find(|p| {
            p.enabled
                && p.kind() == "decoder"
                && p.manifest.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext))
        })
    }

    pub fn kind_code(kind: &str) -> u32 {
        match kind {
            "decoder" => KIND_DECODER,
            "exporter" => KIND_EXPORTER,
            _ => KIND_TOOL,
        }
    }
}
