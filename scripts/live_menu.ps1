param(
    [string]$Exe = 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe',
    [string]$Img = '',
    [string]$Out = 'E:\0Projects\rust_projects\picviewer\docs\shots\第三阶段\shot.png',
    [string]$Steps = '',
    [switch]$FullScreen,
    [int]$X = 20,
    [int]$Y = 130,
    [int]$Settle = 1600,
    [int]$Gap = 450,
    [int]$WheelUp = 0,
    [int]$WheelDown = 0,
    [int]$WheelAtX = 700,
    [int]$WheelAtY = 430,
    [switch]$KeepOpen,
    [switch]$TabOnce,
    [string]$Extra = '',
    [string]$Log = ''
)

# 真机窗口交互 + 系统截屏（CopyFromScreen，不是程序内 --shot）。
# Steps 里用「窗口内相对坐标」描述鼠标动作，分号分隔：
#   r:x:y   右键单击      l:x:y   左键单击      m:x:y   移动指针      w:120   滚轮（120 上 / -120 下）
# 例：-Steps "r:700:420;l:880:560"

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class W2 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, int d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][W2]::SetProcessDPIAware()

$dir = Split-Path $Out -Parent
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }

Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep -Milliseconds 500
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

if ($Img -and (Test-Path $Img)) {
    $full = (Resolve-Path $Img).Path
    $argList = @('"' + $full + '"')
    if ($TabOnce) { $argList += '--tab-once' }
    if ($Extra) { $argList += $Extra }
    $proc = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru
} else {
    if ($Extra) {
        $proc = Start-Process -FilePath $Exe -ArgumentList $Extra -PassThru
    } else {
        $proc = Start-Process -FilePath $Exe -PassThru
    }
}

$h = [IntPtr]::Zero
for ($i = 0; $i -lt 60; $i++) {
    Start-Sleep -Milliseconds 250
    $proc.Refresh()
    if ($proc.HasExited) { throw "进程提前退出，exit=$($proc.ExitCode)" }
    $cand = [IntPtr]$proc.MainWindowHandle
    if ($cand -ne [IntPtr]::Zero) {
        $t = New-Object W2+RECT
        if ([W2]::GetWindowRect($cand, [ref]$t)) {
            if (($t.R - $t.L) -gt 600 -and ($t.B - $t.T) -gt 400) { $h = $cand; break }
        }
    }
}
if ($h -eq [IntPtr]::Zero) { throw '窗口没起来' }
Start-Sleep -Milliseconds $Settle

# 只挪位置、不改尺寸
$flags = [uint32](0x0001 -bor 0x0004)
[void][W2]::SetWindowPos($h, [IntPtr]::Zero, $X, $Y, 0, 0, $flags)
[void][W2]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 700

$r = New-Object W2+RECT
[void][W2]::GetWindowRect($h, [ref]$r)
$L = $r.L; $T = $r.T

if ($WheelUp -gt 0 -or $WheelDown -gt 0) {
    [void][W2]::SetCursorPos($L + $WheelAtX, $T + $WheelAtY)
    Start-Sleep -Milliseconds 250
    for ($i = 0; $i -lt $WheelUp; $i++) { [W2]::mouse_event(0x0800, 0, 0, 120, [UIntPtr]::Zero); Start-Sleep -Milliseconds 70 }
    for ($i = 0; $i -lt $WheelDown; $i++) { [W2]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero); Start-Sleep -Milliseconds 70 }
    Start-Sleep -Milliseconds 350
}

if ($Steps) {
    foreach ($s in ($Steps -split ';')) {
        $p = $s.Trim() -split ':'
        if ($p.Count -lt 2) { continue }
        # 每一步都按当前窗口位置换算（进入/退出全屏后窗口位置会变）
        [void][W2]::GetWindowRect($h, [ref]$r)
        $L = $r.L; $T = $r.T
        switch ($p[0]) {
            'm' {
                [void][W2]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds $Gap
            }
            'l' {
                [void][W2]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 200
                [W2]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 60
                [W2]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'r' {
                [void][W2]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 200
                [W2]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 60
                [W2]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'w' {
                [W2]::mouse_event(0x0800, 0, 0, [int]$p[1], [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'd' {
                # d:x1:y1:x2:y2  左键按下 → 分步移动 → 松开
                $sx = [int]$p[1]; $sy = [int]$p[2]; $ex = [int]$p[3]; $ey = [int]$p[4]
                [void][W2]::SetCursorPos($L + $sx, $T + $sy)
                Start-Sleep -Milliseconds 150
                [W2]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 100
                for ($k = 1; $k -le 10; $k++) {
                    [void][W2]::SetCursorPos($L + [int]($sx + ($ex - $sx) * $k / 10), $T + [int]($sy + ($ey - $sy) * $k / 10))
                    Start-Sleep -Milliseconds 25
                }
                Start-Sleep -Milliseconds 80
                [W2]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
        }
    }
}

Start-Sleep -Milliseconds 400
$proc.Refresh()
if ($proc.HasExited) { throw "进程已退出，exit=$($proc.ExitCode)" }
[void][W2]::GetWindowRect($h, [ref]$r)
$cw = $r.R - $r.L
$ch = $r.B - $r.T

if ($FullScreen) {
    $sw = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
    $sh = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
    $bmp = New-Object System.Drawing.Bitmap($sw, $sh)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen(0, 0, 0, 0, (New-Object System.Drawing.Size($sw, $sh)))
    $g.Dispose()
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "SHOT $Out  screen=${sw}x${sh}  window=${cw}x${ch} at ($($r.L),$($r.T))  pid=$($proc.Id)"
} else {
    $bmp = New-Object System.Drawing.Bitmap($cw, $ch)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
    $g.Dispose()
    $bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    "SHOT $Out  window=${cw}x${ch} at ($($r.L),$($r.T))  pid=$($proc.Id)"
}

if (-not $KeepOpen) {
    Start-Sleep -Milliseconds 200
    Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
    Start-Sleep -Milliseconds 500
    Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
}