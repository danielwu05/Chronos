# Posição da pílula, da tela, da área sem a barra e da barra de tarefas (JSON em C:\Users\<u>\pillrect.json). Rodar na sessão do usuário.
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W { [StructLayout(LayoutKind.Sequential)] public struct R { public int l, t, r, b; }
 [StructLayout(LayoutKind.Sequential)] public struct P { public int x, y; }
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder b, int n);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public static string Top(P p) { var b = new System.Text.StringBuilder(128); GetClassName(GetAncestor(WindowFromPoint(p), 2), b, 128); return b.ToString(); } }
"@
[void][W]::SetProcessDPIAware()
Add-Type -AssemblyName System.Windows.Forms
$s = [System.Windows.Forms.Screen]::PrimaryScreen
function Rect($c) { $h = [W]::FindWindow($c, [NullString]::Value); $r = New-Object W+R; [void][W]::GetWindowRect($h, [ref]$r); @($r.l, $r.t, $r.r, $r.b) }
$ph = [W]::FindWindow("ChronosDesktopPillWindow", [NullString]::Value); $p = Rect "ChronosDesktopPillWindow"
$pt = New-Object W+P; $pt.x = [int](($p[0]+$p[2])/2); $pt.y = [int](($p[1]+$p[3])/2)
$hits = 0; $over = @{}; $seq = ""
for ($i = 0; $i -lt 150; $i++) { $c = [W]::Top($pt); if ($c -eq "ChronosDesktopPillWindow") { $hits++; $seq += "." } else { $over[$c]++; $seq += "x" }; Start-Sleep -Milliseconds 20 }
$o = @{ on_top_pct = [int]($hits / 1.5); covered_by = $over; seq = $seq; pill = $p; visible = [W]::IsWindowVisible($ph); on_top = ([W]::WindowFromPoint($pt) -eq $ph)
  screen = @($s.Bounds.Left, $s.Bounds.Top, $s.Bounds.Right, $s.Bounds.Bottom)
  work = @($s.WorkingArea.Left, $s.WorkingArea.Top, $s.WorkingArea.Right, $s.WorkingArea.Bottom); taskbar = (Rect "Shell_TrayWnd") }
$o | ConvertTo-Json -Compress | Set-Content -Encoding ascii "$env:USERPROFILE\pillrect.json"
