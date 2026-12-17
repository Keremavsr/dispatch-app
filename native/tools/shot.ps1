# Picture of a window by process id, also when it is off screen or covered.
param([int]$Id, [string]$Out)
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System; using System.Text; using System.Runtime.InteropServices;
public class W { public delegate bool P(IntPtr h, IntPtr l); [DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l); [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h); [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr d, uint f); [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r); [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); public struct R { public int L, T, Rr, B; } }
"@
[void][W]::SetProcessDPIAware(); $script:h = [IntPtr]::Zero
[void][W]::EnumWindows({ param($w, $l) $p = 0; [void][W]::GetWindowThreadProcessId($w, [ref]$p); if ($p -eq $Id -and [W]::IsWindowVisible($w)) { $r = New-Object W+R; [void][W]::GetWindowRect($w, [ref]$r); if (($r.Rr - $r.L) -gt 400) { $script:h = $w } }; $true }, [IntPtr]::Zero)
if ($script:h -eq [IntPtr]::Zero) { 'no window'; exit 1 }
$r = New-Object W+R; [void][W]::GetWindowRect($script:h, [ref]$r); $b = New-Object System.Drawing.Bitmap ($r.Rr - $r.L), ($r.B - $r.T); $g = [System.Drawing.Graphics]::FromImage($b); $d = $g.GetHdc(); [void][W]::PrintWindow($script:h, $d, 2); $g.ReleaseHdc($d); $b.Save($Out); "$($b.Width)x$($b.Height)"
