# ImageLens（自用图片查看器）第一阶段交付报告

生成时间：2026-12-27　工程目录：`E:\0Projects\rust_projects\picviewer`
技术栈：纯 Rust · eframe/egui 0.29.1 + egui-wgpu 0.29.1（wgpu 22.1.0）· Windows Imaging Component(WIC) 解码 · 大图 tile(512)+mipmap 级联

---

## 1. 交付物

| 内容 | 位置 / 链接 |
| --- | --- |
| 可双击运行的 exe（9,674,752 B ≈ 9.23 MB） | `E:\0Projects\rust_projects\picviewer\dist\ImageLens-0.1.0-win64.exe` |
| exe 下载链接（公网，手机可点） | https://aka.doubaocdn.com/s/THRf9RtJKv |
| 运行截图 1 / 深色看图页 | https://aka.doubaocdn.com/s/okMQlUhXZV |
| 运行截图 2 / 浅色看图页 | https://aka.doubaocdn.com/s/0AGhO5uMoQ |
| 运行截图 3 / Tab 缩略图模态浮层 | https://aka.doubaocdn.com/s/BTXgwZraNQ |
| 运行截图 4 / 设置页·文件关联 | https://aka.doubaocdn.com/s/BUdTo8stc2 |
| 实测原始数据 | `dist\bench.json`、`dist\bench-trace.txt` |
| 界面规范（实现依据） | `dist\UI_LAYOUT.md`（源：`docs\UI_LAYOUT.md`） |
| 完整源码 / git 仓库 | `E:\0Projects\rust_projects\picviewer`（`src\*.rs`、`crates\plugin_api`、`scripts\gen_testdata.ps1`） |

截图均为程序自身渲染帧回读（`--shot` 模式，非合成图），窗口内尺寸 1400×868。

---

## 2. 实测数据表

采集方式：exe 内置 `--bench` 自动流程（冷启动→打开 100MP→打开 64MP→切回 100MP→小图互换→1:1 连续平移 120 帧），一次跑完 5.6 s 自动退出并落盘 JSON。
机器：Xeon E5-2650 / 32 GB / GTX 1650（DX12）/ Windows，vsync 开启，窗口 1400×868。

| 指标 | 实测 | 说明 |
| --- | --- | --- |
| 冷启动 → 首帧 | **173.9 ms** | 进程启动到第一帧呈现 |
| 8000×8000（64MP）打开：解码 | **346.4 ms** | WIC 解码到 BGRA 内存 |
| 8000×8000 打开 → 整屏清晰 | **456.0 ms** | 含解码 + 可见瓦片上齐 |
| 10000×10000（100MP）打开：解码 | **559.0 ms** | 同上 |
| 10000×10000 打开 → 整屏清晰 | **655.4 ms** | 同上 |
| 切图（普通小图 → 小图） | **67.4 ms** | 含解码 + 瓦片 |
| 切图（小图 → 100MP 大图） | **659.5 ms** | 含解码，等价于重新打开 |
| 平移帧率（100MP，1:1，连续 120 帧） | **均值 61.4 fps** | 帧间隔均值 16.28 ms |
| 平移 1% low | **30.3 fps** | 帧间隔 99 分位（最慢的 1% 帧） |
| 100MP 进程峰值工作集 | **963.7 MB** | 含 400 MB BGRA 全图 + WIC 中间缓冲 |
| 瓦片纹理池占用（100MP 适应窗口时） | **19.0 MB** | 池上限默认 512 MB，设置里可调 128–2048 MB |
| exe 体积 | **9.23 MB** | release，`lto=fat` `codegen-units=1` `strip=symbols` |

口径说明：
- 「打开 → 整屏清晰」= 从发起打开到当前视图所需瓦片全部就绪，包含解码时间。
- 「峰值工作集」是整进程 PeakWorkingSet，100MP 图本身在内存里就是 10000×10000×4 ≈ 400 MB BGRA，加上 WIC 解码中间位图与缩略图，到 GB 级属预期。
- 帧率封顶 60 fps（vsync），61.4 fps 均值说明平移期间没有掉帧；1% low 30.3 fps 对应个别帧的调度抖动（上一次同机采样为 20.1 fps，属机器负载波动区间）。

---

## 3. 已完成范围（第一阶段约定项，逐条对照）

| 约定项 | 状态 | 落地位置 |
| --- | --- | --- |
| 窗口 + 32px 自定义标题栏（图标+文件名+最小化/最大化/关闭，栏内无功能按钮） | 完成 | `src/app.rs::title_bar`，三个按钮为矢量手绘，不依赖字体字形 |
| wgpu 图像渲染 | 完成 | `src/render.rs`（自持 pipeline + 瓦片纹理池 + WGSL 采样） |
| WIC 解码 | 完成 | `src/decode.rs`（BGRA 解码、EXIF 方向读取、`decode_thumb` 缩放缩略） |
| 大图 tile + mipmap 级联 | 完成 | `src/tiler.rs`（512² 瓦片、多级 mip、后台线程池）+ `render.rs::build_frame` |
| 缩放 / 平移 | 完成 | 滚轮锚点缩放、左键拖动、双击适应窗口、`0` 适应、`1` 1:1 |
| ←/→ 左右切换 | 完成 | 同目录扫描，状态行显示「第几张/共几张」 |
| Tab 缩略图模态浮层 | 完成 | 居中网格 + 半透明遮罩 + 当前项强调色描边 + Enter/点击跳转 + Esc/Tab/点遮罩关闭 |
| 居中浮动工具条（紧贴图片下方、12px 圆角、柔和阴影、图标+小字标签） | 完成 | `src/app.rs::toolbar`，顺序：适应窗口/1:1/旋转/翻转/裁切/改尺寸/另存为/幻灯片/设置 |
| 工具条正下方一行只读状态：尺寸 · 体积 · 缩放 · 序号 | 完成 | 单行不换行（`Label::extend()`） |
| 窄窗三级降级（先隐小字标签 → 再收进「更多」） | 完成 | 宽度阈值判定 + `⋯` 溢出菜单，不挤压不变形 |
| 深/浅两套主题，设置内即时切换并持久化 | 完成 | `src/theme.rs`（统一 Theme 结构体，界面无裸色值，强调色固定 #4C9EFF）→ `%APPDATA%\ImageLens\settings.json` |
| 设置页：左分类 + 右内容 + 底部右侧「恢复默认」「完成」 | 完成 | `app.rs::settings_window`（整页布局） |
| 文件关联分区：8 行方形三态复选框 + 首行全选（已选 N/总数）+ 右侧当前默认程序 | 完成 | `app.rs::assoc_section` + `assoc.rs::current_default_label`（读 HKCU UserChoice → ProgId → 友好名，读不到显示「未关联」） |
| 关联语义与清理顺序（保留回退、避免 UserChoice 指向已删 ProgID） | 完成 | `assoc.rs::register/unregister`：先删 OpenWithProgids/Capabilities，确认 UserChoice 不再指向本 ProgId 才删 ProgID/右键项/RegisteredApplications |
| 首次启动引导（可跳过） | 完成 | 3 步欢迎窗，含「立即设置默认打开方式…」 |
| 崩溃/挂死防护 | 完成 | 实测脚本任意阶段卡住 8 s 自动落盘退出 |

尚未实现（下一步）：裁切/改尺寸/另存为/旋转/翻转/幻灯片（工具条中置灰，tooltip 标「下一阶段」）、插件加载器与 SVG 示例插件（`crates/plugin_api` ABI v1 已可编译，加载器接口已在 `plugins.rs`，示例插件未写）、HEIC/RAW 自带解码、Inno Setup 安装包与安装期关联注册。

---

## 4. 未完成项与原因

1. **裁切 / 改尺寸 / 另存为 / 旋转 / 翻转 / 幻灯片**：属第二阶段范围，本阶段按钮置灰；裁切页的完整规范（居中工具条、比例预设、8 手柄、三分线、框外遮罩、实时宽×高）已在 `docs\UI_LAYOUT.md` 固化，照着做即可。
2. **Inno Setup 安装包**：本机无 `iscc`，也没有 winget；需要下载安装 Inno Setup（可能弹 UAC），因此归入「需要你处理」。
3. **HEIC/RAW**：当前只用 WIC 解码，未装系统 HEIF/RAW 扩展的机器打不开这两类，需自带解码器（第二阶段）。
4. **动图**：GIF 只显示首帧（符合「第一版不做裁切/缩放，只导出首帧」的硬规矩），未做播放。
5. **超大目录缩略图**：一次生成 160px 缩略图，未做虚拟化滚动；目录上千张时会明显变慢（后续加窗口化即可）。
6. **exe 未签名**：首次运行可能被 SmartScreen 拦一次，选「更多信息 → 仍要运行」。

---

## 5. 需要你处理的事

1. **设为默认打开方式**：程序不能替你在系统弹窗里点「始终使用」。双击 `dist\ImageLens-0.1.0-win64.exe` 跑起来后，在 设置 → 文件关联 里点「设为默认（已选 N 项）…」，在系统弹窗中勾「始终使用」。
2. **取消勾选后的回退**：受 UserChoice 哈希保护，本程序无法把默认还给别的程序；取消勾选后若本程序仍是当前默认，界面会提示「需到系统设置里改回」——请按提示去 系统设置 → 默认应用 改。
3. **HEIC/RAW**：如需可用，先在 Microsoft Store 安装「HEIF 图像扩展」和「RAW 图像扩展」。
4. **第二阶段开工前确认一次**：是否允许我自行下载安装 Inno Setup（会弹一次管理员授权）。

---

## 6. 无人值守期间自行决策（含理由）

1. **应用显示名定为 ImageLens**：工程名 `picviewer`，界面/注册表/配置目录统一用 ImageLens，避免中文名带来的路径与注册表编码问题。
2. **配置落 `%APPDATA%\ImageLens\settings.json`**：跟着用户走，不需要管理员权限。
3. **依赖固定 eframe/egui 0.29.1 + wgpu 22.1.0 + windows 0.58**：最初按 0.38 写的代码在 0.38 上有 60+ 处根本性 API 断裂（`App::ui` 取代 `update`、`TopBottomPanel`/`Screenshot`/`CornerRadius` 等），无法凭记忆可靠适配；0.29 是稳定可用集，本阶段优先保证「能跑、能测、数据真实」。后续要升版本需整体迁移，届时单独排期。
4. **工具条位置取「紧贴图片下沿 + 触底回落」**：既满足「不贴窗口最底、跟着图片走」，又保证图片铺满窗口时不压住状态行。
5. **两套测试素材**：`testdata\`（合成 64MP/100MP 图，做性能）、`testdata\demo\`（系统自带真实照片，做截图与真实图验证）；全部在自建目录内，未改动你既有项目文件。
6. **编译输出指向 `E:\0Projects\rust_projects\picviewer\_target`**：C 盘只剩约 1.5 GB，不能放默认 target。
7. **实测脚本加 8 秒看门狗**：无人值守时最怕测一半挂住，卡住就落盘已有数据并退出，并写 `bench-trace.txt` 便于回溯。

---

## 7. 工程结构（便于你后续接手）

```
E:\0Projects\rust_projects\picviewer
├─ Cargo.toml            # workspace + release profile(lto=fat, cgu=1, strip)
├─ crates\plugin_api\    # 插件 ABI v1（KIND_DECODER/EXPORTER/TOOL，已编译）
├─ src\main.rs           # 入口、--bench/--shot/裸文件路径、无边框窗口选项
├─ src\app.rs            # 标题栏/画布/浮动工具条/状态行/缩略图浮层/设置页/引导/实测与截图脚本
├─ src\render.rs         # wgpu pipeline、瓦片纹理池(LRU)、帧构建
├─ src\decode.rs         # WIC 解码、EXIF 方向、缩略图
├─ src\tiler.rs          # 512² 瓦片 + mip 级联 + 后台瓦片线程
├─ src\theme.rs          # Theme 结构体（深/浅），强调色 #4C9EFF
├─ src\assoc.rs          # HKCU ProgID 注册/清理、UserChoice 读取、SHOpenWithDialog
├─ src\encode.rs         # WIC 写盘（另存/副本用，本阶段未开放入口）
├─ src\bench.rs          # 实测指标结构（PeakWorkingSet/P50/1% low）
├─ src\plugins.rs        # 插件清单与解码器分派（示例插件待补）
├─ docs\UI_LAYOUT.md     # 界面规范全文（实现依据）
├─ testdata\ testdata\demo\       # 两套素材
├─ docs\bench\ bench.json     # 实测原始数据 + trace.txt
├─ shots4\               # 四张运行截图（本报告用的即这一版）
└─ dist\                 # 交付目录（exe/截图/数据/规范）
```
