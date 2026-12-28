# 简单图片查看器 · 第五阶段报告（全屏图标 / 写盘修复 / 缩放重绘 / 左右键切图 / 设置页重设计）

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650·DX12 / 1920×1080 屏幕，系统应用主题为浅色）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`cargo build --release`（lto=fat / codegen-units=1 / strip，3m57s）
基线提交：`195fa2d`
采集日期：2026-12-28
验证用构建：`dist\SimplePicViewer.exe`（与 `_target\release\SimplePicViewer.exe` 同一文件），全部截图由该 exe 真实窗口驱动（`scripts\live_menu.ps1` / `scripts\key_capture.ps1`，Win32 鼠标键盘事件 + `CopyFromScreen`；独立解码用 Pillow 13.0.0）。

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 13,126,144 字节（≈12.52 MiB） |
| SHA-256 | `7F4BDDE8E4F90A32FE5DF8431358B219CDDF5B2B6F01F4FE293A1C7766A6DFC7` |
| 公网下载 | https://aka.doubaocdn.com/s/3w6P2y2Ble |

`dist\` 目录结构不变：`SimplePicViewer.exe`、`使用说明.txt`（已同步当前界面与快捷键）、`plugins\svg_decoder\`。

---

## 2. 5 条需求对照

| # | 需求 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| ① | 全屏图标改成识别度高的进入/退出全屏箭头，16px 清晰，与齿轮/最小化/最大化/关闭统一对齐 | 已完成并实测 | `final_icons_zoom.png`（4× 放大：普通态四角向外箭头 / 全屏态高亮蓝四角向内箭头，线宽 1.5 与齿轮同档）；`final_01b_view_hover.png`（悬停提示「全屏」）；`final_02_fullscreen.png`（全屏态） |
| ② | 裁切/改尺寸/另存为写盘花屏（竖条纹）定位并修复，PNG/JPG/WebP 独立解码 round-trip | 已修复并逐像素核对 | 3.1 根因与修复；`final_roundtrip_proof.png`（6 面板读回）；`scripts\roundtrip_verify.py` 全部 PASS；`final_11_roundtrip_crop_open.png`、`final_12_roundtrip_resize_open.png`（程序重新打开写出的文件） |
| ③ | 打开图片后拖动/缩放窗口比空态卡，优化重绘策略 | 已优化并实测 | 3.3：缩放节流 + 瓦片收取预算 + 定时唤醒；关节流对照 p50 帧间隔 53–60 ms → 打开 11–16 ms，与空态持平 |
| ④ | ←/→ 循环切上一张/下一张（首↔尾），底部/右键保留上一张下一张 | 已完成并实测 | `final_10_nav_keys.png`（01 →← 25 →→ 01 →→ 02）；另测 PageUp/PageDown/Home/End、底部「上一张/下一张」点击（01 点下一张→02；01 点上一张→25） |
| ⑤ | 设置页完全重设计（自绘滑块/开关/复选框、分组卡片、字号层级、导航选中态，深浅主题都精致） | 已完成并实测 | `final_03`（浅·常规）、`final_04`（浅·外观）、`final_05`（浅·文件关联）、`final_06`（浅·快捷键）、`final_07`（浅·插件）、`final_08`（深·常规）、`final_09`（深·外观） |

---

## 3. 缺陷根因与修复

### 3.1 Bug②：写盘花屏（竖条纹 / 花屏）

- 现象：程序内显示正常，另存/裁切/改尺寸写出的文件打开后整片竖向条纹。
- 根因：`IWICBitmapFrameEncode::SetPixelFormat` 会把调用方请求的像素格式改写成编码器实际支持的最接近格式（JPG→24bppBGR，PNG/BMP/TIF→32bppBGRA，GIF→8bppIndexed）。旧代码忽略该返回值，把 BGRA32（4 字节/像素）缓冲区按 24bppBGR（3 字节/像素）喂给 `WritePixels`，每行从第 `w*4` 字节处取样、却按 `w*3` 解释行跨度，画面整行错位 → 竖条纹。另外本机 WIC 没有 ICO / WebP 编码器（`0x88982F50`）。
- 修复（`src/encode.rs` 重写）：
  - `write_image` 按扩展名分发；JPG/PNG/BMP/TIF 走 WIC：读回 `SetPixelFormat` 后的真实格式，32bppBGRA 整幅写，24bppBGR 拆成 `write_bgr24`（每 64 行转 3 字节/像素，行跨度 `(w*3+3)&!3` 4 字节对齐）；
  - GIF：`8bppIndexed` + `FormatConverter`（MedianCut）转换 → `CopyPalette` → `SetPalette` → `WriteSource`（不能直接写 32bppBGRA）；
  - ICO：自封容器（`ICONDIR` 6 字节 + `ICONDIRENTRY` 16 字节 + PNG 载荷）；>256px 用 Lanczos3 等比缩到 ≤256；PNG 载荷走 WIC 内存流编码再按 PNG 块结构截到 IEND 真实长度（去掉尾部零填充，801 B 对 93,698 B）；
  - WebP：`image-webp 0.2.5`，`q<100` 有损 / `q==100` 无损，按 alpha 扫描选 RGBA8 或 RGB8；
  - `wic_factory()` 内 `CoInitializeEx(COINIT_MULTITHREADED)`；`edit::estimate_bytes` 加 WebP 分支。
  - 另存为弹窗：仅 JPG / TIF / WEBP 显示质量滑块（30–100，WebP 附「100 为无损压缩，其余为有损」说明），非有损格式显示「该格式为无损或索引色存储，无需设置质量」；JPG 才显示保留 EXIF / 保留 ICC 复选框；底部按钮行按内容高度排布（不再残留大片空白）。
- 验证 A（exe 界面真实流程，`scripts\roundtrip_verify.py`，Pillow 独立读回）：

| 流程 | 输出 | 读回尺寸 | MAE | p99 | max | 结论 |
| --- | --- | --- | --- | --- | --- | --- |
| 另存为 PNG | `src_1200x800_copy_2.png` | 1200×800 RGBA | 0.000 | 0 | 0 | 逐像素一致 |
| 另存为 JPG q90 | `src_1200x800_copy.jpg` | 1200×800 RGB | 0.639 | 8 | 65 | 正常 |
| 另存为 WebP q90 | `src_1200x800_copy_2.webp` | 1200×800 RGB | 1.235 | 10 | 75 | 正常 |
| 裁切（默认 8% 内缩：x=96,y=64,1008×672）→ PNG | `src_1200x800_copy_2_2.png` | 1008×672 RGBA | 0.000 | 0 | 0 | 与源图对应区域逐像素一致 |
| 裁切 → JPG q90 | `src_1200x800_copy_2.jpg` | 1008×672 RGB | 0.739 | 10 | 65 | 正常 |
| 改尺寸 36%（432×288，Lanczos3）→ PNG | `src_1200x800_copy_3.png` | 432×288 RGBA | 0.455 | 1 | 6 | 与 Pillow Lanczos 一致（两套滤波器实现差异内） |
| 改尺寸 36% → WebP q90 | `src_1200x800_copy_3.webp` | 432×288 RGBA | 1.844 | 18 | 68 | 正常 |
| 透明 PNG 裁切 → PNG（`testdata\alpha\透明圆环.png` RGBA，806×538） | `透明圆环_copy.png` | 806×538 RGBA | 0.000 | 0 | 0 | 含 alpha 通道逐像素一致 |

  - 条纹/stride 专项检查：三份全尺寸读回图的水平相邻像素平均差 0.40 / 0.62 / 0.55，与源图 0.40 同量级（stride 错位会放大到几十）。
  - 视觉：`final_roundtrip_proof.png`（原图 + 5 种读回并排）；`final_11_roundtrip_crop_open.png`（程序打开裁切输出 1008×672）、`final_12_roundtrip_resize_open.png`（程序打开改尺寸输出 432×288）。
- 验证 B（Rust 单测 `encode::tests::roundtrip_all_formats`，全部通过）：

```
RT jpg  bytes=4575    mae=18.464 max=214 max_alpha=95
RT png  bytes=779     mae=0.000  max=0   max_alpha=0
RT bmp  bytes=27122   mae=0.000  max=0   max_alpha=95
RT tif  bytes=5298    mae=0.000  max=0   max_alpha=0
RT gif  bytes=3459    mae=6.170  max=35  max_alpha=95
RT ico  bytes=801     mae=0.000  max=0   max_alpha=0
RT webp bytes=1482    mae=0.000  max=0   max_alpha=0
RT smooth jpg-q92 bytes=1957 mae=1.894 max=98
RT smooth webp-q90 bytes=2046 mae=6.789 max=230
RT smooth gif bytes=3107 mae=9.672 max=39
test result: ok. 1 passed; 0 failed
```

### 3.2 问题①：全屏图标重绘

- `paint_fullscreen_icon` 重写为四支对角箭头：箭尖半径 5.6、箭尾 1.5、箭头翼 3.3，线宽 1.5（与齿轮同一档）；进入全屏箭尖朝四角向外，全屏中箭尖朝中心向内（退出全屏）；全屏态图标用强调色；悬停底为统一 28×28 圆角按钮。
- 几何核对（`final_icons_zoom.png`）：齿轮 / 全屏 / 最小化 / 最大化 / 关闭 5 个图标中心同高、视觉重量一致。
- 附带修复：切换全屏后画布尺寸变化时重新按新画布「适应窗口」居中（旧代码沿用旧偏移，全屏下图片偏左、未随画布重新适配）。`final_02_fullscreen.png`：1920×1080 下图片 100% 居中，标题栏全屏按钮高亮蓝、四角向内。

### 3.3 问题③：打开图片后拖动/缩放窗口卡顿

- 定位（机制层）：
  1. 窗口尺寸变化后每一帧 `build_frame` 重新计算可见瓦片、`worker.request` 重新派发，瓦片线程被连续取消/重算；
  2. `pump_tiles` 每帧最多收 4 块瓦片，每块都要 BGRA 格式转换（1 MB）+ `queue.write_texture` 建纹理 + 进 LRU 池，集中在一帧就拉长帧时间；
  3. 瓦片线程有在途任务时 `ctx.request_repaint()` 满帧率空转；缩放期间画布与 `pump_tiles` 同时请求重绘。
- 修复（`src/app.rs`）：
  - 跟踪 `ctx.screen_rect().size()` 变化置 `resize_t`；`resizing()` = 距上次尺寸变化 < 160 ms（`PICVIEWER_RESIZE_DEBOUNCE_MS` 可覆盖，0 = 关闭节流）；窗口尺寸变化后 160 ms 内的拖动/缩放帧：画布不派发新瓦片请求、`pump_tiles` 每帧只收 1 块（平时 4 块），有在途瓦片时用 `request_repaint_after(12 ms / 4 ms)` 代替 `request_repaint()`，节流结束后再补齐缺失瓦片；
  - `PICVIEWER_FRAME_LOG=1` 时每 60 帧向 `%TEMP%\simplepicviewer.log` 写一行 `FRAMES n avg p50 p95 max win tiles inflight`（排查用）。
- 实测（`scripts\resize_bench.ps1`：真实 `SetWindowPos` 让窗口在 1180×770 ↔ 1480×940 之间以 20 ms 步进振荡 160 步 ≈ 11 s；`-DebounceMs 0` 关闭节流 = 等价旧逻辑；稳态 5 个 60 帧采样块）：

| 场景 | 节流 | 稳态 avg (ms) | 稳态 p50 (ms) | 稳态 p95 (ms) | 帧数（11 s 内） | 进程 CPU |
| --- | --- | --- | --- | --- | --- | --- |
| 空态（无图片） | 默认 | 30.4–36.0 | 7.1–18.8 | 77.1–89.8 | ≈360 | 6.31 s |
| 打开 1200×800 | 开（160 ms） | 28.1–31.0 | 7.7–16.4 | 75.3–79.1 | ≈360 | 5.69 s |
| 打开 1200×800 | 关（旧逻辑） | 34.0–35.0 | 53.4–57.4 | 77.0–84.0 | ≈300 | 5.20 s |
| 打开 6000×4000 | 开（160 ms） | 29.3–30.9 | 8.3–16.0 | 75.8–78.7 | ≈360 | 5.64 s |
| 打开 6000×4000 | 关（旧逻辑） | 33.5–35.6 | 55.7–59.9 | 72.7–86.3 | ≈300 | 5.53 s |

  - 结论：打开图片后（节流开）稳态帧间隔 avg / p50 / p95 与空态同一水平，不再「打开图片就变卡」；关闭节流（旧逻辑）时帧间隔中位数退化到 53–60 ms（约 17 fps 的成团重绘），且多出 1 MB/块 的纹理重建尖峰。第一块 60 帧采样含启动/首次适配的 1.2–1.8 s 首帧尖峰，不计入稳态。

### 3.4 问题④：←/→ 循环切图

- 底部工具条扩为 10 项：`上一张 ｜ 适应窗口、1:1、旋转、翻转、裁切、改尺寸、另存为、幻灯片 ｜ 下一张`，两端各一条 1 px 竖分隔线；单图目录时两端置灰（`can_step = files.len() > 1`）。
- 上一张 / 下一张在**当前目录内循环**：`(index + delta).rem_euclid(n)`，首张往前 = 末张，末张往后 = 首张；`←` / `→`、`PageUp` / `PageDown` 等效；`Home` / `End` 跳首张 / 末张；`arrow_nav_allowed()` 在设置/改尺寸/另存为/首次引导/删除确认/右键菜单/文本输入/画廊打开时不触发切图。
- 顺带补齐：`Ctrl+C` 复制当前图到剪贴板、`Delete` 删除当前图（二次确认）。
- 验证（`testdata\gallery`，14 张）：01 —`←`→ 25（14/14）—`→`→ 01（1/14）—`→`→ 02（2/14）；End → 25、Home → 01、PageDown → 02；底部点「下一张」→ 02、点「上一张」→ 25。`final_10_nav_keys.png`。

### 3.5 问题⑤：设置页完全重设计

- 弹窗：宽 `min(屏宽×0.78, 820)`、高 `min(屏高×0.72, 600)`，`bg` 底 + 1 px `border` + 圆角 14 + 统一阴影 + 遮罩；页头 52 px（应用图标 20 + 「设置」16 加粗 + 关闭按钮 28×28）；主体 = 左侧 172 px 导航 + 1 px 竖线 + 右侧内容（左右 22 px 内边距、可滚动）；页脚 56 px（左「修改立即生效并自动保存」，右「恢复默认」+「完成」）。
- 左侧导航 5 项（常规 / 文件关联 / 外观 / 插件 / 快捷键）：每项 16 px 手绘图标 + 13 px 文字；选中项 = `accent_soft` 底 + 左侧 3 px 强调条 + `accent_text`；悬停 = `hover` 底。
- 右侧：小节标题（11 px `text_dim`）+ 分组卡片（`card` 底 + 1 px `card_border` + 圆角 10 + 内边距 16×10），组内整宽 1 px 分隔线。
- 自绘控件（全部走 Theme token，两套主题共用；设置页不再使用 `egui::Slider` / `Checkbox`）：
  - 滑块行：标题 13 px + 右侧 `accent_text` 数值；4 px 轨道 + `accent` 填充 + 圆形滑块（r=7，悬停/拖动 r=8 + 22% 光晕，白底 + 2 px 强调描边），按 `step` 吸附，点击轨道任意位置取值；
  - 开关行：标题 + 11 px 说明，右侧 40×22 胶囊开关（开 `accent_fill` + 白色旋钮靠右，关 `control` 底 + 描边），整行可点；
  - 方形复选框（三态）：16×16 圆角 4，开 = `accent_fill` + 白色对勾，半选 = `accent_soft` + `accent` 描边 + 横线，关 = `card` 底 + 1.5 px `control` 描边；
  - 分段选择器（主题三选一）：圆角 9 槽 + `accent_fill` 选中段；
  - 快捷键行：键帽（圆角 5、`hover` 底 + 边框、等宽 11 px）+ 右侧说明列 x=172；
  - 外观页用当前主题 token 画迷你窗口预览（标题栏 / 画布 / 图片占位 / 浮动工具条）。
- 各页内容：常规（瓦片纹理池上限 128–2048 MB step16、单图解码上限 32–800 MP step8、开关「打开时自动适应窗口」并真正生效：关 = 以 100% 居中打开、设置文件路径）；文件关联（首行三态全选 + 已选 n/总、每个格式组 + 当前默认程序、说明卡片、下方主/次按钮）；外观（分段器 + 说明 + 预览）；插件（已加载插件开关行、已跳过卡片）；快捷键（查看与切换 / 文件与编辑两张卡片）。
- 主题新增 4 个 token（`src/theme.rs`，深浅各一套）：`card`（深 `#25282D` / 浅 `#FFFFFF`）、`card_border`（深 `#343840` / 浅 `#E1E5EA`）、`knob`（`#FFFFFF`）、`accent_soft`（深 `#273852` / 浅 `#E3EFFF`）。
- 修改尺寸弹窗的「锁定宽高比」「按百分比」也换成自绘复选框 + 滑块（百分比与宽高联动；`DragValue` 宽高输入保留）。
- 对比度：`scripts\contrast_audit.py` 全部 OK（最低 4.61）；新增 token 组合：`accent_text/accent_soft` 深 5.07 / 浅 5.54，`text/card` 深 12.27 / 浅 16.88，`text_dim/card` 深 5.61 / 浅 6.15，白 knobs on `accent_fill` 5.09。
- 验证：`final_03`–`final_09`（浅色 5 页 + 深色常规/外观）；切换深色→浅色→跟随系统均即时生效并写回 `settings.json`（`theme_str`: system→dark→system）。

---

## 4. 截图索引（`docs\shots\第五阶段\`）

| 文件 | 内容 |
| --- | --- |
| `final_01_view.png` | 浅色看图（1400×900）：新标题栏图标、10 项底部工具条（含上一张/下一张与竖分隔线） |
| `final_01b_view_hover.png` | 鼠标悬停全屏按钮：悬停底 + 提示「全屏」 |
| `final_02_fullscreen.png` | 全屏态（1920×1080）：全屏按钮高亮蓝、四角向内箭头（退出全屏），图片按全屏画布重新适应并居中（100%） |
| `final_icons_zoom.png` | 标题栏 5 个图标 4× 放大对比：普通态（进全屏）/ 全屏态（退全屏） |
| `final_03_settings_light.png` | 设置·常规（浅色）：卡片 + 自绘滑块 + 开关 + 导航选中态 |
| `final_04_settings_light_look.png` | 设置·外观（浅色）：分段选择器 + 迷你窗口预览 |
| `final_05_settings_light_assoc.png` | 设置·文件关联（浅色）：三态全选 + 格式卡片 + 说明卡片 |
| `final_06_settings_light_keys.png` | 设置·快捷键（浅色）：键帽 + 说明列 |
| `final_07_settings_light_plugin.png` | 设置·插件（浅色） |
| `final_08_settings_dark.png` | 设置·常规（深色） |
| `final_09_settings_dark_look.png` | 设置·外观（深色）+ 深色预览 |
| `final_10_nav_keys.png` | ← / → 循环切图标题栏对照（01 → 25 → 01 → 02） |
| `final_11_roundtrip_crop_open.png` | 程序重新打开裁切输出 `src_1200x800_copy_2_2.png`（1008×672，无条纹） |
| `final_12_roundtrip_resize_open.png` | 程序重新打开改尺寸输出 `src_1200x800_copy_3.png`（432×288） |
| `final_roundtrip_proof.png` | 写盘 round-trip 拼图：原图 / 另存 PNG / 另存 JPG / 另存 WebP / 裁切 PNG / 改尺寸 PNG（全部 Pillow 独立解码读回） |
| `u1_fullscreen_icon.png`、`u2_crop_bug.png`、`u2_zoom*.png`、`u3_settings.png` | 用户反馈原图（留档） |

---

## 5. 相关脚本

- `scripts\live_menu.ps1`：真实窗口鼠标步骤 + `CopyFromScreen` 截屏（未改）。
- `scripts\key_capture.ps1`：给已运行实例发键并截屏；新增 `pageup / pagedown / home / end / del`，支持逗号连发（`-Send left,left`）。
- `scripts\roundtrip_verify.py`：Pillow 独立读回 `testdata\roundtrip` 下 exe 界面写出的文件并逐像素/容差比对 + 条纹/stride 专项检查。
- `scripts\resize_bench.ps1`：窗口缩放帧间隔实测（`SetWindowPos` 振荡 + `PICVIEWER_FRAME_LOG=1` + 进程 CPU）。
- `scripts\make_phase5_proof.py`：生成 `final_roundtrip_proof.png` 与 `final_icons_zoom.png`。

---

## 6. 已知边界

- WebP 默认 q=90 为有损（q=100 无损逐像素一致）；ICO 超过 256 px 自动等比缩到 256、仅单帧；GIF 为 256 色索引输出、仅首帧。
- 修改尺寸弹窗的宽/高数值框仍为 egui `DragValue`；设置页文件关联/快捷键两页内容较长，需要滚轮滚动查看下半部分。
- 「幻灯片」按钮保持禁用。
- 窗口缩放节流默认 160 ms（环境变量 `PICVIEWER_RESIZE_DEBOUNCE_MS` 可调，0 关闭）；节流期间只重绘窗口不补新瓦片，松手后 160 ms 内补齐清晰度。