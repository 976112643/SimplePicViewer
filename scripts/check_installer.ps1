# check_installer.ps1 — 静态自检脚本（只读文件，不写注册表、不执行安装包）。
#
# 比对 SimplePicViewer.iss 与 src\assoc.rs：
#   1. ProgID / APP_KEY / 菜单文案一致；
#   2. 右键项路径、ProgID 打开动词（open）、右键动词（APP_KEY）一致；
#   3. Capabilities FileAssociations 与 OpenWithProgids 的扩展名列表一致；
#   4. [Files] 引用的源文件真实存在（暂未构建完成的标 SKIP，不算 FAIL）；
#   5. 注册表只写 HKCU，每条注册项都有卸载清理标志；
#   6. 不带 UserChoice / FileExts 写入；
#   7. 必备分区段齐全。
#
# 退出码：0 = 无 FAIL（PASS/SKIP 均可）；1 = 存在 FAIL。

$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Definition
$projectRoot = Split-Path -Parent $scriptDir
$issPath  = Join-Path $scriptDir 'SimplePicViewer.iss'
$assocPath = Join-Path $projectRoot 'src\assoc.rs'
$versionPath = Join-Path $projectRoot 'VERSION'

$script:failCount = 0
$script:passCount = 0
$script:skipCount = 0

function Add-Check {
    param([bool]$Ok, [string]$Name, [string]$Detail = '')
    if ($Ok) {
        $script:passCount++
        Write-Host ("[PASS] {0}" -f $Name)
    } else {
        $script:failCount++
        Write-Host ("[FAIL] {0} {1}" -f $Name, $Detail)
    }
}

function Add-Skip {
    param([string]$Name, [string]$Detail = '')
    $script:skipCount++
    Write-Host ("[SKIP] {0} {1}" -f $Name, $Detail)
}

# ---- 0. 输入文件存在 ----
Add-Check (Test-Path -LiteralPath $issPath) '安装脚本存在' $issPath
Add-Check (Test-Path -LiteralPath $assocPath) 'assoc.rs 存在' $assocPath
if ($script:failCount -gt 0) {
    Write-Host ''
    Write-Host "自检结束：PASS $script:passCount，SKIP $script:skipCount，FAIL $script:failCount"
    exit 1
}

$assoc = Get-Content -LiteralPath $assocPath -Raw -Encoding UTF8
$iss   = Get-Content -LiteralPath $issPath -Raw -Encoding UTF8

# ---- 1. 解析 assoc.rs 权威定义 ----
function Get-Const {
    param([string]$Text, [string]$Name)
    $m = [regex]::Match($Text, ("pub const {0}: &str = ""([^""]+)""" -f $Name))
    if ($m.Success) { return $m.Groups[1].Value }
    return $null
}

$assocProgID = Get-Const $assoc 'PROGID'
$assocAppKey = Get-Const $assoc 'APP_KEY'
$assocMenu   = Get-Const $assoc 'MENU_LABEL'

$assocExts = New-Object System.Collections.Generic.List[string]
foreach ($gm in [regex]::Matches($assoc, 'exts:\s*&\[(.*?)\]')) {
    foreach ($em in [regex]::Matches($gm.Groups[1].Value, '"([a-z0-9]+)"')) {
        $assocExts.Add($em.Groups[1].Value)
    }
}
$assocExts = $assocExts | Sort-Object -Unique

Add-Check ($null -ne $assocProgID) 'assoc.rs 解析出 PROGID' "PROGID=$assocProgID"
Add-Check ($null -ne $assocAppKey) 'assoc.rs 解析出 APP_KEY' "APP_KEY=$assocAppKey"
Add-Check ($null -ne $assocMenu)   'assoc.rs 解析出 MENU_LABEL' "MENU_LABEL=$assocMenu"
Add-Check ($assocExts.Count -gt 0) 'assoc.rs 解析出扩展名列表' ($assocExts -join ', ')

# ---- 2. 解析 iss 里的 #define ----
function Get-IssDefine {
    param([string]$Text, [string]$Name)
    $m = [regex]::Match($Text, ("#define\s+{0}\s+""([^""]+)""" -f $Name))
    if ($m.Success) { return $m.Groups[1].Value }
    return $null
}

$issAppName = Get-IssDefine $iss 'AppName'
$issProgID  = Get-IssDefine $iss 'ProgID'
$issAppKey  = Get-IssDefine $iss 'AppKey'
$issMenu    = Get-IssDefine $iss 'MenuLabel'
$issAppExe  = Get-IssDefine $iss 'AppExe'
$issAppVersion = Get-IssDefine $iss 'AppVersion'

Add-Check ($issAppName -eq '简单图片查看器') '安装显示名（AppName）正确' "AppName=$issAppName"
Add-Check ($issProgID -eq $assocProgID) 'ProgID 一致' "iss=$issProgID assoc=$assocProgID"
Add-Check ($issAppKey -eq $assocAppKey) 'APP_KEY 一致' "iss=$issAppKey assoc=$assocAppKey"
Add-Check ($issMenu   -eq $assocMenu)   '菜单文案一致' "iss=$issMenu assoc=$assocMenu"
Add-Check ($issAppExe -eq 'SimplePicViewer.exe') '安装后 exe 文件名正确' "AppExe=$issAppExe"

# 展开 #define 宏，便于路径/值名比对（只做静态文本替换，不编译）
$issExpanded = $iss
$issExpanded = $issExpanded -replace [regex]::Escape('{#ProgID}'),  $issProgID
$issExpanded = $issExpanded -replace [regex]::Escape('{#AppKey}'),  $issAppKey
$issExpanded = $issExpanded -replace [regex]::Escape('{#MenuLabel}'), $issMenu
$issExpanded = $issExpanded -replace [regex]::Escape('{#AppExe}'),   $issAppExe
$issExpanded = $issExpanded -replace [regex]::Escape('{#AppVersion}'), [string]$issAppVersion

# ---- 3. 拆分 iss 活跃行（只去掉分号开头的注释行；行内 ; 是字段分隔符，不能截） ----
$issLines = $issExpanded -split "`r?`n" | ForEach-Object {
    $line = $_
    if ($line.TrimStart().StartsWith(';')) { return $null }
    return $line
} | Where-Object { $_ -and $_.Trim() -ne '' }

# ---- 4. 必备分区段 ----
$requiredSections = @('[Setup]', '[Languages]', '[Tasks]', '[Files]', '[Icons]', '[Registry]', '[Run]', '[UninstallDelete]')
foreach ($sec in $requiredSections) {
    Add-Check ($iss -match [regex]::Escape($sec)) "分区段存在 $sec"
}

# ---- 4b. 安装目录 / 输出名 ----
Add-Check ($issExpanded -match [regex]::Escape("DefaultDirName={autopf}\$issAppKey")) '默认安装目录为 {autopf}\<APP_KEY>'

# ---- 4c. 版本号：VERSION（日期 + 当日版数）为唯一来源，安装包/脚本/Cargo/文档保持一致 ----
$version = ''
if (Test-Path -LiteralPath $versionPath) {
    $version = (Get-Content -LiteralPath $versionPath -Raw -Encoding UTF8).Trim()
}
$verOk = $version -match '^\d{8}\d{2}$'
Add-Check $verOk 'VERSION 为「YYYYMMDDNN」格式（8 位日期 + 2 位当日版数）' "VERSION=$version"
Add-Check ($null -ne $issAppVersion -and $issAppVersion -eq $version) '安装脚本 AppVersion 与 VERSION 一致' "iss=$issAppVersion VERSION=$version"
Add-Check ($issExpanded -match [regex]::Escape("OutputBaseFilename=SimplePicViewer-Setup-$version")) '安装包输出名使用日期 + 当日版数' "SimplePicViewer-Setup-$version.exe"

$cargoPath = Join-Path $projectRoot 'Cargo.toml'
if ($verOk -and (Test-Path -LiteralPath $cargoPath)) {
    $cargoText = Get-Content -LiteralPath $cargoPath -Raw -Encoding UTF8
    $dateSemver = '{0}.{1}.{2}' -f $version.Substring(0, 4), $version.Substring(4, 2), $version.Substring(6, 2)
    $cargoVer = [regex]::Match($cargoText, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    Add-Check ($cargoVer -eq $dateSemver) 'Cargo.toml 版本与日期等价 semver 一致' "Cargo.toml=$cargoVer 期望=$dateSemver"
}
if ($verOk) {
    $usagePath = Join-Path $projectRoot 'dist\使用说明.txt'
    $usageOk = (Test-Path -LiteralPath $usagePath) -and ((Get-Content -LiteralPath $usagePath -Raw -Encoding UTF8) -match ('^简单图片查看器\s+' + [regex]::Escape($version)))
    Add-Check $usageOk '使用说明首行版本与 VERSION 一致' "VERSION=$version"
    $readmePath = Join-Path $projectRoot 'README.md'
    if (Test-Path -LiteralPath $readmePath) {
        $readmeText = Get-Content -LiteralPath $readmePath -Raw -Encoding UTF8
        $badgeVersion = $version -replace '-', '--'
        Add-Check ($readmeText -match ('version-' + [regex]::Escape($badgeVersion) + '-')) 'README 版本徽章与 VERSION 一致'
        Add-Check ($readmeText.Contains("SimplePicViewer-Setup-$version.exe")) 'README 安装包文件名与 VERSION 一致'
    }
    $packDocPath = Join-Path $scriptDir 'README-打包.md'
    if (Test-Path -LiteralPath $packDocPath) {
        $packDocText = Get-Content -LiteralPath $packDocPath -Raw -Encoding UTF8
        Add-Check ($packDocText.Contains("SimplePicViewer-Setup-$version.exe")) '打包说明安装包文件名与 VERSION 一致'
    }
}

# ---- 5. 解析注册表活跃行 ----
$regLines = $issLines | Where-Object { $_ -match 'Root:\s*(HKCU|HKLM)' }
Add-Check ($regLines.Count -gt 0) '解析到 [Registry] 注册项' "共 $($regLines.Count) 条"

$hkmlCount = 0
$noUninstallFlag = New-Object System.Collections.Generic.List[string]
$regEntries = New-Object System.Collections.Generic.List[object]

foreach ($line in $regLines) {
    $root = [regex]::Match($line, 'Root:\s*(HKCU|HKLM)').Groups[1].Value
    $sub  = [regex]::Match($line, 'Subkey:\s*"([^"]*)"').Groups[1].Value
    $vn   = [regex]::Match($line, 'ValueName:\s*"([^"]*)"').Groups[1].Value
    $flags = [regex]::Match($line, 'Flags:\s*(.*)$').Groups[1].Value
    if ($root -eq 'HKLM') { $hkmlCount++ }
    if ($flags -notmatch 'uninsdeletekey' -and $flags -notmatch 'uninsdeletevalue') {
        $noUninstallFlag.Add($sub)
    }
    $regEntries.Add([pscustomobject]@{ Root = $root; Subkey = $sub; ValueName = $vn; Flags = $flags; Raw = $line })
}

Add-Check ($hkmlCount -eq 0) '注册表未写 HKLM' "HKLM 条数=$hkmlCount"
Add-Check ($noUninstallFlag.Count -eq 0) '每条注册项都带卸载清理标志' ($noUninstallFlag -join ' | ')

# ---- 6. 关键键路径 ----
$progIdPath  = "Software\Classes\$assocProgID"
$capsPath    = "Software\$assocAppKey\Capabilities"
$menuPath    = "Software\Classes\SystemFileAssociations\image\shell\$assocAppKey"
$openCmdPath = "$progIdPath\shell\open\command"
$menuCmdPath = "$menuPath\command"

Add-Check ($regEntries.Subkey -contains $progIdPath)        'ProgID 本体键存在' $progIdPath
Add-Check ($regEntries.Subkey -contains "$progIdPath\DefaultIcon") 'ProgID DefaultIcon 键存在'
Add-Check ($regEntries.Subkey -contains $openCmdPath)       'ProgID 打开动词 open 命令存在' $openCmdPath
Add-Check ($regEntries.Subkey -contains $capsPath)          'Capabilities 键存在' $capsPath
Add-Check ($regEntries.Subkey -contains "$capsPath\FileAssociations") 'FileAssociations 键存在'
Add-Check ($regEntries.Subkey -contains $menuPath)          '右键项路径存在' $menuPath
Add-Check ($regEntries.Subkey -contains $menuCmdPath)      '右键项 command 键存在' $menuCmdPath
Add-Check ($regEntries.Subkey -contains 'Software\RegisteredApplications') 'RegisteredApplications 键存在'

# 右键动词 = APP_KEY（SystemFileAssociations\image\shell\<AppKey>）
Add-Check ($iss -match [regex]::Escape("SystemFileAssociations\image\shell\$assocAppKey")) '右键动词与 APP_KEY 一致'

# ---- 7. 扩展名列表比对 ----
$fileAssocExts = $regEntries |
    Where-Object { $_.Subkey -eq "$capsPath\FileAssociations" } |
    ForEach-Object { [regex]::Match($_.ValueName, '^\.([a-z0-9]+)$').Groups[1].Value } |
    Where-Object { $_ } | Sort-Object -Unique

$openWithExts = $regEntries |
    ForEach-Object {
        $parts = $_.Subkey -split '\\'
        if ($parts.Count -eq 4 -and $parts[0] -eq 'Software' -and $parts[1] -eq 'Classes' -and $parts[3] -eq 'OpenWithProgids') {
            $parts[2].TrimStart('.')
        }
    } |
    Where-Object { $_ } | Sort-Object -Unique

Add-Check (($fileAssocExts -join ',') -eq ($assocExts -join ',')) 'FileAssociations 扩展名与 assoc.rs 一致' ("iss=" + ($fileAssocExts -join ',') + " assoc=" + ($assocExts -join ','))
Add-Check (($openWithExts -join ',') -eq ($assocExts -join ',')) 'OpenWithProgids 扩展名与 assoc.rs 一致' ("iss=" + ($openWithExts -join ',') + " assoc=" + ($assocExts -join ','))
Add-Check (($fileAssocExts -join ',') -eq ($openWithExts -join ',')) 'FileAssociations 与 OpenWithProgids 扩展名一致'

# ---- 8. 不写 UserChoice / FileExts ----
$forbidden = $issLines | Where-Object { $_ -match 'UserChoice|FileExts' }
Add-Check ($forbidden.Count -eq 0) '未写入 UserChoice / FileExts' (($forbidden | ForEach-Object { $_.Trim() }) -join ' | ')

# ---- 9. PrivilegesRequired=lowest ----
Add-Check ($iss -match 'PrivilegesRequired=lowest') 'per-user 安装（PrivilegesRequired=lowest）'

# ---- 9b. 默认应用任务 / 引导入口 ----
Add-Check ($iss -match 'Name:\s*"defaultapp"') '默认勾选任务 defaultapp 存在'
Add-Check ($iss -match 'Parameters:\s*"--assoc-dialog"') '[Run] 通过 --assoc-dialog 打开默认应用引导'
Add-Check ($iss -match 'ChangesAssociations=yes') '安装器设置 ChangesAssociations=yes 刷新 Shell 关联列表'
Add-Check ($iss -match 'Subkey:\s*"Software\\\{#AppKey\}"') '安装器登记 Software\<APP_KEY> 整键并在卸载时清理'
Add-Check ($iss -match 'DefaultAppSelected') '[Run] 勾选默认应用任务时不重复启动第二个主程序'

# ---- 10. [Files] 源文件存在性；暂未构建完成的标 SKIP，不算 FAIL ----
$fileLines = $issLines | Where-Object { $_ -match 'Source:\s*"' }
$existingFiles = New-Object System.Collections.Generic.List[string]
$missingFiles = New-Object System.Collections.Generic.List[string]
foreach ($fl in $fileLines) {
    $src = [regex]::Match($fl, 'Source:\s*"([^"]+)"').Groups[1].Value
    $resolved = Join-Path $scriptDir ($src -replace '/', '\')
    if ($resolved -match '[*?]') {
        # 通配符来源（如 plugins\*）：目录存在且确实有文件才算存在
        $parent = Split-Path -Path $resolved -Parent
        $hasFile = (Test-Path -LiteralPath $parent) -and
                   ($null -ne (Get-ChildItem -LiteralPath $parent -Recurse -File -ErrorAction SilentlyContinue | Select-Object -First 1))
        if ($hasFile) { $existingFiles.Add($src) } else { $missingFiles.Add("$src -> $resolved") }
    } elseif (Test-Path -LiteralPath $resolved) {
        $existingFiles.Add($src)
    } else {
        $missingFiles.Add("$src -> $resolved")
    }
}
if ($missingFiles.Count -eq 0) {
    Add-Check $true '[Files] 引用源文件全部存在' ($existingFiles -join ' | ')
} else {
    Add-Skip '[Files] 源文件存在性' ('跳过（构建中），暂未找到：' + ($missingFiles -join ' | '))
}

# ---- 10b. 随包插件（PSD 解码插件）打包与元数据 ----
$psdDir  = Join-Path $projectRoot 'dist\plugins\psd_decoder'
$psdToml = Join-Path $psdDir 'plugin.toml'
$psdDll  = Join-Path $psdDir 'psd_decoder.dll'
Add-Check ($iss -match [regex]::Escape('Source: "..\dist\plugins\psd_decoder\plugin.toml"')) '安装清单显式包含 psd_decoder\plugin.toml'
Add-Check ($iss -match [regex]::Escape('Source: "..\dist\plugins\psd_decoder\psd_decoder.dll"')) '安装清单显式包含 psd_decoder\psd_decoder.dll'
Add-Check ($iss -match [regex]::Escape('Type: dirifempty; Name: "{app}\plugins\psd_decoder"')) '卸载清理包含 psd_decoder 空目录'
Add-Check (Test-Path -LiteralPath $psdToml) 'PSD 插件 plugin.toml 存在' $psdToml
Add-Check (Test-Path -LiteralPath $psdDll) 'PSD 插件 psd_decoder.dll 存在' $psdDll
if (Test-Path -LiteralPath $psdToml) {
    $tomlText = Get-Content -LiteralPath $psdToml -Raw -Encoding UTF8
    $metaOk = ($tomlText -match 'id\s*=\s*"psd_decoder"') -and
              ($tomlText -match 'kind\s*=\s*"decoder"') -and
              ($tomlText -match 'api_version\s*=\s*1') -and
              ($tomlText -match 'entry\s*=\s*"psd_decoder\.dll"') -and
              ($tomlText -match '"psd"') -and ($tomlText -match '"psb"')
    Add-Check $metaOk 'PSD 插件 plugin.toml 元数据完整（id/kind/api/entry/psd+psb）'
}

# ---- 11. 卸载覆盖：注册段写入的每个键/值都在清理范围内 ----
# uninsdeletekey 覆盖整棵子键；uninsdeletevalue 覆盖本值。
$progIdEntry = $regEntries | Where-Object { $_.Subkey -eq $progIdPath } | Select-Object -First 1
$capsEntry   = $regEntries | Where-Object { $_.Subkey -eq $capsPath } | Select-Object -First 1
$menuEntry   = $regEntries | Where-Object { $_.Subkey -eq $menuPath } | Select-Object -First 1
$regAppEntry = $regEntries | Where-Object { $_.Subkey -eq 'Software\RegisteredApplications' -and $_.ValueName -eq $assocAppKey } | Select-Object -First 1

Add-Check ($null -ne $progIdEntry -and $progIdEntry.Flags -match 'uninsdeletekey') '卸载清理：ProgID 整键删除'
Add-Check ($null -ne $capsEntry   -and $capsEntry.Flags   -match 'uninsdeletekey') '卸载清理：Capabilities 整键删除'
Add-Check ($null -ne $menuEntry   -and $menuEntry.Flags   -match 'uninsdeletekey') '卸载清理：右键项整键删除'
Add-Check ($null -ne $regAppEntry -and $regAppEntry.Flags -match 'uninsdeletevalue') '卸载清理：RegisteredApplications 值删除'

$openWithNoClean = $regEntries |
    Where-Object { $_.Subkey -match 'OpenWithProgids$' -and $_.Flags -notmatch 'uninsdeletevalue' }
Add-Check ($null -eq $openWithNoClean) '卸载清理：OpenWithProgids 值删除'

# ---- 汇总 ----
Write-Host ''
Write-Host "自检结束：PASS $script:passCount，SKIP $script:skipCount，FAIL $script:failCount"
if ($script:failCount -gt 0) { exit 1 }
exit 0
