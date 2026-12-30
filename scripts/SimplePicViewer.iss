; =============================================================================
; 简单图片查看器 2026123101 — Inno Setup 安装脚本
;
; 版本号由仓库根目录 VERSION 统一维护（日期 + 当日版数，由 scripts\version.ps1 自动递增并
; 同步本脚本的 AppVersion 默认值）；build.ps1 也可用 /DAppVersion=... 在编译期覆盖。
;
; 安装形态：per-user（免管理员），默认装到 {autopf}\SimplePicViewer，
; 注册表全部写入 HKCU，不碰 HKLM。
;
; 注册表键名 / 值名 / 动词 / 菜单文案 / 扩展名列表一律以 src\assoc.rs 为准，
; 本脚本不得自行编造键名；修改前先改 assoc.rs，再同步本脚本与 check_installer.ps1。
;
; 说明：本脚本【不】写 HKCU\...\Explorer\FileExts\*\UserChoice。
; Windows 对 UserChoice 的 ProgId 带哈希保护，第三方程序写入会被系统忽略或重置；
; 默认程序归属交给系统「默认应用」设置页（与 assoc.rs 策略一致）。
; 安装完成后默认勾选的可选任务 `defaultapp` 会启动主程序的 `--assoc-dialog`：
; 登记全部图片格式并打开默认应用引导卡片，同时拉起系统「默认应用」设置页，由用户亲自确认。
; =============================================================================

#define AppName "简单图片查看器"
#ifndef AppVersion
#define AppVersion "2026123101"
#endif
#define AppExe "SimplePicViewer.exe"
#define ProgID "SimplePicViewer.Image"
#define AppKey "SimplePicViewer"
#define MenuLabel "用简单图片查看器打开"

; 编译期断言：主程序缺失直接 #error，不出空壳安装包。
#if !FileExists("..\_target\release\SimplePicViewer.exe")
  #error "缺少主程序 ..\_target\release\SimplePicViewer.exe：请先 cargo build --release 后再用 iscc 编译。"
#endif

[Setup]
; 固定 AppId，保证升级/卸载认到同一程序
AppId={{9C4E2A71-6F3B-4D82-A5C9-1E7B6D3F0824}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppName}
; per-user 安装：最低权限，不请求管理员，卸载信息写 HKCU
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#AppKey}
DefaultGroupName={#AppName}
DisableDirPage=auto
DisableProgramGroupPage=yes
; 安装程序自身图标 + 卸载列表图标 + 安装目录内随包图标（三处同一套 assets\icon.ico）
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\icon.ico
OutputDir=out
OutputBaseFilename=SimplePicViewer-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; 覆盖升级时若主程序仍在运行，由安装器通过 Restart Manager 关闭并继续安装
CloseApplications=yes
; 安装/卸载后通知 Shell 刷新「打开方式」列表与右键菜单（只做刷新，不改默认应用）
ChangesAssociations=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "chinesesimp"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
; 默认勾选：安装完成后引导到系统「默认应用」设置，由用户确认默认图片查看器
Name: "defaultapp"; Description: "将简单图片查看器设为默认图片查看器（安装完成后打开系统默认应用设置）"; GroupDescription: "默认打开方式:"
Name: "desktopicon"; Description: "在桌面创建快捷方式"; GroupDescription: "附加图标:"
Name: "launchicon"; Description: "安装完成后启动简单图片查看器"; GroupDescription: "其它:"

[Files]
; 单文件 exe，无附带 DLL、无 VC 运行库依赖（Rust + MSVC 静态 CRT）
Source: "..\_target\release\SimplePicViewer.exe"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\dist\使用说明.txt"; DestDir: "{app}"; Flags: ignoreversion
; 开源协议（MIT），随安装目录附带
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
; 应用图标（与 exe 资源内嵌图标同一套），供快捷方式与卸载项引用
Source: "..\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion
; 随包插件：按清单显式安装（SVG / PSD 解码插件），卸载只删随包文件与空目录，用户自行添加的插件保留
Source: "..\dist\plugins\svg_decoder\plugin.toml"; DestDir: "{app}\plugins\svg_decoder"; Flags: ignoreversion
Source: "..\dist\plugins\svg_decoder\svg_decoder.dll"; DestDir: "{app}\plugins\svg_decoder"; Flags: ignoreversion
Source: "..\dist\plugins\psd_decoder\plugin.toml"; DestDir: "{app}\plugins\psd_decoder"; Flags: ignoreversion
Source: "..\dist\plugins\psd_decoder\psd_decoder.dll"; DestDir: "{app}\plugins\psd_decoder"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"
Name: "{group}\卸载 {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

; -----------------------------------------------------------------------------
; 注册表注册段（全部 HKCU）。键名与值名对应 src\assoc.rs 的 register()：
;   1) ProgID 本体（默认值 / FriendlyTypeName / DefaultIcon / shell\open\command）
;   2) Application 的 Capabilities（ApplicationName / ApplicationDescription /
;      ApplicationIcon / FileAssociations）
;   3) RegisteredApplications
;   4) 右键项 SystemFileAssociations\image\shell\<AppKey>
;   5) 各扩展名 OpenWithProgids（只加自己的 ProgID 值，不写默认值、不碰 UserChoice）
; Flags 说明：uninsdeletekey 卸载时整棵子键删除；uninsdeletevalue 只删本值。
; -----------------------------------------------------------------------------
[Registry]
; 1) ProgID 本体 —— Software\Classes\SimplePicViewer.Image
Root: HKCU; Subkey: "Software\Classes\{#ProgID}"; ValueType: string; ValueName: ""; ValueData: "图片"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#ProgID}"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "图片"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\{#ProgID}\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"",0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#ProgID}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Flags: uninsdeletekey

; 2) Capabilities —— Software\SimplePicViewer\Capabilities
Root: HKCU; Subkey: "Software\{#AppKey}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "简单图片查看器"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "轻量图片查看器，支持大图流畅缩放与常用编辑"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: """{app}\{#AppExe}"",0"; Flags: uninsdeletekey
; FileAssociations：扩展名 -> ProgID（扩展名列表与 assoc.rs FORMAT_GROUPS 一致）
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpg"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpeg"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".png"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".gif"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".bmp"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tif"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".tiff"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".heic"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".heif"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".cr2"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".nef"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".arw"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".psd"; ValueData: "{#ProgID}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#AppKey}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".psb"; ValueData: "{#ProgID}"; Flags: uninsdeletekey

; 3) RegisteredApplications —— Software\RegisteredApplications
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppKey}"; ValueData: "Software\{#AppKey}\Capabilities"; Flags: uninsdeletevalue

; 4) 右键项 —— Software\Classes\SystemFileAssociations\image\shell\SimplePicViewer
Root: HKCU; Subkey: "Software\Classes\SystemFileAssociations\image\shell\{#AppKey}"; ValueType: string; ValueName: ""; ValueData: "{#MenuLabel}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\SystemFileAssociations\image\shell\{#AppKey}"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"",0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\SystemFileAssociations\image\shell\{#AppKey}\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Flags: uninsdeletekey

; 5) OpenWithProgids：每个扩展名一条，值名=ProgID、值为空串；只删本值，不清空他人项
Root: HKCU; Subkey: "Software\Classes\.jpg\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.jpeg\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.png\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.gif\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.webp\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.bmp\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.tif\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.tiff\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.heic\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.heif\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.cr2\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.nef\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.arw\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.psd\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\.psb\OpenWithProgids"; ValueType: string; ValueName: "{#ProgID}"; ValueData: ""; Flags: uninsdeletevalue

[Run]
; 默认勾选的任务：打开主程序的默认应用引导卡片，并自动拉起系统「默认应用」设置页。
; 该任务勾选时不再重复启动第二个主程序实例（同一窗口已打开）。
Filename: "{app}\{#AppExe}"; Parameters: "--assoc-dialog"; Description: "将简单图片查看器设为默认图片查看器"; Tasks: defaultapp; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#AppExe}"; Description: "启动简单图片查看器"; Tasks: launchicon; Check: not DefaultAppSelected; Flags: nowait postinstall skipifsilent

; 卸载时清理安装目录（仅删空目录，用户自行放入的文件/插件保留）；注册表项由 [Registry] 的 uninsdelete* 清理。
[UninstallDelete]
Type: dirifempty; Name: "{app}\plugins\svg_decoder"
Type: dirifempty; Name: "{app}\plugins\psd_decoder"
Type: dirifempty; Name: "{app}\plugins"
Type: dirifempty; Name: "{app}"

[Code]
function DefaultAppSelected(): Boolean;
begin
  Result := WizardIsTaskSelected('defaultapp');
end;
