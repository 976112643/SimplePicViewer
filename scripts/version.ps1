# version.ps1 — 维护「日期 + 当日版数」版本号（格式 YYYYMMDDNN，如 2026123003）。
#
# 用法：
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\version.ps1 -Show
#       输出当前 VERSION 文件内容（只读）。
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\version.ps1 -Bump
#       按当前日期自动递增版本号，并同步 Cargo.toml、Inno 脚本、README、打包说明与使用说明，
#       最后输出新版本号。
#
# 递增规则：
#   - VERSION 的日期不是今天（或文件不存在/格式无效）：重置为「今天日期 + 01」；
#   - VERSION 日期是今天：当日版数 +1（如 2026123003 → 2026123004）。
#
# 说明：Cargo.toml 的 package version 受 semver 限制，写入与日期等价的
#       合法形式 YYYY.MM.DD；完整「日期 + 当日版数」（YYYYMMDDNN）以根目录 VERSION 为准。

param(
    [switch]$Bump,
    [switch]$Show
)

$ErrorActionPreference = 'Stop'

$scriptDir   = Split-Path -Parent $MyInvocation.MyCommand.Definition
$projectRoot = Split-Path -Parent $scriptDir
$versionPath = Join-Path $projectRoot 'VERSION'
$utf8NoBom   = New-Object System.Text.UTF8Encoding($false)

function Read-Text([string]$Path) {
    return [System.IO.File]::ReadAllText($Path, [System.Text.Encoding]::UTF8)
}
function Write-Text([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, $utf8NoBom)
}

$current = ''
if (Test-Path -LiteralPath $versionPath) {
    $current = (Read-Text $versionPath).Trim()
}

$m = [regex]::Match($current, '^(\d{8})(\d{2})$')
if (-not $m.Success) {
    # 兼容旧格式 YYYYMMDD-N，下一次递增起统一输出 YYYYMMDDNN
    $m = [regex]::Match($current, '^(\d{8})-([1-9]\d*)$')
}
if (-not $m.Success) {
    $current = ''
    $curDate = ''
    $curBuild = 0
} else {
    $curDate = $m.Groups[1].Value
    $curBuild = [int]$m.Groups[2].Value
}

if ($Show -and -not $Bump) {
    if ($current -eq '') {
        Write-Host 'VERSION 文件缺失或格式无效（应为 YYYYMMDDNN）'
        exit 1
    }
    Write-Output $current
    exit 0
}

if (-not $Bump) {
    Write-Host '请指定 -Show 或 -Bump'
    exit 2
}

$today = Get-Date -Format 'yyyyMMdd'
if ($curDate -eq $today) {
    if ($curBuild -ge 99) {
        Write-Host '当日版本数已达上限（99），无法继续递增'
        exit 1
    }
    $newVersion = '{0}{1:00}' -f $today, ($curBuild + 1)
} else {
    $newVersion = '{0}01' -f $today
}

Write-Text $versionPath ($newVersion + "`n")

# 1) Cargo.toml 的 package version：日期等价 semver（如 2026.12.30）
$cargoPath = Join-Path $projectRoot 'Cargo.toml'
if (Test-Path -LiteralPath $cargoPath) {
    $semver = '{0}.{1}.{2}' -f $today.Substring(0, 4), $today.Substring(4, 2), $today.Substring(6, 2)
    $cargo = Read-Text $cargoPath
    $cargo = [regex]::Replace($cargo, '(?m)^version\s*=\s*"[^"]+"', ('version = "' + $semver + '"'))
    Write-Text $cargoPath $cargo
}

# 2) Inno Setup 脚本：注释版本、#define AppVersion 默认值与输出文件名
$issPath = Join-Path $scriptDir 'SimplePicViewer.iss'
if (Test-Path -LiteralPath $issPath) {
    $iss = Read-Text $issPath
    $iss = [regex]::Replace($iss, '(?m)^; 简单图片查看器\s+[^\r\n]*?\s+—\s+Inno Setup 安装脚本\s*$', ('; 简单图片查看器 ' + $newVersion + ' — Inno Setup 安装脚本'))
    $iss = [regex]::Replace($iss, '(?m)^#define\s+AppVersion\s+"[^"]+"\s*$', ('#define AppVersion "' + $newVersion + '"'))
    $iss = [regex]::Replace($iss, '(?m)^OutputBaseFilename=.*$', 'OutputBaseFilename=SimplePicViewer-Setup-{#AppVersion}')
    Write-Text $issPath $iss
}

# 3) dist\使用说明.txt：首行标题版本
$usagePath = Join-Path $projectRoot 'dist\使用说明.txt'
if (Test-Path -LiteralPath $usagePath) {
    $usage = Read-Text $usagePath
    $usage = [regex]::Replace($usage, '(?m)\A简单图片查看器\s+[^\r\n]*', ('简单图片查看器  ' + $newVersion))
    Write-Text $usagePath $usage
}

# 4) README.md 与 scripts\README-打包.md：徽章版本与安装包示例文件名
$readmePath = Join-Path $projectRoot 'README.md'
if (Test-Path -LiteralPath $readmePath) {
    $readme = Read-Text $readmePath
    # Shields 静态徽章用 `-` 分隔 label/message/color，版本号自身的 `-` 必须转义为 `--`
    $badgeVersion = $newVersion -replace '-', '--'
    $readme = [regex]::Replace($readme, 'version-[0-9A-Za-z.-]+-(?=[0-9A-Fa-f]{6}\?)', ('version-' + $badgeVersion + '-'))
    $readme = [regex]::Replace($readme, 'SimplePicViewer-Setup-[0-9A-Za-z.-]+\.exe', ('SimplePicViewer-Setup-' + $newVersion + '.exe'))
    Write-Text $readmePath $readme
}
$packDocPath = Join-Path $scriptDir 'README-打包.md'
if (Test-Path -LiteralPath $packDocPath) {
    $packDoc = Read-Text $packDocPath
    $packDoc = [regex]::Replace($packDoc, 'SimplePicViewer-Setup-[0-9A-Za-z.-]+\.exe', ('SimplePicViewer-Setup-' + $newVersion + '.exe'))
    Write-Text $packDocPath $packDoc
}

Write-Output $newVersion
exit 0