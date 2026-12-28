# 简单图片查看器 安装包打包说明

## 1. 目录结构

```
E:\0Projects\rust_projects\picviewer\
├── _target\release\
│   └── SimplePicViewer.exe          # 主程序（cargo build --release 产物；单文件，无 DLL、无 VC 运行库依赖）
├── dist\
│   ├── SimplePicViewer.exe
│   ├── 使用说明.txt
│   └── plugins\svg_decoder\         # 随包插件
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
约束：打包只在 `scripts\` 内新增文件；不改动 `src\`、`Cargo.toml` 等既有文件。

## 2. 命名对照

| 项 | 值 |
| --- | --- |
| 用户可见名（中文） | 简单图片查看器 |
| 技术标识（ASCII） | SimplePicViewer |
| 安装后 exe 文件名 | SimplePicViewer.exe |
| ProgID | SimplePicViewer.Image |
| 右键菜单文案 | 用简单图片查看器打开 |
| 默认安装目录 | `{autopf}\SimplePicViewer`（per-user，即 `%LocalAppData%\Programs\SimplePicViewer`） |
| 配置目录 | `%APPDATA%\SimplePicViewer\settings.json`（程序自身读写，安装脚本不创建） |
| 安装包输出 | `SimplePicViewer-Setup-0.1.0.exe` |

## 3. 一条命令出包

先确认主程序已构建出 `_target\release\SimplePicViewer.exe`，然后在项目根目录 `E:\0Projects\rust_projects\picviewer` 下：

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build.ps1
```

- 脚本先在 `PATH` 上找 `iscc.exe`，找不到再查下面的常见安装目录；
- 找到后直接编译 `scripts\SimplePicViewer.iss`，产物落到 `scripts\out\`；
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

Inno Setup 6 官网：https://jrsoftware.org/isdl.php （需用户自行安装，打包脚本不代装）。

## 5. 产物在哪

编译成功后，安装包位于：

```
E:\0Projects\rust_projects\picviewer\scripts\out\SimplePicViewer-Setup-0.1.0.exe
```

安装形态：**per-user**，免管理员；注册表全部写 `HKCU`，不写 `HKLM`。

## 6. 静默安装 / 卸载参数

### 静默安装

```powershell
SimplePicViewer-Setup-0.1.0.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP-
```

常用可选参数：

- `/DIR="自定义目录"`：覆盖默认安装目录；
- `/TASKS=desktopicon`：只勾选桌面快捷方式任务（不带则不建桌面图标）；
- `/LOG="install.log"`：写安装日志。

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
| `Software\SimplePicViewer\Capabilities` | `ApplicationName` | `SimplePicViewer` | 应用能力声明 |
| `Software\SimplePicViewer\Capabilities` | `ApplicationDescription` | `本机自用看图工具` | 能力描述 |
| `Software\SimplePicViewer\Capabilities` | `ApplicationIcon` | `"<exe>",0` | 能力图标 |
| `Software\SimplePicViewer\Capabilities\FileAssociations` | `.jpg` / `.jpeg` / `.png` / `.gif` / `.webp` / `.bmp` / `.tif` / `.tiff` / `.heic` / `.heif` / `.cr2` / `.nef` / `.arw` | `SimplePicViewer.Image` | 扩展名关联（13 个） |
| `Software\RegisteredApplications` | `SimplePicViewer` | `Software\SimplePicViewer\Capabilities` | 注册到「默认应用」 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer` | `(默认)` | `用简单图片查看器打开` | 右键菜单项 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer` | `Icon` | `"<exe>",0` | 右键项图标 |
| `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer\command` | `(默认)` | `"<exe>" "%1"` | 右键项命令 |
| `Software\Classes\.<扩展名>\OpenWithProgids`（上述 13 个扩展名各一条） | `SimplePicViewer.Image` | 空串 | 进入「打开方式」列表 |

### 7.2 卸载时清理

- `Software\Classes\SimplePicViewer.Image`（整键，含 `DefaultIcon`、`shell\open\command`）；
- `Software\SimplePicViewer\Capabilities`（整键，含 `FileAssociations`）；
- `Software\RegisteredApplications` 下的 `SimplePicViewer` 值；
- `Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer`（整键，含 `command`）；
- 各扩展名 `OpenWithProgids` 下的 `SimplePicViewer.Image` 值（只删本值，保留其他程序的条目）。

### 7.3 明确不写的位置

- **不写** `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\*\UserChoice`。
  Windows 对 `UserChoice` 的 `ProgId` 带哈希保护，第三方程序写入会被系统忽略或重置；默认程序归属交给系统「打开方式 / 默认应用」流程，与 `assoc.rs` 策略一致。脚本里也不提供任何尝试改写 `UserChoice` 的动作。

## 8. 打包前自检

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check_installer.ps1
```

该脚本静态比对 `SimplePicViewer.iss` 与 `src\assoc.rs`（ProgID / APP_KEY / 右键路径 / 动词 / 扩展名列表），检查注册表是否只写 HKCU、卸载标志是否齐全、是否夹带 `UserChoice` 写入。主程序尚未构建完成时，`[Files]` 源文件存在性一项标 `SKIP（构建中）`，不算 FAIL。全部通过时退出码 0，任一失败退出码 1。
