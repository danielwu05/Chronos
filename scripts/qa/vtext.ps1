# Lista os textos visíveis (UI Automation) da janela cujo título contém $args[0]; grava em C:\Users\daniel\vtext.txt
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$pat = if ($args.Count) { $args[0] } else { 'Chronos' }
$root = [System.Windows.Automation.AutomationElement]::RootElement
$out = New-Object System.Collections.Generic.List[string]
foreach ($w in $root.FindAll([System.Windows.Automation.TreeScope]::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
  if ($w.Current.Name -notlike "*$pat*") { continue }
  $out.Add("## " + $w.Current.Name)
  try { $all = $w.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) } catch { $out.Add("ERRO FindAll: $_"); continue }
  foreach ($e in $all) {
    try {
      $n = $e.Current.Name; if (-not $n -or $e.Current.IsOffscreen) { continue }
      $r = $e.Current.BoundingRectangle
      $out.Add(("{0}|{1}|{2},{3}" -f $e.Current.ControlType.ProgrammaticName.Replace('ControlType.',''), $n.Replace("`n",' '), [int]($r.X+$r.Width/2), [int]($r.Y+$r.Height/2)))
    } catch {}
  }
}
$out | Set-Content -Encoding UTF8 C:\Users\daniel\vtext.txt
