# 简单图片查看器 · 第四阶段报告（空态入口 / 三个缺陷修复 / 底部画廊 / 标题栏设置与全屏 / 小地图 / 视觉统一）

采样机器：QUANWPC（Xeon E5-2650 / 32GB / GTX 1650·DX12 / 1920×1080 屏幕，系统应用主题为浅色）
构建：`rustc 1.101.0 x86_64-pc-windows-msvc`，`cargo build --release`（lto=fat / codegen-units=1 / strip，3m25s）
基线提交：`cd6974d`
采集日期：2026-12-28
验证用构建：`dist\SimplePicViewer.exe`（与 `_target\release\SimplePicViewer.exe` 同一文件），全部截图由该 exe 真实窗口驱动（`scripts\live_menu.ps1`，Win32 鼠标事件 + `CopyFromScreen`）。

---

## 1. 交付物

| 项 | 值 |
| --- | --- |
| 可执行文件 | `E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer.exe` |
| 体积 | 13,042,176 字节（≈12.44 MiB） |
| SHA-256 | `A38DE47BB78B36118457F6E2AA41C8A0CD8BF2F390A94BC379B22667EB9CA930` |
| 公网下载 | https://aka.doubaocdn.com/s/J1FpzRn09i |
| 下载校验 | 回传 13,042,176 字节，SHA-256 与本地逐位一致 |

`dist\` 目录结构不变：`SimplePicViewer.exe`、`使用说明.txt`（已同步当前界面与快捷键）、`plugins\svg_decoder\`。
单文件 exe（含资源图标），HEIC/RAW 解码静态链接，MSVC 静态 CRT。

---

## 2. 13 条需求对照

| # | 需求 | 状态 | 关键证据 |
| --- | --- | --- | --- |
| ① | 空态「打开图片」按钮（系统文件框，深浅主题协调，只写功能提示） | 已完成并实测 | 浅 `final_01`、深 `final_13`；点击弹 comdlg32「打开图片」对话框；按钮 136×40、`accent_fill` 底白字、相框图标，hover 混色 12% / 按下混色 10% |
| ② | 排查拖放方向 / 位置「歪」（普通 JPG / EXIF 竖拍 JPG / PNG） | 已完成并实测 | `final_11`（CLI EXIF6）、`final_12`（`--drop-sim` EXIF8）；修复见 3.3 |
| ③ | Tab 缩略图点选即闪退 | 已修复并实测 | `final_03`：画廊点第 2 项 → 切到 `02_02_海浪.jpg`（1920×1200 · 63% · 2/14），进程未退出；根因见 3.1 |
| ④ | 裁切结果与选区不一致 / 偏移 / 比例错 | 已修复并逐像素核对 | 见 3.2 与 4.2 |
| ⑤ | Tab 缩略图改「底部一排画廊」：按住显示、松开隐藏、点按开关、鼠标可选 | 已完成并实测 | `final_02`（按住态 12 项）、`final_03`（点选）、`final_15`（深色） |
| ⑥ | 设置入口移到顶部标题栏（右上角窗口按钮左边齿轮） | 已完成并实测 | `final_01` 标题栏序列：齿轮 → 全屏 → 最小化 → 最大化 → 关闭；点齿轮打开设置 |
| ⑦ | 设置改为独立居中紧凑弹窗 | 已完成并实测 | `final_07`（760×560 居中卡片、左侧 5 分类、页脚恢复默认/完成）；改尺寸/另存为为居中紧凑卡片（`final_08`、`final_09`） |
| ⑧ | 统一右键菜单、设置弹窗、底部工具条及各弹窗的视觉语言 | 已完成并实测 | 统一 token 与 `surface_frame` / `btn_primary` / `btn_secondary` / `btn_danger` / `dialog_close_btn`；`final_04`、`final_07`、`final_14` |
| ⑨ | 裁切框光标样式（边/角缩放、框内移动）并加大手柄命中范围 | 已实现（光标类型代码层核对，截屏不含光标） | 见 4.3 |
| ⑩ | 裁切 / 改尺寸 / 另存为弹窗风格统一 | 已完成并实测 | `final_06`、`final_08`、`final_09` |
| ⑪ | 图片放大超窗时显示角落小地图（整图缩略 + 视口矩形，可拖动） | 已完成并实测 | `final_05`（100%→放大后右下角小地图）；拖动后视口移到图像左上 |
| ⑫ | 图片边界投影改柔和有层次 | 已完成并实测 | 5 层由浓到淡外投影 + 1px 边界线；`final_11`、`final_12` 底部/两侧可见柔和过渡 |
| ⑬ | 全屏按钮移入标题栏窗口按钮组（图标/提示随状态切换），底部工具条与右键菜单去掉全屏项 | 已完成并实测 | `final_10` + `final_10b`（全屏时按钮变强调色）；`final_04`（7 组菜单无全屏项）；工具条由 9 项降为 8 项 |

---

## 3. 缺陷根因与修复

### 3.1 Bug③：Tab 画廊点选缩略图闪退

- 根因：同帧内先 `painter.image(tex)` 引用了缩略图纹理，随后点选触发 `thumbs.reset` 立即 drop `TextureHandle`；egui 在本帧 render 阶段销毁该纹理后，wgpu `Queue::submit` 校验失败 panic（egui 托管纹理 id，`%TEMP%\simplepicviewer.log` 曾留 PANIC 记录）。
- 修复：`Thumbs` 增加 `retired` 队列——`reset` 把旧 `TextureHandle` 移入 `retired`，`pump` 开头释放，保证纹理至少活过它被绘制的最后一个渲染帧。
- 验证：`--tab-hold 20000` 打开 14 张的 `testdata\gallery`，点击第 2 个缩略图 → 成功切图并关闭画廊，进程存活，无 panic 记录。

### 3.2 Bug④：裁切结果与选区不一致 / 偏移 / 比例错

- 根因一：`crop_interact` 直接读全局指针事件，未排除浮动工具条 Area。点「保存副本」的那一帧，点击同时被当成「框外拉新框」，选区被重置为 8×8 级小块 → 输出 8×107 之类尺寸。
- 根因二：旧 clamp 在触边时挪动对边（拖西边拖到左界会把选区整体平移/压缩）。
- 修复：
  - `crop_interact`：`over_ui = ctx.is_pointer_over_area()`，按下只在 `canvas.contains(p) && !over_ui` 时生效；
  - `crop_hit(p)` 屏幕像素热区：角 13px 半径、边 `(min(w,h)*0.3).clamp(4,10)` 带宽、框内 = Move；
  - `crop_new_rect` / `crop_resize_rect`：Move 夹紧保持尺寸；边/角拖动只移动被拖的边，对边固定；比例锁定以对边（N/S 另加水平中心）为锚等比缩放，越界整体缩小；`CROP_MIN = 8`；
  - 提交时把取整后的选区再按 `work.w/h` 兜底夹紧一次。
- 验证（`testdata\crop\grid_1600x1000.png`，1600×1000，色值 `(x*7%256, y*11%256, (x+y)*3%256)` + 100px 网格）：
  - 工具条「裁切」进入（工具条项中心 (721,856)）；框内拖 (600,400)→(750,480)；点「保存副本」→ 弹窗显示「1344×840 · 预估 514 KB」（不再是 8×107）；
  - 西边手柄拖过左界 → 实时宽高显示 1472×840，选区右边缘留在屏幕 1206px 处（对边不动）；
  - 另存为选 PNG，写出 `grid_1600x1000_copy.png`：Pillow 读数 size=(1344,840)，抽检 759 像素 0 失配；源偏移 (256,160)（out(0,0)=(0,224,224)=src(256,160)，邻点 src(248,160)=(200,224,200)，确认对齐到像素）。

### 3.3 Bug②：拖放方向 / 位置「歪」

- 排查结论：拖放、命令行、打开按钮、切图全部走同一个 `open_path`；缺陷不在拖放通道，而在三处叠加：
  1. `Camera::fit` 把图像锚在画布左上角，且 `fit_area` 非对称（旧：只右扣 32、底预留 114、顶 0）→ 图像整体贴左上、左右边距不对（即用户截图的「左 14 / 右 46 / 上 0」）；改为在对称 fit_area（左右各 24、顶 16、底 100）内居中；
  2. EXIF Orientation 映射不完整（5/7、2/4 缺失）→ 部分竖拍图朝错方向；统一为完整 1..8 的 `orient_src`；
  3. 缩略图解码未按 EXIF 转正 → 画廊中竖拍图横躺；`decode_thumb` 已走 `orient_src`。
- 验证（release exe）：`03_exif6.jpg`（CLI）与 `04_exif8.jpg`（`--drop-sim`）均为 800×1200 竖拍、TOP↑ 在上、四角色块正确、上下左右居中且底部有柔和投影（`final_11`、`final_12`）；`testdata\exif` 画廊里 01/02 横向、03/04/05/06 竖排缩略图。

### 3.4 附带发现并修复

- 改尺寸 / 另存为弹窗点「格式」下拉时，弹出列表被卡片压住看不见（卡片 Area 原为 `Tooltip` 层，下拉在更低层）。五处弹窗卡片（改尺寸 / 另存为 / 设置 / 首次引导 / 删除确认）Area order 统一改为 `Foreground`，下拉列表正常显示在卡片之上（已验证 JPG/PNG/BMP/TIF/GIF/ICO 6 项可见并可选）。
- 首次引导卡片文案原写「按 Ctrl+O 打开」但未实装快捷键；本轮补上 `Ctrl+O`（与空态按钮同一 `pick_image_file` 入口），并同步写入设置「快捷键」页与 `使用说明.txt`；同时删去 `使用说明.txt` 中未实装的「F11 全屏」。

---

## 4. 界面与交互改动细节

### 4.1 统一视觉组件与 token（`src/app.rs` 文件头、`src/theme.rs`）

- 圆角：`R_SURF = 14`（浮层/弹窗/卡片）、`R_MENU = 12`（菜单）、`R_CTRL = 7`（按钮/输入）、`R_ITEM = 8`（列表项/缩略图格）；控件高度 `CTRL_H = 30`。
- 组件：`surface_frame(&theme, radius)`（bar 底 + 1px 边框 + 圆角 + 统一阴影）、`mix_color`、`btn_primary` / `btn_secondary` / `btn_danger`、`dialog_close_btn`（弹窗标题行右上角关闭）、`title_icon_btn`（标题栏图标按钮）、`paint_fullscreen_icon`、`paint_icon_open`。
- 主题：`img_shadow` 取代旧 `img_halo`（深色黑 86% / 浅色黑 38% 起），window rounding 14、menu rounding 12、阴影 blur 24。
- 落到界面：右键菜单（`final_04`/`final_14`：220 宽、项高 30、分组 1px 分隔、危险项警示色）；设置弹窗（`final_07`）；底部工具条（`surface_frame`，8 项）；裁切工具条（`final_06`：`surface_frame`、比例按钮 44×28、取消次按钮 / 保存副本主按钮）；改尺寸（`final_08`）、另存为（`final_09`）、删除确认、首次引导卡片全部统一为「居中卡片 + 标题行（含关闭）+ 右下 `次按钮 + 主按钮`」；toast 同款 `surface_frame`。

### 4.2 底部缩略图画廊（⑤）

- 按住 `Tab` 显示、松开隐藏；点按 `Tab`（<400ms 视为点按）或 `空格` 开关；`Esc` / 点画布空白处收起。
- 位置形态：贴底居中一排，`surface_frame(R_SURF)`；cell 104×86、gap 8、内边距 x10/y8、距底 14px；水平 ScrollArea，只解码可视列（虚拟化）；
- 修复了 ScrollArea 在 Area 内被撑到 ~400px 的半屏白底问题（加 `.max_height(cell_h).min_scrolled_height(cell_h)`），修复后画廊高度 = 102px 的底部一排（`final_02`）。
- 状态：当前打开项 hover 底 + 2px 强调色边框 + 强调色文件名；鼠标悬停改光标项（1px 淡强调框）；`←→` 移光标、`Enter` 打开、点击直接打开（`final_03` 点第 2 项直接切图并收起）。

### 4.3 裁切交互与光标（⑨）

- 手柄：8 个 10px 圆角方块（2px 圆角）。
- 命中热区（屏幕像素）：角 13px 半径；边 `(min(w,h)*0.3).clamp(4,10)` 带宽；框内 Move。
- 光标映射（`crop_handle_cursor`）：NW/SE → `ResizeNwSe`、NE/SW → `ResizeNeSw`、N/S → `ResizeVertical`、E/W → `ResizeHorizontal`、框内 → `Grab`（拖动中 `Grabbing`）、框外 → `Crosshair`。
- 说明：系统级截屏不包含硬件光标，光标样式由代码路径核对，未做截图级证据。

### 4.4 设置弹窗与标题栏（⑥⑦⑬）

- 标题栏右侧按钮组（从右往左）：关闭 / 最大化 / 最小化 / 全屏 / 设置（齿轮）。
  - 全屏按钮：进入全屏 / 退出全屏图标切换（四角外扩 ↔ 四角内收），全屏中为强调色；悬停提示 `全屏` / `退出全屏` 随 `self.fullscreen` 切换；`F11` 未实装，键盘仍以标题栏按钮为准。
  - 设置按钮：点击打开/关闭设置弹窗。
- 设置弹窗：宽 `min(屏宽×0.74, 760)`、高 `min(屏高×0.68, 560)` 居中；页头 46px（图标 + 「设置」 + 右上关闭）；左侧 136px 5 分类（常规 / 文件关联 / 外观 / 插件 / 快捷键，选中项 hover 底 + 3px 强调竖条）；页脚 52px（恢复默认 / 完成）；`Esc`、点遮罩、关闭按钮均可关闭。
- 全屏实测：点击标题栏 (1221,16) → 窗口 1920×1080 于 (0,0)，全屏图标变强调色（`final_10`、`final_10b`）；全屏态点标题栏 (1764,16) → 恢复 1400×900 于 (20,130)。
- 右键菜单 `CtxAct::Fullscreen` 与 `Act::Settings` 两个枚举变体及其分支已删除（`Act` 15→14 变体），工具条不再有「设置」，菜单不再有「全屏」组。

### 4.5 超窗小地图（⑪）

- `minimap_layout(canvas, iw, ih)`：固定右下（宽 168、高 ≤132，距右/下各 18px，内 pad 4），按图像宽高比收敛；`make_minimap_texture` 最大边 220，经 `orient_src` 转正。
- 显示条件：看图模式、有图、无弹窗/画廊/设置，且图像显示尺寸超出画布。
- 交互：点击 / 拖动把命中点移到画布中心；指针在小地图上时画布不平移、不缩放、不触发挥双击；光标 `Grab` / `Grabbing`。
- 视口矩形：深色衬边 2.2px + 白色内框 1.4px + 白 alpha46 填充。
- 实测：`grid_1600x1000.png` 8 档滚轮放大到 342% 出现小地图（`final_05`）；从 (1294,825) 拖到 (1240,800) → 视口移到图像左上（坐标 0..700 / 0..500 可见）。

### 4.6 图片边界柔和投影（⑫）

- `paint_image_border(painter, canvas, disp, ppp, &theme)`：`with_clip_rect(canvas)` 内 5 层由外向内递减排 `rect_stroke`（`grow = w*(1+i*1.35)`，alpha = `a0*fall²*0.85`）+ 最内 1 物理像素边界线（alpha 235），替代旧「硬线 + 单层 halo」。
- 特点：投影宽度随显示尺寸收敛，不随放大变粗；溢出画布的部分按画布裁剪。

### 4.7 空态（①）

- 居中「打开图片」主按钮 136×40、圆角 9、`accent_fill` 底 + 白字 + 16px 相框图标；hover 混色白 12%、按下混色黑 10%、手型光标；按钮下方 22px 处提示「或将图片拖到窗口中打开」（`text_dim`）。点击调用 `system::pick_image_file`（comdlg32 `GetOpenFileNameW`，`OFN_EXPLORER|FILEMUSTEXIST|PATHMUSTEXIST|HIDEREADONLY|NOCHANGEDIR|ENABLESIZING`，过滤器「图片文件」+「所有文件」），选中后走 `open_path`。
- 深色空态同结构（`final_13`：窗口底 `#1B1D21`、按钮仍 `#2A6BD1` 白字）。

---

## 5. 验证记录（全部在 `dist\SimplePicViewer.exe` 上）

| 项 | 操作 / 输入 | 结果 |
| --- | --- | --- |
| 空态浅色 | 无图启动 | 标题栏齿轮 + 全屏 + 三窗口键；居中按钮与提示；底部状态行「没有打开图片」+ 8 项工具条（`final_01`） |
| 空态深色 | `theme_str = dark` 启动 | 深色底 + 同按钮（`final_13`）；测试后已还原 `theme_str = system` |
| 打开图片 | 点空态按钮 | 弹出系统「打开图片」对话框：标题「打开图片」、过滤器「图片文件」、文件名输入框、打开/取消（`final_17`） |
| 画廊按住 | `--tab-hold 20000` + 打开 `01_01_山谷.jpg`，指针移到第 2 项 | 底部一排 102px 高面板 12 项，当前项强调框（`final_02`） |
| 画廊点选 | 同上，左键点第 2 项 (188,830) | 切到 `02_02_海浪.jpg`，状态行 1920×1200 · 1.1 MB · 63% · 2/14，进程存活（`final_03`） |
| 画廊深色 | `theme_str = dark` | `final_15` |
| 右键菜单 | 在 (700,420) 右键 | 7 组：切图 2 / 缩放 2 / 变换 4 / 编辑 3 / 剪贴板 1 / 文件 2 / 危险 1 = 15 项，无「全屏」组（`final_04` 浅、`final_14` 深） |
| 小地图 | `grid_1600x1000.png`，滚轮 3 档放大，指针移至 (1294,825) | 右下角小地图 + 视口矩形（`final_05`）；拖动后视口移到左上 |
| 裁切进入 | 点裁切 (721,856) | 标题「裁切 · …」、8 手柄、三分线、遮罩、统一裁切工具条（`final_06`） |
| 裁切保存 | 进入后点「保存副本」(1007,861) | 另存为卡片：1344×840 · 预估 514 KB（`final_09`） |
| 裁切逐像素 | 框内拖 + 存 PNG | `grid_1600x1000_copy.png` 1344×840；759 抽检 0 失配；源偏移 (256,160) |
| 手柄 clamp | 拖西边手柄越左界 | 宽高 1472×840，右边缘仍 1206px 屏幕位（对边不动） |
| 改尺寸弹窗 | 点工具条 (770,856) | 居中卡片：宽/高、锁定宽高比、百分比、重采样、预估输出、取消 + 另存为…（`final_08`） |
| 设置弹窗 | 点标题栏齿轮 (1176,16) | 760×560 居中弹窗（`final_07`）；快捷键页显示 10 条（`final_16`） |
| 全屏切换 | 点标题栏 (1221,16) | 窗口 1920×1080 @ (0,0)，全屏按钮变强调色（`final_10`、`final_10b`） |
| 退出全屏 | 全屏态点标题栏 (1764,16) | 恢复 1400×900 @ (20,130) |
| EXIF6 / EXIF8 | CLI 打开 / `--drop-sim` | 均 800×1200 竖拍、方向正确、居中、柔和投影（`final_11`、`final_12`） |
| 对比度审计 | `python scripts\contrast_audit.py` | 全部 OK，最低 4.61 ≥ 4.5 |
| 安装脚本自检 | `pwsh -File scripts\check_installer.ps1` | PASS 44 / SKIP 0 / FAIL 0 |

---

## 6. 截屏清单（系统级截屏，公网直链）

| 内容 | 链接 |
| --- | --- |
| 空态 · 浅色（标题栏齿轮/全屏、居中「打开图片」、8 项工具条） | https://aka.doubaocdn.com/s/HFhWDViVp3 |
| 点「打开图片」弹出的系统文件对话框（960×540 窗口） | https://aka.doubaocdn.com/s/GjrB9xkDt3 |
| 底部缩略图画廊 · 按住 Tab（浅色） | https://aka.doubaocdn.com/s/Pys2EooShw |
| 画廊点选第 2 项 → 成功切图（浅色） | https://aka.doubaocdn.com/s/WeFkcZ7OUc |
| 右键菜单（7 组 15 项，无全屏）· 浅色 | https://aka.doubaocdn.com/s/EE0Hb7FawV |
| 小地图 + 视口矩形（放大后） | https://aka.doubaocdn.com/s/YC7UIDhAge |
| 裁切工具条（统一版，8 手柄 + 三分线） | https://aka.doubaocdn.com/s/luDP2PUMVk |
| 设置弹窗 · 常规（居中紧凑） | https://aka.doubaocdn.com/s/1MsOsXmUyl |
| 设置弹窗 · 快捷键 | https://aka.doubaocdn.com/s/PZlbBLrkoN |
| 修改尺寸弹窗 | https://aka.doubaocdn.com/s/TF6PWPp6uY |
| 另存为弹窗（裁切后 1344×840 · 预估 514 KB） | https://aka.doubaocdn.com/s/XtHFYb1A5i |
| 全屏态整屏（1920×1080，标题栏全屏按钮高亮） | https://aka.doubaocdn.com/s/J3yDT06Pa5 |
| 全屏态标题栏放大（齿轮 / 全屏高亮 / 最小化 / 最大化 / 关闭） | https://aka.doubaocdn.com/s/adCeozloGT |
| 03_exif6.jpg（CLI 打开，竖拍 800×1200） | https://aka.doubaocdn.com/s/A7RRzyGxWF |
| 04_exif8.jpg（`--drop-sim` 注入拖放事件，竖拍 800×1200） | https://aka.doubaocdn.com/s/2lVtqCrSSN |
| 空态 · 深色 | https://aka.doubaocdn.com/s/LLOat4oLQp |
| 右键菜单 · 深色 | https://aka.doubaocdn.com/s/oP6bAW4Ykt |
| 底部缩略图画廊 · 深色 | https://aka.doubaocdn.com/s/WlY5l4lqHT |

本地原图：`docs\shots\第四阶段\final_*.png`（共 18 张）。

---

## 7. 已知边界（事实陈述）

- 系统级截屏不采集硬件光标，裁切框的 `ResizeNwSe / ResizeNeSw / ResizeVertical / ResizeHorizontal / Grab / Grabbing / Crosshair` 光标样式由代码与热区函数核对，无截图级证据。
- `--drop-sim` 注入的是 egui 层 `Event::raw.dropped_files`（与真实 OLE `DoDragDrop` 之后的落点同一路径），未用真实拖放手势做自动化。
- 本机自动化环境的键盘注入在此前阶段已确认失效，`Ctrl+O`、按住 `Tab` 的按住态由 `--tab-hold` 与代码层（`Event::Key` 注入）验证；`Ctrl+O` 本次未做按键级实测。
- 大图（`testdata\crop\big_6000x4000.png`）的 tile 路径裁切未做逐像素核对；逐像素核对跑在 1600×1000 的全帧图像上（同一 `commit_crop_and_save` 代码路径）。
- `final_10_fullscreen.png` 右侧的「AI 工具授权助手」悬浮窗为环境中另一个常驻程序，与本程序无关。
- `final_17_open_dialog.png` 为系统「打开图片」对话框窗口单独截屏（960×540，本机 100% 缩放下该对话框尺寸），未包含主窗口。
- 本机未安装 iscc，未编译 Inno 安装包；`check_installer.ps1` 静态自检全 PASS。
- 全屏态保留自绘标题栏与底部工具条（沿用既有行为），便于在无系统边框时仍可退出全屏与操作。

---

## 8. 复现命令

```powershell
Set-Location E:\0Projects\rust_projects\picviewer
$env:CARGO_TARGET_DIR='E:\0Projects\rust_projects\picviewer\_target'

# 构建
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
cargo build --release
Copy-Item _target\release\SimplePicViewer.exe dist\SimplePicViewer.exe -Force

# 静态审计
python scripts\contrast_audit.py
pwsh -NoProfile -File scripts\check_installer.ps1

# 真实窗口截屏示例
.\scripts\live_menu.ps1 -Img 'testdata\gallery\01_01_山谷.jpg' -Out 'docs\shots\第四阶段\final_02_gallery_hold.png' -Extra '--tab-hold 20000' -Steps 'm:188:830'
.\scripts\live_menu.ps1 -Img 'testdata\crop\grid_1600x1000.png' -Out 'docs\shots\第四阶段\final_07_settings.png' -Steps 'l:1176:16'
.\scripts\live_menu.ps1 -Img 'testdata\crop\grid_1600x1000.png' -Out 'docs\shots\第四阶段\final_10_fullscreen.png' -Steps 'l:1221:16;m:960:540'
.\scripts\live_menu.ps1 -Img '' -Extra '--drop-sim testdata\exif\04_exif8.jpg' -Out 'docs\shots\第四阶段\final_12_drop_exif8.png' -Steps 'm:1380:860'

# 测试样本生成（可重跑）
python scripts\make_phase4_samples.py
```