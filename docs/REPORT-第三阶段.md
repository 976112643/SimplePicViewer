# 简单图片查看器 · 第三阶段报告（主题体系 / 边界线 / 棋盘格 / 右键菜单 / 应用图标）

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650·DX12 / 1920×1080 屏幕，系统应用主题为浅色）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`--release`（lto=fat / codegen-units=1 / strip）
采集日期：2026-12-27

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 13,043,200 字节（≈12.44 MiB） |
| SHA-256 | `749AC73D5CEE37E672F304CB015908744B923E9924046E69FA17B9245EC280D5` |
| 公网下载 | https://aka.doubaocdn.com/s/GgZfi9CCfA |
| 下载校验 | 回传 13,043,200 字节，SHA-256 与本地逐位一致 |

`dist\` 目录结构不变（`SimplePicViewer.exe` / `使用说明.txt` / `plugins\svg_decoder\`）。
单文件 exe，含资源图标；HEIC/RAW 解码仍为静态链接；MSVC 静态 CRT。

---

## 2. 本轮五项需求

| # | 需求 | 状态 |
| --- | --- | --- |
| 1 | 浅色模式补全 + 「跟随系统 / 深色 / 浅色」+ 读 Windows 应用主题 + 即时生效持久化 | 已完成并实测 |
| 2 | 图片四周 1px 边界线 + 极轻外描边 | 已完成并实测 |
| 3 | 透明图透明区 16px 屏幕像素棋盘格 | 已完成并实测（PNG / WebP / GIF / 带 alpha 的 HEIC） |
| 4 | 查看图片时右键画布弹菜单（8 组 16 项） | 已完成并逐项实测 |
| 5 | 应用图标接入（exe 资源 / 窗口·任务栏 / 标题栏 / 设置·引导卡片 / 安装脚本） | 已完成并实测 |

---

## 3. 实现要点

### 3.1 主题体系（`src/theme.rs`、`src/system.rs`、`src/app.rs`）

- `ThemeMode = { System, Dark, Light }`，`settings.json` 的 `theme_str` 取值 `system` / `dark` / `light`，默认 `dark`。
- 跟随系统：`system::apps_use_light_theme()` 读 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme`（1 → 浅色，其余 → 深色）；运行中每 1.5s 复查，系统切换后界面即时跟随；设置页状态行显示「跟随 Windows 的应用主题；当前生效：浅色/深色。」
- 设置 → 外观三个按钮「跟随系统 / 深色 / 浅色」：点击立即重设主题、应用样式、写盘并重绘（实测浅→深、跟随系统→浅色均即时生效，重启后保持）。
- 两套主题全部颜色走 token，控件按主题分别定义：`accent_fill` #2A6BD1（主按钮底，白字 5.09）、`on_accent` 白、`accent_text`（深 #66ADFF / 浅 #175CB8）、`danger_text`（深 #FFA8A0 / 浅 #C42B1C）、`control`（深 #30343A / 浅 #C4C9D1，滑块轨道与复选框底）、`scrim` / `scrim_strong` / `crop_scrim` / `scrim_text`、`img_line`（深 #4A4F58 / 浅 #A4ACB7）、`img_halo`（深 黑 α150 / 浅 黑 α30）、`checker_a/b`（深 #2A2C31·#33363C / 浅 #FFFFFF·#E9EBEE）、`crop_guide`、`handle_fill/handle_stroke`。浅色 `text_dim` #5E656E、`border` #D0D5DB。
- egui 0.29 的亮/暗样式槽问题：`ctx.set_visuals(v)` 会按系统主题选槽，Windows 亮主题下 egui 自带控件仍取默认浅色视觉；改为 `ctx.set_theme(ThemePreference::Dark)` 后把同一份 `style` 同时写入 `set_style_of(Theme::Dark, …)` 与 `set_style(…)`，亮/暗两套窗口外观完全由本程序 token 决定。`RichText::strong()` 取 `widgets.active.fg_stroke.color`，保持为 `text` 色，避免浅色下小标题变白。
- 滑块统一 `.trailing_fill(true)`（填充用强调蓝），复选框勾选/悬停用主题色。
- 对比度复核：`scripts\contrast_audit.py` 计算两套主题全部文字/底色组合，**最差 4.61**（深色 `text_dim` on hover），全部 ≥ 4.5（`on_accent` on `accent_fill` 5.09、`scrim_text` 在裁切遮罩底 深 7.56 / 浅 5.49、`danger_text` on hover 深 4.88 / 浅 4.88+）。

### 3.2 图片边界线（`app.rs` `paint_image_border`）

- 画在图片之上：贴图片外侧 1 物理像素 `img_line`（深 #4A4F58 亮于深色画布 / 浅 #A4ACB7 深于浅色画布），再往外 1 物理像素 `img_halo` 极轻外描边（深 黑 59% / 浅 黑 12%）。
- 边吸附物理像素；某条边超出画布时不画，只露出画布内可见的边（放大到超出窗口时左右/上边自然隐藏）。
- 实测像素（1:1，深色）：线 (74,79,88)、晕 (8,9,10)；浅色：线 (164,172,183)、晕 (206,207,210)。

### 3.3 透明棋盘格（`app.rs` `paint_checker`、`tiler.rs` `has_transparency`）

- `Doc.has_alpha` 在安装文档时扫描 `chunks_exact(4).any(|p| p[3] != 255)`；仅含透明像素的图才铺棋盘格，不透明图不铺。
- 格大小恒为 **16 物理像素**，锚定图片左上角（`round(disp.min * ppp)` 起点 + 整型 `div_euclid(16)` 交替），缩放平移时只跟着图片走、格子大小不变；铺在图片之下、画布裁剪区之内（`Mesh::add_colored_rect` 一次提交）。
- 实测：深色 PNG 棋盘格 16px 交替；浅色 PNG 起点 x=204 → 204/220/236…；缩放 120% 时格子仍 16px，格点随图片左边界移动（x=105 起 105/121/137…）。

### 3.4 右键菜单（`app.rs` `ctx_menu_ui` / `run_ctx_act`）

自绘浮层（`Area` Foreground 层、`constrain(true)` 自动约束在窗口内），宽 216、项高 28、组间 1px 分隔线，8 组 16 项：

| 分组 | 项 | 行为 |
| --- | --- | --- |
| 切图 | 上一张 / 下一张 | 单图时置灰；多图按目录切图 |
| 缩放 | 适应窗口 / 实际大小（100%） | `Camera::fit` / `zoom_to(1.0)` |
| 变换 | 向左旋转 / 向右旋转 / 水平翻转 / 垂直翻转 | 进撤销栈的编辑操作 |
| 编辑 | 裁切… / 调整大小… / 另存为… | 进入裁切 / 打开改尺寸对话框 / 先备好基准图再开另存为 |
| 剪贴板 | 复制图片 | 以 DIB（BITMAPINFOHEADER 40 字节 + 24bpp BI_RGB）写剪贴板，透明合成白底；有未应用编辑时取基准像素 |
| 文件 | 复制文件路径 / 在资源管理器中显示 | `copy_text`；`explorer.exe /select,"<路径>"` |
| 危险 | 删除到回收站 | 警示色；弹二次确认卡片，确认后 `SHFileOperationW`（FO_DELETE，ALLOWUNDO→回收站）；成功后自动切到同目录下一张 |
| 窗口 | 全屏 / 退出全屏 | 随状态切换文案，`ViewportCommand::Fullscreen` |

- 打开：画布上 `secondary_clicked()` 且处于看图状态（无裁切/设置/对话框/引导/确认卡片/缩略图浮层）；右键另一处直接重定位。
- 关闭：Esc、点击菜单外任意位置、点击菜单项执行后。
- 菜单开着时在菜单外按下左键并拖动：菜单关闭且图片照常平移。

### 3.5 应用图标

| 位置 | 做法 |
| --- | --- |
| 源资产 | `assets\icon.ico`（16/20/24/32/40/48/64/128/256 共 9 档 32bpp，256 为 PNG 压缩项）、`icon_1024_trim.png`（1024 透明底，四周留 3%）、`icon_1024.png`、`icon_preview.png`、`make_icon.py` |
| 多档位图 | `make_icon.py` 末尾导出 `icon_{16,20,24,32,48,256}.rgba`（Pillow LANCZOS 同源缩放，原始 RGBA 字节） |
| exe 资源图标 | `build.rs` 生成 `app_icon.rc`（`1 ICON "…assets\icon.ico"`）→ Windows SDK `rc.exe` 编译 → `cargo:rustc-link-arg-bins`；`ExtractAssociatedIcon` 读出 32×32 蓝底白山峰+太阳 |
| 窗口 / 任务栏 / Alt+Tab | `ViewportBuilder::with_icon(IconData{rgba: icon_256.rgba, 256, 256})` |
| 标题栏左上角 16px | 用内嵌 16/20/24/32/48 贴图按窗口缩放挑最接近一档绘制（不把大图缩糊），36pt 以上用 48 档 |
| 设置页标题、引导卡片 | 设置页标题行 16px 贴图；引导卡片标题 32px（取 32 档） |
| 安装脚本 | `SetupIconFile=..\assets\icon.ico`；`UninstallDisplayIcon={app}\icon.ico`；`[Files]` 增 `assets\icon.ico → {app}`；`[Icons]` 开始菜单/桌面快捷方式 `IconFilename: {app}\icon.ico`；`check_installer.ps1` PASS 44 / SKIP 0 / FAIL 0 |

---

## 4. 实测记录（真实窗口系统截屏，`scripts\live_menu.ps1`，非 `--shot`）

窗口 1400×900 置于 (20,130)，`Settings` 现状 `theme_str=dark, first_run_done=true`。

### 4.1 主题

| 项 | 结果 |
| --- | --- |
| 浅色整页 | 标题栏白底、画布 #E9EBEE、工具条白底、状态行深灰字（截屏 t2） |
| 切换 深→浅、浅→深 | 即时生效，无需重启；`settings.json` 的 `theme_str` 随按钮改写 |
| 跟随系统 | `theme_str=system`：`AppsUseLightTheme=0` → 整窗深色（标题栏底 (27,29,33)、画布 (20,22,25)，t41）；改回 1 → 整窗浅色（标题栏底 (246,247,249)、画布 (233,235,238)，t42）；设置页状态行显示「跟随 Windows 的应用主题；当前生效：深色/浅色。」 |
| 浅色下各页 | 设置-常规 / 外观 / 文件关联 / 插件 / 快捷键、改尺寸、另存为、裁切、缩略图浮层、右键菜单、删除确认均按浅色 token 渲染，字符均可读 |
| 对比度审计 | `scripts\contrast_audit.py`：worst 4.61，全部 ≥ 4.5 |

### 4.2 边界线 & 棋盘格

| 项 | 结果 |
| --- | --- |
| 深色 PNG 透明环 | 16px 棋盘格 + 四边 1px 边界线 + 外描边（t1） |
| 浅色 PNG 透明环 | 棋盘格 #FFFFFF/#E9EBEE，格点锚定图片左上（t10） |
| 放大 120% | 格子仍 16px，格点随图片平移；图片超窗时仅露可见边（t18） |
| WebP（lossless） | 透明区棋盘格正常（t16） |
| GIF（调色板透明） | 透明区棋盘格正常（t15） |
| HEIC（自带 libheif，with-alpha 512） | 透明区棋盘格正常（t17） |
| 不透明 JPEG | 不铺棋盘格，仅边界线 |
| 解码自检 | `--decode testdata\alpha\*` 5/5 OK（png 11.0ms / gif 8.6ms / webp 93.6ms / heic 21.0ms / jpg 4.4ms） |

### 4.3 右键菜单

| 操作 | 结果 |
| --- | --- |
| 打开菜单 | 浅色（t11）/ 深色（t14）16 项完整、分组分隔线、当前图 1/8 时上一张/下一张可用、删除项警示色 |
| 上一张 / 下一张 | 透明圆环.png (4/5) → 下一张 = 透明圆环.webp (5/5)；→ 上一张 = 透明圆环.gif (3/5) |
| 适应窗口 | 01_山谷.jpg 从放大态回到 36%（fit） |
| 实际大小 | 透明圆环.png 从 120% 回到 100% |
| 向右旋转 | 01_山谷.jpg → 标题「编辑 · 01_山谷.jpg」，状态行 1200×3840 · 20% · 已编辑（t20） |
| 裁切… | 进入裁切态：标题「裁切 · 01_山谷.jpg」、8 手柄 + 三分线 + 裁切工具条（t21） |
| 调整大小… | 弹出改尺寸对话框（3840×1200、锁定宽高比勾选、Lanczos3、另存为…）（t22） |
| 另存为… | 弹出另存为对话框（JPG、质量 90、目录 demo、`01_山谷_copy.jpg`、未编辑时 3840×1200）（t23） |
| 复制图片 | 剪贴板含 `DeviceIndependentBitmap`，DIB 头 40 字节 / 960×640 / 24bpp / BI_RGB（1,843,240 B），另合成 System.Drawing.Bitmap 960×640；界面 toast「已复制图片到剪贴板」 |
| 复制文件路径 | 剪贴板文本 = `E:\0Projects\rust_projects\picviewer\testdata\alpha\透明圆环.png`；toast「已复制文件路径」 |
| 在资源管理器中显示 | 新开资源管理器窗口定位到目标目录，`SelectedItems` = 该文件（SEL=1，FocusedItem=文件） |
| 删除到回收站 | 先弹确认卡片「删除到回收站 / 「删除测试A.jpg」将移到回收站，需要时可以还原。/ 取消 / 移到回收站」（t26）；确认后文件从 `_deltest` 消失，回收站出现 `删除测试A.jpg`（`E:\$RECYCLE.BIN\…\$RT2NZBY.jpg`），界面自动切到 删除测试B.jpg（1/2）并 toast「已移到回收站：删除测试A.jpg」（t27）；测试后已还原该文件 |
| 全屏 / 退出全屏 | 全屏后窗口 1920×1080 于 (0,0)（t24）；再次右键点「退出全屏」→ 恢复 1400×900 于 (20,130) |
| 贴边打开 | 在 (1360,700) 右键：菜单被约束回窗口内（x 1176..1400，y 381..900），全部项仍可点 |
| 点菜单外关闭 | 左键点击画布空白处 → 菜单关闭，无其它副作用 |
| 菜单开着时拖动 | 按住左键在菜单外拖动 → 菜单关闭，图片平移 160×80px |

### 4.4 图标

| 项 | 结果 |
| --- | --- |
| `icon.ico` | 9 档 32bpp（16/20/24/32/40/48/64/128/256），256 档为 `\x89PNG` 压缩项，102,462 B |
| exe 资源 | `_target\release\build\picviewer\<hash>\out\app_icon.res` 102,808 B 链接进 exe；`[System.Drawing.Icon]::ExtractAssociatedIcon(dist\SimplePicViewer.exe)` → 32×32 蓝底圆角方块 + 白山峰 + 太阳（t39） |
| 标题栏 16px | 深色/浅色标题栏下轮廓清晰（放大 4× 可见白山峰与太阳点）；拼入 t40 证据图 |
| 任务栏 | 整屏截屏（t37）任务栏运行中按钮显示蓝色图标，裁切放大见 t40 |
| 引导卡片 | 浅色（t35）/ 深色（t36）卡片标题左侧 32px 图标，主按钮 #2A6BD1 白字 |
| 设置页 | 浅色外观页（t3）标题行左侧 16px 图标，三个主题按钮与状态行 |
| 安装脚本 | 自检 PASS 44 / SKIP 0 / FAIL 0；本机无 iscc，未实际出安装包 |

---

## 5. 截屏清单（系统级截屏，公网直链）

| 内容 | 链接 |
| --- | --- |
| 浅色整页（标题栏图标 / 边界线 / 工具条 / 状态行） | https://aka.doubaocdn.com/s/tyvc2ba0jS |
| 深色 透明棋盘格 + 边界线（PNG 960×640） | https://aka.doubaocdn.com/s/7mSLt9lVaE |
| 浅色 透明棋盘格 + 边界线 | https://aka.doubaocdn.com/s/g6PpsSUtdi |
| 浅色 右键菜单（16 项） | https://aka.doubaocdn.com/s/8YU3h0R4Pi |
| 深色 右键菜单（16 项） | https://aka.doubaocdn.com/s/PmtXfUMAUs |
| 图标证据拼图（exe 资源 / 标题栏 16px 深·浅 / 任务栏按钮） | https://aka.doubaocdn.com/s/wg6UtqIUCa |
| 整屏截屏：应用窗口 + 任务栏图标 | https://aka.doubaocdn.com/s/qd36shzlPg |
| 浅色 设置-外观（三按钮 + 状态行） | https://aka.doubaocdn.com/s/xANx6Im41g |
| 引导卡片 · 浅色 | https://aka.doubaocdn.com/s/2fwDGVOCeH |
| 引导卡片 · 深色 | https://aka.doubaocdn.com/s/7MPVOlZyYg |
| 删除到回收站确认卡片 | https://aka.doubaocdn.com/s/bAoHBU3ZhG |
| 删除后自动切到下一张 + toast | https://aka.doubaocdn.com/s/ftoybgLi7X |
| 右键「向右旋转」结果（1200×3840 已编辑） | https://aka.doubaocdn.com/s/GYBwRQ7Fu1 |
| 右键「调整大小…」对话框 | https://aka.doubaocdn.com/s/iouVpweWv8 |
| 右键「另存为…」对话框 | https://aka.doubaocdn.com/s/7iJ0h5CgrH |
| 透明 WebP 棋盘格 | https://aka.doubaocdn.com/s/ZYH8OdauiC |
| 透明 HEIC 棋盘格（自带 libheif） | https://aka.doubaocdn.com/s/GWBV7HkJTc |
| 放大 120% 棋盘格仍 16px（超窗只露可见边） | https://aka.doubaocdn.com/s/lFFsGU2JPW |
| 右键「全屏」后整屏（1920×1080） | https://aka.doubaocdn.com/s/8xacu5fCPz |
| 跟随系统 → 深色（AppsUseLightTheme=0） | https://aka.doubaocdn.com/s/ZGV5cJnN5L |
| 跟随系统 → 浅色（AppsUseLightTheme=1） | https://aka.doubaocdn.com/s/HazRkRx0yk |

---

## 6. 已知边界（事实陈述）

- 本机自动化环境的系统级键盘注入失效，Esc 关闭菜单 / Esc 退出全屏这两条未用真实按键验证；菜单关闭已由「点击菜单外」「点击菜单项」两条真实鼠标路径验证，全屏退出已由右键菜单「退出全屏」验证。全屏态保留自绘标题栏（含最小化/最大化/关闭）与底部工具条，便于在无边框全屏下仍可操作。
- 菜单贴窗口右下角打开时紧贴窗口边缘（无额外外边距）。
- 本机未安装 iscc，Inno 安装包未实际编译出包；脚本层面 `check_installer.ps1` 全部通过。
- 图片边界线在图片溢出画布时只画可见边；被画布裁掉的那几条边不画。

---

## 7. 复现命令

```powershell
# 重出图标位图（缺 icon_{16..256}.rgba 时跑一次）
python assets\make_icon.py

# 构建（先杀掉正在运行的实例）
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Set-Location E:\0Projects\rust_projects\picviewer
$env:CARGO_TARGET_DIR='E:\0Projects\rust_projects\picviewer\_target'
cargo build --release

# 对比度审计 / 安装脚本自检
python scripts\contrast_audit.py
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check_installer.ps1

# 真实窗口截屏（右键菜单开在 (700,300)，点击第 15 项「全屏」）
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\live_menu.ps1 -Img testdata\demo\01_山谷.jpg -Out docs\shots\第三阶段\x.png -Steps 'm:600:200;r:700:300;l:812:801' -FullScreen -KeepOpen
```