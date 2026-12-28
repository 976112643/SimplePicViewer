Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public class X {
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int cx, int cy, uint f);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, int d, UIntPtr e);
 [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L,T,R,B; }
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
}
"@
Get-Process -Name 'SimplePicViewer' -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
$p = Start-Process -FilePath 'E:\0Projects\rust_projects\picviewer\_target\release\SimplePicViewer.exe' -ArgumentList '"E:\0Projects\rust_projects\picviewer\testdata\demo\05_蓝光.jpg"' -PassThru
Start-Sleep -Seconds 4
$h=[IntPtr]$p.MainWindowHandle
[void][X]::SetWindowPos($h,[IntPtr]::Zero,250,60,1400,880,0x0040)
Start-Sleep -Milliseconds 900
[void][X]::SetCursorPos(950,470)
Start-Sleep -Milliseconds 300
1..12 | ForEach-Object { [X]::mouse_event(0x0800,0,0,120,[UIntPtr]::Zero); Start-Sleep -Milliseconds 80 }
Start-Sleep -Seconds 3
$p.Refresh(); "after alive=$(-not $p.HasExited) $(if($p.HasExited){"exit=$($p.ExitCode)"})"
