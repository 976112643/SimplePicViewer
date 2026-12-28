param(
    [string]$Exe = 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe',
    [string]$Img = '',
    [string]$Out = '',
    [string]$Steps = '',
    [int]$X = 20,
    [int]$Y = 130,
    [int]$Settle = 2600,
    [int]$Gap = 450,
    [switch]$FullScreen,
    [switch]$Client,
    [switch]$KeepOpen,
    [string]$Log = '',
    [string]$Extra = ''
)

# 真机窗口交互探针（第六阶段验证用）。
# 与 live_menu.ps1 的区别：
# - 每一步后打印窗口 RECT，便于断言原生拖动 / 缩放 / 最大化；
# - 支持 press（按下停留再松开，模拟真人点击）、dbl（双击）、d（用 mouse_event 相对移动，能驱动系统原生移动/缩放循环）。
# 坐标均为「窗口内相对坐标」。动作：
#   m:x:y       移动指针
#   l:x:y       左键单击（按下停留 90ms 再松开）
#   r:x:y       右键单击
#   press:x:y:ms  左键按下停留 ms 毫秒再松开（停在原地）
#   dbl:x:y     左键双击
#   d:x1:y1:x2:y2:steps:stepMs  左键按下 → 相对移动 (dx,dy) 分步 → 松开
#   w:delta     滚轮
#   shot:name   截当前窗口到 -Out 同目录（不结束）
#   wait:ms     等待

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class P6 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, int d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
}
'@
[void][P6]::SetProcessDPIAware()

$dir = if ($Out) { Split-Path $Out -Parent } else { 'E:\0Projects\rust_projects\picviewer\docs\shots\第六阶段' }
if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
if ($Log) { Set-Content -LiteralPath $Log -Value '' -Encoding UTF8 }

function LogLine([string]$s) {
    Write-Output $s
    if ($Log) { Add-Content -LiteralPath $Log -Value $s -Encoding UTF8 }
}

Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep -Milliseconds 400
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

$argList = @()
if ($Img -and (Test-Path $Img)) { $argList += '"' + (Resolve-Path $Img).Path + '"' }
if ($Extra) { $argList += $Extra }
if ($argList.Count -gt 0) {
    $proc = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru
} else {
    $proc = Start-Process -FilePath $Exe -PassThru
}

$h = [IntPtr]::Zero
for ($i = 0; $i -lt 80; $i++) {
    Start-Sleep -Milliseconds 250
    $proc.Refresh()
    if ($proc.HasExited) { throw "进程提前退出，exit=$($proc.ExitCode)" }
    $cand = [IntPtr]$proc.MainWindowHandle
    if ($cand -ne [IntPtr]::Zero) {
        $t = New-Object P6+RECT
        if ([P6]::GetWindowRect($cand, [ref]$t)) {
            if (($t.R - $t.L) -gt 600 -and ($t.B - $t.T) -gt 400) { $h = $cand; break }
        }
    }
}
if ($h -eq [IntPtr]::Zero) { throw '窗口没起来' }
Start-Sleep -Milliseconds $Settle

# 只挪位置、不改尺寸
$flags = [uint32](0x0001 -bor 0x0004)
[void][P6]::SetWindowPos($h, [IntPtr]::Zero, $X, $Y, 0, 0, $flags)
[void][P6]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 600

function Get-Rect() {
    $r = New-Object P6+RECT
    [void][P6]::GetWindowRect($h, [ref]$r)
    return $r
}
function Cap-Shot([string]$path) {
    $r = Get-Rect
    $cw = $r.R - $r.L; $ch = $r.B - $r.T
    if ($FullScreen) {
        $sw = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Width
        $sh = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.Height
        $bmp = New-Object System.Drawing.Bitmap($sw, $sh)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen(0, 0, 0, 0, (New-Object System.Drawing.Size($sw, $sh)))
    } elseif ($Client) {
        $rc = New-Object P6+RECT
        [void][P6]::GetClientRect($h, [ref]$rc)
        $pt = New-Object P6+POINT
        [P6]::ClientToScreen($h, [ref]$pt)
        $cw = $rc.R - $rc.L; $ch = $rc.B - $rc.T
        $bmp = New-Object System.Drawing.Bitmap($cw, $ch)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($pt.X, $pt.Y, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
    } else {
        $bmp = New-Object System.Drawing.Bitmap($cw, $ch)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
    }
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}

$r0 = Get-Rect
LogLine ("START rect=({0},{1})-({2},{3}) {4}x{5} pid={6}" -f $r0.L, $r0.T, $r0.R, $r0.B, ($r0.R - $r0.L), ($r0.B - $r0.T), $proc.Id)

$idx = 0
if ($Steps) {
    foreach ($s in ($Steps -split ';')) {
        $idx++
        $p = $s.Trim() -split ':'
        if ($p.Count -lt 2) { continue }
        $r = Get-Rect
        $L = $r.L; $T = $r.T
        switch ($p[0]) {
            'm' {
                [void][P6]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds $Gap
            }
            'l' {
                [void][P6]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 180
                [P6]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 90
                [P6]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'r' {
                [void][P6]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 180
                [P6]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 80
                [P6]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'press' {
                $ms = if ($p.Count -gt 3) { [int]$p[3] } else { 200 }
                [void][P6]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 180
                [P6]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $ms
                [P6]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'dbl' {
                [void][P6]::SetCursorPos($L + [int]$p[1], $T + [int]$p[2])
                Start-Sleep -Milliseconds 180
                [P6]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 35
                [P6]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 60
                [P6]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 35
                [P6]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'd' {
                $sx = [int]$p[1]; $sy = [int]$p[2]; $ex = [int]$p[3]; $ey = [int]$p[4]
                $n = if ($p.Count -gt 5) { [int]$p[5] } else { 12 }
                $ms = if ($p.Count -gt 6) { [int]$p[6] } else { 20 }
                [void][P6]::SetCursorPos($L + $sx, $T + $sy)
                Start-Sleep -Milliseconds 160
                [P6]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 100
                for ($k = 1; $k -le $n; $k++) {
                    $tx = [int]($sx + ($ex - $sx) * $k / $n)
                    $ty = [int]($sy + ($ey - $sy) * $k / $n)
                    $px = [int]($sx + ($ex - $sx) * ($k - 1) / $n)
                    $py = [int]($sy + ($ey - $sy) * ($k - 1) / $n)
                    # 相对移动：系统原生移动/缩放循环只认真实鼠标输入
                    [P6]::mouse_event(0x0001, $tx - $px, $ty - $py, 0, [UIntPtr]::Zero)
                    Start-Sleep -Milliseconds $ms
                    if ($k -eq 1 -or $k -eq $n -or ($k % [Math]::Max(1, [int]($n / 6)) -eq 0)) {
                        $cp = New-Object P6+POINT
                        [void][P6]::GetCursorPos([ref]$cp)
                        $wr = Get-Rect
                        LogLine ("  TRACE k={0}/{1} cursor=({2},{3}) win=({4},{5}) delta=({6},{7})" -f $k, $n, $cp.X, $cp.Y, $wr.L, $wr.T, ($cp.X - $wr.L), ($cp.Y - $wr.T))
                    }
                }
                Start-Sleep -Milliseconds 60
                [P6]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'k' {
                # 发送一个虚拟键（如 k:0x2E = Delete）
                $vk = [byte]([int]$p[1])
                [P6]::keybd_event($vk, 0, 0, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 60
                [P6]::keybd_event($vk, 0, 2, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'w' {
                [P6]::mouse_event(0x0800, 0, 0, [int]$p[1], [UIntPtr]::Zero)
                Start-Sleep -Milliseconds $Gap
            }
            'shot' {
                $path = if ($p.Count -gt 1) { Join-Path $dir ($p[1] + '.png') } else { $Out }
                Cap-Shot $path
                LogLine "SHOT $path"
            }
            'wait' {
                Start-Sleep -Milliseconds ([int]$p[1])
            }
        }
        $r2 = Get-Rect
        $z = [P6]::IsZoomed($h)
        LogLine ("STEP {0} [{1}] rect=({2},{3})-({4},{5}) {6}x{7} zoom={8}" -f $idx, $s, $r2.L, $r2.T, $r2.R, $r2.B, ($r2.R - $r2.L), ($r2.B - $r2.T), $z)
    }
}

if ($Out) {
    Start-Sleep -Milliseconds 250
    $proc.Refresh()
    if ($proc.HasExited) { throw "进程已退出，exit=$($proc.ExitCode)" }
    Cap-Shot $Out
    $rf = Get-Rect
    LogLine ("SHOT $Out window={0}x{1} at ({2},{3})" -f ($rf.R - $rf.L), ($rf.B - $rf.T), $rf.L, $rf.T)
}

if (-not $KeepOpen) {
    Start-Sleep -Milliseconds 200
    Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
    Start-Sleep -Milliseconds 500
    Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
}