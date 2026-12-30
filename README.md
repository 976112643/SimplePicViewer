<h1 align="center">简单图片查看器 · SimplePicViewer</h1>

<p align="center">
  <b>Windows 桌面图片查看器</b><br/>
  纯 Rust 原生实现 · 自带 HEIC / RAW 解码 · 随包 SVG / PSD 插件 · 瓦片化渲染大图 · 支持常用编辑与格式转换
</p>

<p align="center">
  <img alt="version" src="https://img.shields.io/badge/version-2026123101-4C9EFF?style=flat-square">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-2024-000000?style=flat-square&logo=rust&logoColor=white">
  <img alt="platform" src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6?style=flat-square">
  <img alt="renderer" src="https://img.shields.io/badge/renderer-egui%20%2B%20wgpu-0F766E?style=flat-square">
</p>

---

## 界面预览

<p align="center">
  <a href="docs/readme/main-light.png"><img src="docs/readme/main-light.png" height="420" alt="主界面"></a>
  &nbsp;&nbsp;
  <a href="docs/readme/context-menu-dark.png"><img src="docs/readme/context-menu-dark.png" height="420" alt="深色主题与右键菜单"></a>
</p>
<p align="center">
  <a href="docs/readme/settings-light.png"><img src="docs/readme/settings-light.png" height="280" alt="设置弹窗"></a>
  &nbsp;&nbsp;
  <a href="docs/readme/empty-light.png"><img src="docs/readme/empty-light.png" height="280" alt="空态"></a>
</p>

---

## 功能特性

### 看图
- **顺手的基本操作**：滚轮以光标为中心缩放，按住左键拖动平移，双击图片进入 / 退出全屏
- **目录内切图**：← / → 或 PageUp / PageDown 循环切换同目录图片，Home / End 跳到首尾；窗口左右边缘悬停会淡入圆形切图箭头
- **缩略图画廊**：按住 Tab 显示、松开隐藏；点按 Tab 或空格开关，点击缩略图直接切换
- **小地图**：图片放大超出窗口时，右下角显示整图小地图，可点击或拖动定位视口
- **真全屏**：全屏覆盖整个屏幕（含任务栏），隐藏标题栏与工具条，Esc 退出并还原窗口；在画布内双击图片也可进入 / 退出全屏
- **大图渲染**：512×512 瓦片 + mipmap 级联 + LRU 纹理池，万像素级大图分块解码与缩放
- **大图内存优化**：解码前先按尺寸做像素上限、可用内存与临时磁盘预算检查；超过阈值的超大图写入临时文件并内存映射，不再一次性占满堆内存，关闭或切换图片自动清理；大图加载时先显示低分辨率代理图，再无缝切到高清映射图
- **两种主题**：深色 / 浅色 / 跟随 Windows 系统；设置自动保存到 `%APPDATA%\SimplePicViewer\settings.json`
- **玻璃效果**：设置 → 外观可开启系统玻璃 / 亚克力背景（Windows 11 使用亚克力，Windows 10 使用窗口模糊），默认关闭；切换即时生效并保存，全屏时自动保持不透明背景，系统或图形后端不支持时自动禁用
- **窗口体验**：无边框自绘标题栏窗口带系统原生阴影，全屏无阴影；首次启动默认约 1100×720 并在当前屏幕工作区居中，退出时记住普通窗口尺寸（最大化 / 全屏不覆盖），下次启动按当前工作区自适应恢复

### 编辑与保存
- **裁切**：8 个手柄、自由 / 1:1 / 4:3 / 16:9 比例，方向键微调（Shift ×10），保存为新文件
- **调整大小**：锁定比例或按百分比缩放，可选 Lanczos3 / Catmull-Rom / 最近邻
- **旋转与翻转**：90° 旋转、水平 / 垂直翻转，支持撤销 / 重做
- **另存为**：JPG / PNG / BMP / TIF / GIF / ICO / WEBP，默认格式跟随原图；有损格式可调质量；JPEG 可保留 EXIF 与 ICC

### 格式支持
| 类别 | 格式 |
| --- | --- |
| 常见位图 | JPG、PNG、BMP、GIF、TIF、WEBP、ICO、DDS |
| 手机照片 | HEIC、HEIF（自带 libheif / libde265 解码，不依赖系统扩展） |
| 相机 RAW | CR2、CR3、CRW、NEF、NRW、ARW、SRF、SR2、DNG、RAF、ORF、RW2、PEF、SRW（自带 LibRaw 解码） |
| 矢量图 | SVG（随包插件，按原始尺寸渲染） |
| Photoshop | PSD、PSB（随包 psd 解码插件，读取合成图：RGB / RGBA、16 位、灰度、CMYK，支持原始 / RLE / ZIP 压缩） |
| 写出 | JPG、PNG、BMP、TIF、GIF、ICO、WEBP |

> 随包插件可在「设置 → 插件」中单独开关，切换后立即生效，无需重启；关闭后打开对应格式会提示开启。

### 界面与系统集成
- 自绘标题栏与底部浮动工具条，所有弹窗只能由自身按钮关闭，避免误点关闭
- 原生窗口阴影（DWM）：普通窗口四周柔和阴影随移动 / 缩放 / 最大化 / 全屏正确切换，全屏无阴影
- 系统玻璃 / 亚克力背景：Windows 11 优先 `DWM_SYSTEMBACKDROP_TYPE` 亚克力，Windows 10 使用 `SetWindowCompositionAttribute` 模糊
- 窗口尺寸记忆：普通窗口尺寸去抖写入 `settings.json`，退出时兜底保存；最大化 / 全屏尺寸不覆盖已保存的普通尺寸
- Windows 安装版（per-user，免管理员），安装后提供开始菜单与桌面快捷方式
- 注册右键菜单「用简单图片查看器打开」与「打开方式」列表项
- 默认图片查看器引导：安装完成后拉起 Windows「默认应用」设置页，协助完成一次确认
- 关于与更新：设置 → 关于显示版本、项目仓库（Gitee / GitHub）与开源协议；支持检查更新（Gitee / GitHub Releases，发布说明优先），发现新版本后可打开发行版页，或自动下载安装包并启动安装
- 全局提示统一为 2 秒自动消失，不再久留遮挡画面

---

## 快捷键

| 按键 | 功能 |
| --- | --- |
| `←` / `→`、`PageUp` / `PageDown` | 上一张 / 下一张（当前目录内循环） |
| `Home` / `End` | 首张 / 末张 |
| `Tab`（按住 / 点按）、`空格` | 缩略图画廊 |
| 滚轮 / 左键拖动 / 双击图片 | 缩放 / 平移 / 进入、退出全屏 |
| `0` / `1` | 适应窗口 / 100% |
| `Ctrl+O` | 打开图片 |
| `Ctrl+C` | 复制当前图片到剪贴板 |
| `Delete` | 删除当前图片（二次确认后移到回收站） |
| `Ctrl+Z` / `Ctrl+Shift+Z` | 撤销 / 重做（旋转、翻转、裁切等） |
| `Esc` | 退出全屏 / 取消裁切 |

---

## 快速开始

系统要求：**Windows 10 / 11 x64**。

1. 运行安装包 `SimplePicViewer-Setup-2026123101.exe`，按向导完成安装。
2. 安装向导的任务页默认勾选「将简单图片查看器设为默认图片查看器（安装完成后打开系统默认应用设置）」。
3. 安装完成后会打开引导卡片并拉起 Windows「默认应用」设置页，按提示确认一次即可。

### 设为默认图片查看器

Windows 10 / 11 的默认程序受系统保护，安装器和程序不会静默改写，需要手动确认一次：

- **Windows 10**：设置 → 应用 → 默认应用 → 按应用设置默认值 → 简单图片查看器 → 管理，把各图片格式设为简单图片查看器
- **Windows 11**：会直接打开「简单图片查看器」的默认应用设置页，逐项设为默认即可

确认后，双击 `.jpg` / `.png` / `.heic` / `.cr2` / `.psd` 等格式的图片即由简单图片查看器打开；未确认前仍由原默认程序打开。之后也可以在程序设置弹窗的「文件关联」页重新打开系统设置。

安装器已登记以下格式：`.jpg` `.jpeg` `.png` `.gif` `.webp` `.bmp` `.tif` `.tiff` `.heic` `.heif` `.cr2` `.nef` `.arw` `.psd` `.psb`，并注册右键菜单「用简单图片查看器打开」。

更完整的操作说明见 [dist/使用说明.txt](dist/使用说明.txt)。

---

## 开发与构建

### 环境要求
- Rust 工具链：`x86_64-pc-windows-msvc`
- Visual Studio Build Tools（MSVC 链接器与 Windows SDK，`build.rs` 会调用 Windows Kits 的 `rc.exe` 写入 exe 图标）
- Inno Setup 6（仅打包安装包时需要）

### 编译主程序

```powershell
cargo build --release --target-dir _target
# 产物：_target\release\SimplePicViewer.exe
```

`SimplePicViewer.exe` 为单文件程序，不依赖额外 DLL 或 VC 运行库。SVG / PSD 解码由随包插件提供（`dist\plugins\`）。

版本号采用「日期 + 两位当日版数」（`YYYYMMDDNN`，如 `2026123003`），由仓库根目录 `VERSION` 统一维护：程序界面与 `--version` 通过 `build.rs` 读取该文件，`scripts\build.ps1` 每次出包自动递增并同步 Cargo.toml、安装脚本与文档。

### 随包插件（SVG / PSD）

```powershell
cd crates\psd_decoder
cargo build --release
# 将 target\release\psd_decoder.dll 与 plugin.toml 放到 dist\plugins\psd_decoder\（以及 _target\release\plugins\psd_decoder\）
cd ..\..
python scripts\verify_psd.py          # PSD/PSB 插件与样本自检（无界面）
```

### HEIC / RAW 解码库（可选）

`build.rs` 会从 `vendor\lib\` 查找 `LibRaw.lib`、`libheif.lib`、`libde265.lib` 并静态链接；`vendor\` 不入库，源码与库文件由 `vendor\_tools\*.bat` 在本机用 MSVC / CMake 编译生成。缺少这些库时程序仍可构建，HEIC / RAW 会退回系统 WIC 解码。

### 打包安装包

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
# 自动递增版本号并输出：dist\SimplePicViewer-Setup-2026123101.exe
# （scripts\out\ 同步生成；同一天再次运行自动递增为 -2、-3…）
```

- 出包脚本默认自动递增 `VERSION`、重新编译主程序、生成安装包并同步到 `dist\`；`-NoBump` 沿用当前版本，`-SkipCargoBuild` 跳过编译
- 打包前静态自检：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check_installer.ps1`
- 单元测试：`cargo test --release --target-dir _target`
- 详细打包与注册表说明见 [scripts/README-打包.md](scripts/README-打包.md)

---

## 目录结构

```
picviewer/
├── src/                  # 主程序源码（app、decode、encode、render、edit、assoc、settings 等）
├── crates/
│   ├── plugin_api/       # 解码插件接口定义
│   ├── svg_decoder/      # SVG 解码插件（基于 resvg）
│   └── psd_decoder/      # PSD / PSB 解码插件（合成图，flate2）
├── assets/               # 应用图标与预览图
├── docs/                 # 使用说明、UI 布局、测试截图
├── scripts/              # 安装包脚本（Inno Setup）与构建 / 打包 / 自检脚本
├── testdata/             # 测试图片
├── dist/                 # 发布目录（主程序、使用说明、随包插件）
├── build.rs              # 静态解码库链接与 exe 图标资源
└── Cargo.toml
```

---

## 技术栈与实现

- **语言**：Rust 2024
- **界面与渲染**：eframe / egui 0.29 + wgpu 22（Vulkan / DX12 自动选择；透明合成随后端能力自动探测）
- **图像解码**：Windows WIC（常见位图）+ libheif / libde265（HEIC）+ LibRaw（RAW）+ SVG / PSD 插件（PSD / PSB 随包解码）
- **图像编码**：WIC、image-webp，自实现 GIF 索引色与 ICO 封装
- **窗口与系统集成**：Win32 原生窗口拖动 / 缩放与系统阴影（`wndhook.rs`）、窗口玻璃效果（`glass.rs`）、窗口尺寸记忆（`main.rs` / `app.rs`）、注册表文件关联（`assoc.rs`）、回收站删除
- **插件机制**：`plugins\<名字>\plugin.toml` + 动态库，启动时加载、可按插件单独开关并即时生效；插件接口位于 `crates/plugin_api`

详细设计与实测记录见 `docs/` 目录。

---

## 仓库与下载

- Gitee：[gitee.com/id0911/SimplePicViewer](https://gitee.com/id0911/SimplePicViewer)
- GitHub：[github.com/976112643/SimplePicViewer](https://github.com/976112643/SimplePicViewer)
- 发行版：在仓库的 Releases 页面下载最新 `SimplePicViewer-Setup-*.exe`；程序内「设置 → 关于 → 检查更新」也会提示新版本

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源，Copyright (c) 2026 976112643。

第三方组件遵循各自许可（见下方列表），其版权与许可声明归各自作者所有。

---

## 第三方组件

- [eframe / egui](https://github.com/emilk/egui) — 窗口与即时模式界面
- [wgpu](https://github.com/gfx-rs/wgpu) — GPU 渲染
- [windows-rs](https://github.com/microsoft/windows-rs) — Win32 / WIC / Shell API
- [image-webp](https://github.com/image-rs/image-webp) — WebP 编码
- [libheif](https://github.com/strukturag/libheif) / [libde265](https://github.com/strukturag/libde265) — HEIC 解码
- [LibRaw](https://github.com/LibRaw/LibRaw) — 相机 RAW 解码
- [resvg](https://github.com/linebender/resvg) — SVG 渲染（随包插件）
- [flate2](https://github.com/rust-lang/flate2-rs) — ZIP 压缩解码（PSD 插件）
- [Inno Setup](https://jrsoftware.org/isinfo.php) — Windows 安装包制作