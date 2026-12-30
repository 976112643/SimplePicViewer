# 简单图片查看器 安装包打包说明

## 1. 目录结构

```
E:\0Projects\rust_projects\picviewer\
├── _target\release\
│   └── SimplePicViewer.exe          # 主程序（cargo build --release 产物；单文件，无 DLL、无 VC 运行库依赖）
├── dist\
│   ├── SimplePicViewer.exe
│   ├── 使用说明.txt
│   ├── SimplePicViewer-Setup-0.1.0.exe  # 打包后拷入的安装包
│   └── plugins\                     # 随包插件（安装清单按文件显式列出）
│       ├── svg_decoder\             # SVG 解码
│       └── psd_decoder\             # PSD / PSB 解码
├── assets\
│   └── icon.ico                     # 安装程序 / 快捷方式 / 卸载项图标
├── src\
│   └── assoc.rs                     # 文件关联/右键项注册表定义的权威来源
└── scripts\
    ├── SimplePicViewer.iss          # Inno Setup 安装脚本
    ├── build.ps1                    # 一键出包脚本（定位 iscc 并编译）
    ├── check_installer.ps1          # 静态自检脚本（只读，不写注册表）
    ├── README-打包.md               # 本说明
    └── out\                         # 出包产物目录（build.ps1 自动创建）
```
### 3.1 编译依赖

- Inno Setup 6（`iscc.exe`）：官网 https://jrsoftware.org/isdl.php 。
- 中文语言文件 `Languages\ChineseSimplified.isl`：Inno Setup 6.7.x 安装包未自带时，从官方翻译页
  https://jrsoftware.org/files/istrans/ 下载后放入 Inno Setup 的 `Languages` 目录（`SimplePicViewer.iss` 使用 `compiler:Languages\ChineseSimplified.isl`）。

## 2. 命名对照

| 项 | 值 |
| --- | --- |
| 用户可见名（中文） | 简单图片查看器 |
| 技术标识（ASCII） | SimplePicViewer |
| 安装后 exe 文件名 | SimplePicViewer.exe |
| ProgID | SimplePicViewer.Image |
| 右键菜单文案 | 用简单图片查看器打开 |
| 默认安装目录 | `{autopf}\SimplePicViewer`（per-user，即 `%LocalAppData%\Programs\SimplePicViewer`） |
| 配置目录 | `%APPDATA%\SimplePicViewer\settings.json`（程序自身读写，安装脚本不创建；保存主题、玻璃效果开关与上次普通窗口尺寸） |
| 安装包输出 | `SimplePicViewer-Setup-0.1.0.exe` |
| 默认应用可选任务 | `defaultapp`（默认勾选）：安装完成后启动主程序 `--assoc-dialog`，打开引导卡片并拉起系统「默认应用」设置页 |
| 默认应用命令行 | `SimplePicViewer.exe --assoc-dialog`（引导卡片 + 系统设置）；`SimplePicViewer.exe --set-default`（仅打开系统设置） |

## 3. 一条命令出包

先确认主程序已构建出 `_target\release\SimplePicViewer.exe`、随包插件已就位于 `dist\plugins\svg_decoder\` 与 `dist\plugins\psd_decoder\`，然后在项目根目录 `E:\0Projects\rust_projects\picviewer` 下：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
Copy-Item scripts\out\SimplePicViewer-Setup-0.1.0.exe dist\ -Force
```

- 脚本先在 `PATH` 上找 `iscc.exe`，找不到再查下面的常见安装目录；
- 找到后直接编译 `scripts\SimplePicViewer.iss`，产物落到 `scripts\out\`，再拷一份到 `dist\` 作为发布产物；
- 找不到 Inno Setup 时：打印「未安装 Inno Setup，需用户安装后重试」并以**退出码 2** 退出，**不会**自动下载或安装 Inno Setup。

## 4. iscc 常见安装路径

`build.ps1` 会按顺序查找：

| 路径 | 说明 |
| --- | --- |
| `PATH` 中的 `iscc.exe` | 安装时勾选了「Add to PATH」 |
| `%ProgramFiles%\Inno Setup 6\iscc.exe` | 64 位系统安装的 Inno Setup 6 |
| `%ProgramFiles(x86)%\Inno Setup 6\iscc.exe` | 32 位兼容目录下的 Inno Setup 6 |
| `%ProgramFiles%\Inno Setup 5\iscc.exe` | Inno Setup 5 |
| `%ProgramFiles(x86)%\Inno Setup 5\iscc.exe` | Inno Setup 5（32 位目录） |

Inno Setup 6 官网：https://jrsoftware.org/isdl.php （需本机已安装；打包脚本不代装）。
若编译提示找不到 `Languages\ChineseSimplified.isl`，按 3.1 把官方中文语言文件放入 Inno Setup 的 `Languages` 目录。

## 5. 产物在哪

编译成功后，安装包位于（并同步一份到 `dist\`）：

```
E:\0Projects\rust_projects\picviewer\scripts\out\SimplePicViewer-Setup-0.1.0.exe
E:\0Projects\rust_projects\picviewer\dist\SimplePicViewer-Setup-0.1.0.exe
```

安装形态：**per-user**，免管理员；注册表全部写 `HKCU`，不写 `HKLM`。

## 6. 静默安装 / 卸载参数

### 静默安装

```powershell
SimplePicViewer-Setup-0.1.0.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-
```

常用可选参数：

- `/DIR="自定义目录"`：覆盖默认安装目录；
- `/TASKS="defaultapp,desktopicon"`：只勾选默认应用引导任务和桌面快捷方式（静默安装默认会选中 `defaultapp`，但因 `skipifsilent` 不自动拉起界面）；
- `/LOG="install.log"`：写安装日志。

### 默认图片查看器（安装最后一步）

安装向导的任务页默认勾选 **「将简单图片查看器设为默认图片查看器（安装完成后打开系统默认应用设置）」**。
勾选后，完成页会执行 `"{app}\SimplePicViewer.exe" --assoc-dialog`：程序登记全部图片格式、打开
「设为默认图片查看器」引导卡片，并自动拉起 Windows 系统「默认应用」设置页。若同时勾选了
「安装完成后启动简单图片查看器」，只启动这一个带引导卡片的实例，不再重复开第二个窗口。

Windows 10 / 11 的默认应用由 `UserChoice` 哈希保护，安装器不能静默替换，也不写 `UserChoice`；
需要用户在系统界面里亲自确认：

1. **Windows 10**：设置 → 应用 → 默认应用 → 按应用设置默认值 → 简单图片查看器 → 管理，
   把 `.jpg` / `.jpeg` / `.png` / `.gif` / `.webp` / `.bmp` / `.tif` / `.tiff` / `.heic` / `.heif` / `.psd` / `.psb` 等设为简单图片查看器。
2. **Windows 11**：`ms-settings:defaultapps?registeredAppUser=SimplePicViewer` 会直接打开本应用的默认应用设置页，
   逐项设为默认即可。
3. 确认后双击这些格式的图片即由 `SimplePicViewer.exe` 打开；未确认前仍由原来的默认程序（如 2345 看图王）打开。
4. 以后可在程序设置弹窗「文件关联」页重新打开系统「默认应用」设置；命令行 `--set-default` 等价于登记全部格式并打开系统设置页。

### 静默卸载

卸载条目由安装包写入 HKCU 卸载列表，卸载程序路径可在「设置 → 应用 → 已安装的应用」里查到，或在安装目录下找到 `uninstall 简单图片查看器.exe`。静默卸载：

```powershell
"uninstall 简单图片查看器.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```

## 7. 安装 / 卸载会写哪些注册表键

以下键名、值名、动词、扩展名均以 `src\assoc.rs` 为准；卸载时按 `uninsdeletekey`（整键删除）/ `uninsdeletevalue`（只删本值）逐项清理，覆盖安装段写入的每一项。

### 7.1 安装时写入（全部 `HKEY_CURRENT_USER`）

| 键 | 值名 | 值数据 | 说明 |
| --- | --- | --- | --- |
| `Software\Classes\SimplePicViewer.Image` | `(默认)` | `图片` | ProgID 本体 |
| `Software\Classes\SimplePicViewer.Image` | `FriendlyTypeName` | `图片` | ProgID 类型名 |
| `Software\Classes\SimplePicViewer.Image\DefaultIcon` | `(默认)` | `"<exe>",0` | ProgID 图标 |
| `Software\Classes\SimplePicViewer.Image\shell\open\command` | `(默认)` | `"<exe>" "%1"` | ProgID 打开动词 `open` |
| `Software\SimplePicViewer\Capabilities` | `ApplicationName` | `简单图片查看器` | 应用能力声明（系统「默认应用」列表显示名） |
| `Software\SimplePicViewer\Capabilities` | `ApplicationDescription` | `轻量图片查看器，支持大图流畅缩放与常用编辑` | 能力描述 |
| `Software\SimplePicViewer\Capabilities` | `ApplicationIcon` | `"<exe>",0` | 能力图标 |
| `Software\SimplePicViewer\Capabilities\FileAssociations` | `.jpg` / `.jpeg` / `.png` / `.gif` / `.webp` / `.bmp` / `.tif` / `.tiff` / `.heic` / `.heif` / `.cr2` / `.nef` / `.arw` / `.psd` / `.psb` | `SimplePicViewer.Image` | 扩展名关联（15 个） |
| `Software\RegisteredApplications` | `SimplePicViewer` | `Software\SimplePicViewer\Capabilities` | 注册到「默认应用」 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer` | `(默认)` | `用简单图片查看器打开` | 右键菜单项 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer` | `Icon` | `"<exe>",0` | 右键项图标 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer\command` | `(默认)` | `"<exe>" "%1"` | 右键项命令 |
| `Software\Classes\.<扩展名>\OpenWithProgids`（上述 15 个扩展名各一条） | `SimplePicViewer.Image` | 空串 | 进入「打开方式」列表 |

### 7.2 卸载时清理

- `Software\SimplePicViewer`（整键，含 `Capabilities` 与 `FileAssociations`）；
- `Software\Classes\SimplePicViewer.Image`（整键，含 `DefaultIcon`、`shell\open\command`）；
- `Software\RegisteredApplications` 下的 `SimplePicViewer` 值；
- `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer`（整键，含 `command`）；
- 各扩展名 `OpenWithProgids` 下的 `SimplePicViewer.Image` 值（只删本值，保留其他程序的条目）。

### 7.3 明确不写的位置

- **不写** `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\*\UserChoice`。
  Windows 对 `UserChoice` 的 `ProgId` 带哈希保护，第三方程序写入会被系统忽略或重置；默认程序归属交给系统「默认应用」设置页，与 `assoc.rs` 策略一致。脚本里也不提供任何尝试改写 `UserChoice` 的动作。
- 安装器只登记 `ProgID` / `Capabilities` / `RegisteredApplications` / 右键项 / `OpenWithProgids`，并设置 `ChangesAssociations=yes` 让 Shell 刷新列表；默认选择由用户在系统设置里完成。

## 8. 打包前自检

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check_installer.ps1
```

该脚本静态比对 `SimplePicViewer.iss` 与 `src\assoc.rs`（ProgID / APP_KEY / 右键路径 / 动词 / 扩展名列表），检查注册表是否只写 HKCU、卸载标志是否齐全、是否夹带 `UserChoice` 写入；并检查随包插件（`svg_decoder`、`psd_decoder`）是否被安装清单显式列出、`psd_decoder\plugin.toml` 元数据是否完整、卸载是否清理空目录。主程序尚未构建完成时，`[Files]` 源文件存在性一项标 `SKIP（构建中）`，不算 FAIL。全部通过时退出码 0，任一失败退出码 1。

## 9. 随包插件

安装清单逐个文件安装 `dist\plugins\svg_decoder\`（`plugin.toml` + `svg_decoder.dll`）与 `dist\plugins\psd_decoder\`（`plugin.toml` + `psd_decoder.dll`）；卸载只删除这两个随包插件的文件与空目录，用户自行放进 `plugins\` 的其它插件保留。PSD 插件单独构建：

```powershell
cd crates\psd_decoder
cargo build --release
# 把 target\release\psd_decoder.dll 与 plugin.toml 复制到 dist\plugins\psd_decoder\
cd ..\..
python scripts\verify_psd.py
```

## 10. 窗口特性与系统要求

- 窗口阴影、玻璃效果均直接调用系统 API（`wndhook.rs` 的 `WM_NCCALCSIZE`，保留原生 `WM_NCPAINT` 交给系统 / DWM 绘制；`glass.rs` 的 `DwmSetWindowAttribute` / `SetWindowCompositionAttribute`），不新增任何 DLL、运行库或安装文件，安装清单与注册表定义保持不变。
- 玻璃效果在 Windows 11（build ≥ 22621）使用 `DWM_SYSTEMBACKDROP_TYPE` 系统亚克力，在 Windows 10 1809 及以上使用 `SetWindowCompositionAttribute` 窗口模糊；透明合成依赖当前 wgpu 图形后端的交换链 alpha 能力（Vulkan 支持 `PreMultiplied`，DX12 仅 `Opaque`）。程序启动时自动探测，不可用时在「设置 → 外观」中禁用玻璃开关并说明原因，不影响其它功能。
- 窗口尺寸保存在 `%APPDATA%\SimplePicViewer\settings.json` 的 `window_w` / `window_h`（逻辑 points，0 表示尚无记录则使用默认约 1100×720 并居中）；最大化 / 全屏退出时不覆盖已保存的普通窗口尺寸。安装器不创建、不修改该文件。
