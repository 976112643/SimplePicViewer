param(
    [string]$Out = 'E:\0Projects\rust_projects\picviewer\docs\shots\第二阶段\shot.png',
    [string[]]$Send = @(),
    [int]$WaitMs = 1200
)

Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class K {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr h);

  public static string Title(IntPtr h) {
    var sb = new System.Text.StringBuilder(512);
    GetWindowText(h, sb, 512);
    return sb.ToString();
  }
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);

  public static void Tap(byte vk, byte scan) {
    keybd_event(vk, scan, 0, UIntPtr.Zero);
    System.Threading.Thread.Sleep(40);
    keybd_event(vk, scan, 2, UIntPtr.Zero);
  }
}
'@
[void][K]::SetProcessDPIAware()

$proc = Get-Process -Name 'SimplePicViewer' -ErrorAction Stop | Select-Object -First 1
$h = [IntPtr]$proc.MainWindowHandle
if ($h -eq [IntPtr]::Zero) { throw '没有主窗口' }

[void][K]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 400

$map = @{ tab = @(0x09, 0x0F); space = @(0x20, 0x39); esc = @(0x1B, 0x01); num0 = @(0x60, 0x52); num1 = @(0x61, 0x4F); left = @(0x25, 0x4B); right = @(0x27, 0x4D); pageup = @(0x21, 0x49); pagedown = @(0x22, 0x51); home = @(0x24, 0x47); end = @(0x23, 0x4F); del = @(0x2E, 0x53) }
$keys = @()
foreach ($s in $Send) { foreach ($t in ($s -split ',')) { if ($t.Trim()) { $keys += $t.Trim().ToLower() } } }
foreach ($k in $keys) {
    if (-not $map.ContainsKey($k)) { throw "未知键名: $k" }
    $pair = $map[$k]
    [void][K]::SetForegroundWindow($h)
    Start-Sleep -Milliseconds 200
    [K]::Tap([byte]$pair[0], [byte]$pair[1])
    Start-Sleep -Milliseconds $WaitMs
}

Start-Sleep -Milliseconds 400
[void][K]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 300

$r = New-Object K+RECT
[void][K]::GetWindowRect($h, [ref]$r)
$cw = $r.R - $r.L
$ch = $r.B - $r.T
if ($cw -le 0) { throw '窗口矩形无效' }

$bmp = New-Object System.Drawing.Bitmap($cw, $ch)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.CopyFromScreen($r.L, $r.T, 0, 0, (New-Object System.Drawing.Size($cw, $ch)))
$g.Dispose()
$bmp.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
"SHOT $Out window=${cw}x${ch} at ($($r.L),$($r.T))"
