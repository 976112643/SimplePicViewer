//! 本地设置：`%APPDATA%\SimplePicViewer\settings.json`（只放本机偏好，不放任何联网信息）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Settings {
    /// 首次启动引导是否走完。
    pub first_run_done: bool,
    /// 是否已经引导用户做过「默认打开方式」。
    pub assoc_prompted: bool,
    /// 主题："dark" / "light"。
    #[serde(default = "default_theme")]
    pub theme_str: String,
    /// 勾选参与关联的扩展名（不带点）。
    #[serde(default = "default_assoc_exts")]
    pub assoc_exts: Vec<String>,
    /// 插件开关（插件 id → 是否启用）。
    pub plugin_enabled: std::collections::HashMap<String, bool>,
    /// 瓦片纹理池上限（MB）。
    pub cache_mb: u64,
    /// 单图解码上限（百万像素），超过则拒绝打开，避免一次性吃满内存。
    pub max_decode_mp: u32,
    /// 打开文件时是否自动适应窗口。
    pub fit_on_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            first_run_done: false,
            assoc_prompted: false,
            theme_str: default_theme(),
            assoc_exts: default_assoc_exts(),
            plugin_enabled: Default::default(),
            cache_mb: 512,
            max_decode_mp: 320,
            fit_on_open: true,
        }
    }
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_assoc_exts() -> Vec<String> {
    [
        "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "cr2", "nef", "arw",
        "psd", "psb",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

pub fn dir() -> PathBuf {
    // 自检/自动化可用环境变量隔离配置目录，不影响正常使用时的 %APPDATA% 路径。
    if let Ok(d) = std::env::var("PICVIEWER_SETTINGS_DIR") {
        if !d.trim().is_empty() {
            return PathBuf::from(d);
        }
    }
    let base =
        std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    base.join("SimplePicViewer")
}

pub fn path() -> PathBuf {
    dir().join("settings.json")
}

/// 旧版配置目录（改名前的 `%APPDATA%\ImageLens`），只用于一次性迁移。
fn legacy_path() -> PathBuf {
    let base =
        std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."));
    base.join("ImageLens").join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        if let Ok(s) = std::fs::read_to_string(path()) {
            return serde_json::from_str(&s).unwrap_or_default();
        }
        // 新目录还没有配置：若旧目录存在就搬一次（保住用户已选的主题等偏好），
        // 迁移后只写新目录，旧目录不再读取也不再写入。
        if let Ok(s) = std::fs::read_to_string(legacy_path()) {
            if let Ok(v) = serde_json::from_str::<Self>(&s) {
                let _ = v.save();
                return v;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let d = dir();
        std::fs::create_dir_all(&d)?;
        let s = serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into());
        std::fs::write(d.join("settings.json"), s)
    }

    pub fn plugin_on(&self, id: &str, default: bool) -> bool {
        *self.plugin_enabled.get(id).unwrap_or(&default)
    }
}
