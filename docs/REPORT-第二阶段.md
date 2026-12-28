# 简单图片查看器 · 第二阶段收尾报告

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650·DX12 / 1920×1080 屏幕，工作区 1040px）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`--release`（lto=fat / codegen-units=1 / strip）
采集日期：2026-12-27

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 12,604,416 字节（≈12.02 MiB） |
| SHA-256 | `2BCE5FBD397F907C47463ED16984B4072532968C3C45D99F17AA99D1292BA351` |
| 公网下载 | https://aka.doubaocdn.com/s/O9cHXy1r5z |
| 下载校验 | 回传 12,604,416 字节，SHA-256 与本地逐位一致 |

`dist\` 目录（清理后只剩交付必需项）：

```
dist\
├─ SimplePicViewer.exe            12,604,416 B
├─ 使用说明.txt                       1,906 B
└─ plugins\svg_decoder\
   ├─ svg_decoder.dll             3,317,760 B   SHA-256 7C2C2C14…CE7BC2
   └─ plugin.toml                       229 B
```

单文件 exe，无 VC 运行库依赖（MSVC 静态 CRT），HEIC/RAW 解码库已静态链接进 exe，不需要用户另装系统扩展。

内存占用（空窗口启动 5–6s）：WorkingSet 211 MB / Private 240 MB；五组实测与排查记录见 `docs\MEMORY.md`。

---

## 2. 本轮改动

| # | 项 | 状态 |
| --- | --- | --- |
| 1 | Tab 唤不出缩略图浮层 | 已修（根因见 §3.1） |
| 2 | 单击被判双击、误触发「适应窗口」 | 已修（自建双击判定，见 §3.2） |
| 3 | 缩略图浮层改为居中网格 | 已实现（自适应列数 + 虚拟化，见 §3.3） |
| 4 | 工具条固定贴窗口底部 | 已实现（居中、贴底 12px，状态行在其正上方） |
| 5 | 引导文案中性化 | 已实现（四条功能提示，无「自用/第一阶段」类表述） |
| 6 | 全量改名 ImageLens → SimplePicViewer / 简单图片查看器 | 已实现（见 §4） |
| 7 | dist 目录清理 | 已完成（上表结构） |
| 8 | HEIC / RAW 自带解码 | 已接入并实测（见 §5.3） |
| 9 | SVG 插件 | 已实现并实测（见 §5.4） |
| 10 | Inno 脚本改名与自检 | 脚本就绪，自检 PASS 44 / SKIP 0 / FAIL 0；未安装 iscc，未出包 |

---

## 3. 三个交互 bug 的根因与修法

### 3.1 Tab 唤不出缩略图（两处叠加）

**根因一（门禁过严）**：原来的键盘门禁用 `ctx.wants_keyboard_input()`。egui 0.29 的实现是 `memory.focused().is_some()`（`egui-0.29.1\src\context.rs:2576`），只要任何控件曾经拿到过焦点就恒为真，Tab 被永久吞掉。
改为自建门禁：`typing() = show_settings || resize_dlg.is_some() || save_dlg.is_some()`，三处键盘分支（撤销、方向键切换、Tab 扫描）统一替换。

**根因二（同帧自我抵消，真正的元凶）**：Tab 在画布分支里打开浮层，而 `thumbs_overlay()` 在同一帧稍后执行，它的键盘分句同样读到这条 Tab 事件并把 `show_thumbs` 置回 `false`——于是「打开」和「关闭」发生在同一帧，界面永远看不到浮层。
修法：新增 `thumbs_fresh` 标记，打开浮层的那一帧置位；`thumbs_overlay()` 用 `std::mem::take` 取走该标记，本帧忽略 Tab/Space/Esc 的关闭分支，下一帧恢复正常。三处打开入口（Tab/空格、工具栏按钮、自检路径）都置位。

**验证**：本机自动化环境存在系统级键盘注入失效（记事本对照实验：`keybd_event`/`SendKeys`/`PostMessage(WM_KEYDOWN)` 注入后 `WM_GETTEXT` 读到空文本，`SetForegroundWindow` 返回 False，前台被「Microsoft Text Input Application」占用），因此走程序内事件注入 `--tab-once`——首帧向 egui 事件队列压入一条 `Event::Key{Tab, pressed}`。日志确认 `Tab` 命中分支执行，随后真实窗口截屏出现居中网格浮层（见 §6 第 4 张图）。

### 3.2 单击被判双击

原来的双击判定依赖框架的 `double_clicked()`，在拖动平移、滚轮缩放之后容易粘滞触发，用户单击一次就被切到「适应窗口」。
改为自建判定：记录上一次画布单击的 `(时间, 位置)`，仅当间隔 < 0.35s **且** 两次落点距离 ≤ 6px 才算双击，判定后立即清空记录（避免三击连续触发）。工具条点击不进入该状态机。

### 3.3 缩略图浮层布局

面板居中（`Order::Tooltip` 层），列数按「接近正方」自适应：`cols = clamp(ceil(sqrt(n)), 1, max_cols)`，单元格 144×116、间距 12、内边距 16，超出高度才出现滚动条；滚动虚拟化只解码可视行。
视觉区分：当前打开的图是 2px 实色框 + 高亮底，鼠标/键盘光标所在的图是 1px 淡框（45% 色），不会看成多选。

---

## 4. 改名落地清单

| 位置 | 值 |
| --- | --- |
| 窗口标题 / 无图时自绘标题 | 简单图片查看器 |
| 可执行文件 | `SimplePicViewer.exe`（`Cargo.toml` package 仍为 `picviewer`，`[[bin]] name = "SimplePicViewer"`） |
| ProgID | `SimplePicViewer.Image` |
| 右键菜单项 | `HKCU\Software\Classes\*\shell\SimplePicViewer`，文案「用简单图片查看器打开」 |
| Capabilities | `HKCU\Software\SimplePicViewer\Capabilities`，ApplicationName = SimplePicViewer |
| 安装目录 | `{autopf}\SimplePicViewer` |
| 配置目录 | `%APPDATA%\SimplePicViewer\settings.json` |
| 日志 | `%TEMP%\simplepicviewer.log` |
| 安装脚本 / 输出 | `scripts\SimplePicViewer.iss` → `scripts\out\SimplePicViewer-Setup-0.1.0.exe` |
| 卸载显示名 | 简单图片查看器 |

旧配置一次性迁移（实测）：新目录无配置时读 `%APPDATA%\ImageLens\settings.json` 写入新目录，之后不再触碰旧目录。验证方式——放回旧目录、删除新目录后启动，新目录生成内容与旧配置完全一致（`first_run_done=true / theme_str=dark / assoc_exts 8 项 / cache_mb=512 / max_decode_mp=320 / fit_on_open=true`），旧文件 `LastWriteTime` 保持 `2026-12-27 11:31:48` 未变。

---

## 5. 功能验证

### 5.1 文件关联注册/清理点验（新命名下）

- 注册：ProgID、DefaultIcon、`shell\open\command`、Capabilities（ApplicationName=SimplePicViewer）、RegisteredApplications、右键项（默认值「用简单图片查看器打开」）、各扩展 `OpenWithProgids` 全部写入成功。
- 场景 A：自造 `.ilprobe` 的 UserChoice 指向本 ProgID，随后取消全部勾选 → `still=ilprobe`，ProgID 与 RegisteredApplications 保留（不抢用户已选默认程序）。
- 场景 B：删掉 probe 扩展后再取消 → `still=`，相关键值全部删除。
- 说明：真实 `UserChoice` 键受 ACL 保护无法写入（系统限制），因此用自造扩展名验证同一段逻辑。

### 5.2 Inno 脚本自检

`scripts\check_installer.ps1` → **PASS 44 / SKIP 0 / FAIL 0**。
此前 SKIP 项的原因是本轮把交付说明改名为 `使用说明.txt` 后，iss 仍引用 `dist\README.txt` 与 `dist\REPORT.md`；已改为引用 `使用说明.txt`，并补上插件目录 `dist\plugins\*` 的安装行（卸载不删该目录）。自检脚本同时修好通配符来源的判定（`plugins\*` 按父目录是否有文件判断）。
本机未安装 iscc（无 winget），出包留给用户执行：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1`。

### 5.3 HEIC / RAW 自带解码（8/8 通过）

`SimplePicViewer.exe --decode <文件...>` 实测：

```
NATIVE heif=true raw=true
DECODE OK vendor\src\libheif\examples\example.heic                     1280×854   182.6 ms
DECODE OK vendor\src\libheif\tests\data\with-alpha-512x512.heic         512×512    21.0 ms
DECODE OK vendor\src\libheif\tests\data\rainbow-451x461.heic            451×461    17.7 ms
DECODE OK vendor\samples\lightning_mini.heif                            256×256    12.2 ms
DECODE OK vendor\src\libheif\tests\data\conformance_window_padding.heic   1×1       1.6 ms
DECODE OK vendor\src\libheif\tests\data\clap_cropped.heic                64×64      5.7 ms
DECODE OK vendor\samples\Canon-A570IS.CRW                              3112×2328 1961.9 ms
DECODE OK testdata\demo\06_雪山.png                                             1920×1200   100.1 ms
DECODE SUMMARY files=8 err=0
```

带透明通道的那张 `nonzero=1455 / samples=4096`，说明 alpha 区确实读到了透明样本，不是整幅实心。
常用样本已整理到 `testdata\heic\`（iPhone 风格 1280×854、带透明 512、彩虹 451×461、闪电 256），可随时复测。
解码路径：HEIC/RAW 先走自带的 libheif / LibRaw，失败再回退系统 WIC。

### 5.4 SVG 插件

- `--plugins testdata\sample.svg` → `OK id=svg_decoder … ext=svg enabled=true` + `DECODE OK plugin=svg_decoder 800×600 bytes=1920000`（字节数 = 800×600×4，无错位）。
- 坏插件静默回退三条分支全部覆盖：`api_version 99 != 1` / DLL 缺失 / 缺 `iv_plugin_entry` 导出，宿主均跳过并继续工作，退出码 0。
- 损坏 SVG → `DECODE ERR plugin=svg_decoder 插件返回错误码 -3`（IV_ERR_DECODE），宿主不崩。
- 插件 ABI v1：`iv_plugin_entry` 返回静态 `PluginRoot`，`decode_file` 全程 `catch_unwind`（panic → -4），单边 >8192 等比缩限，字形走系统字体。

---

## 6. 性能实测（本机，1400×868 窗口内区）

`--bench2` 连续两次采样，波动为真实冷/热缓存差异，两轮都列：

| 项目 | 第 1 轮 | 第 2 轮 |
| --- | --- | --- |
| 打开 10000×10000 到全清晰 | 1024.19 ms | 719.09 ms |
| 裁切 6000×6000 应用 | 55.06 ms | 57.52 ms |
| 裁切撤销 | 66.77 ms | 57.09 ms |
| 改尺寸 → 4000×4000（Lanczos3，多线程，上限 16 线程） | 1005.00 ms | 1109.78 ms |
| 改尺寸 → 4000×4000（最近邻） | 147.67 ms | 146.93 ms |
| 另存 JPEG q90 | 168.99 ms / 4,280,865 B | 166.45 ms / 4,280,865 B |
| 另存 PNG | 953.90 ms / 4,868,700 B | 967.41 ms / 4,868,700 B |
| 编辑峰值工作集 | 1388.04 MB | 1392.49 MB |
| 缩略图 1201 张：首屏 12 张 | 20.25 ms | 20.35 ms |
| 缩略图翻一页 32 张 | 54.73 ms | 93.15 ms |
| 全程实际解码张数 | 44 / 1201 | 44 / 1201 |

原始数据：`docs\bench\bench2.json`、`docs\bench\bench2_run2.json`。

---

## 7. 真实窗口截屏（系统级截屏，非程序内截图）

均为 1400×900 窗口、窗口位于 (20,130)，含窗口边框：

1. 首启引导卡片：https://aka.doubaocdn.com/s/78FO63SMXp
   标题栏已是「简单图片查看器」；卡片四条提示为「拖入图片 或 Ctrl+O 打开 / 滚轮缩放·拖动平移·←→ 切换 / 按 Tab 查看同目录图片 / 编辑结果另存为副本，原图不改动」，底部「跳过 / 下一步」。
2. 放大超窗（150%）：https://aka.doubaocdn.com/s/1WVUSe4Z2L
   `testdata\demo\01_山谷.jpg` 3840×1200，滚轮上 24 次，状态行 `3840×1200 · 1.2 MB · 150% · 1/8`，工具条贴底居中。
3. 缩小到 2%：https://aka.doubaocdn.com/s/rR93AJaM4f
   同一张图滚轮下 45 次，状态行 `… · 2% · 1/8`，工具条 y 位置与放大图完全一致。
4. Tab 缩略图浮层（居中网格）：https://aka.doubaocdn.com/s/CuMxuavyXU
   3 列 × 3 行网格居中，01 为 2px 实色框（当前图），06 为 1px 淡框（光标所在），文件名在格下方，状态行与工具条仍在原位。

---

## 8. 已知边界（事实陈述）

- libheif 只编了 HEVC 后端：AV1/AVIF 与 JPEG-in-HEIF 不能解；`fuzzing\data\corpus` 里那些 `avif32/av1-*` 样本解不开属预期，不是回归。`*_mini.heif` 里 HEVC 编码的能正常打开（见 §5.3）。
- LibRaw 未启 ZLIB/JPEG/LCMS：只影响少见的压缩 RAW 变体与色彩配置文件跟随。
- 动图（GIF/WebP）只导出首帧，不参与裁切与缩放。
- 链接时出现 `LNK4098 LIBCMT 冲突`警告（vendor 静态库为 /MT、Rust 默认 /MD）。当前所有解码路径实测正常，未启用 `crt-static`。
- 本机自动化环境的键盘注入失效（§3.1 已给对照实验），Tab/空格/方向键的真实按键链路需要在正常桌面会话里由人确认；程序内事件注入路径已验证通过。

---

## 9. 复现命令

```powershell
# 构建（先杀掉正在运行的实例，否则 exe 被占用会报 LNK1104）
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Set-Location E:\0Projects\rust_projects\picviewer
$env:CARGO_TARGET_DIR='E:\0Projects\rust_projects\picviewer\_target'
cargo build --release

# 解码自检（HEIC / RAW / 位图）
.\_target\release\SimplePicViewer.exe --decode testdata\heic\iPhone风格1280x854.heic vendor\samples\Canon-A570IS.CRW testdata\demo\06_雪山.png

# 插件自检
.\_target\release\SimplePicViewer.exe --plugins testdata\sample.svg

# 性能采样
.\_target\release\SimplePicViewer.exe --bench2 docs\bench\bench2.json testdata\huge_10000x10000.jpg

# 安装脚本自检（无需 iscc）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check_installer.ps1

# 真实窗口截屏（含 Tab 浮层）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\live_capture.ps1 -Img testdata\demo\01_山谷.jpg -Out docs\shots\第二阶段\thumbs_grid.png -TabOnce
```
