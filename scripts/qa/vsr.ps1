# Liga o aviso "leitor de tela presente" (só VM de teste) para o Flutter expor a árvore de acessibilidade ao UI Automation
Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, System.IntPtr c, uint d);'
[W.U]::SystemParametersInfo(0x0047, $(if ($args.Count) { [uint32]$args[0] } else { 1 }), [IntPtr]::Zero, 3) | Out-Null
