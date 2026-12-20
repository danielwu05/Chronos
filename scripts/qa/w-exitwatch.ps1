# Vigia SEM admin (sessão do daniel): espera o chronos_app morrer e grava código de saída + processos Chronos vivos.
# Uso (na VM): powershell -ExecutionPolicy Bypass -File w-exitwatch.ps1   → grava em %TEMP%\chronos-exit.log
$log = "$env:TEMP\chronos-exit.log"
$p = Get-Process chronos_app -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $p) { "$(Get-Date -Format o) chronos_app NAO esta rodando" | Add-Content $log; exit 1 }
$h = $p.Handle  # abre o handle já, para conseguir ler o ExitCode depois
"$(Get-Date -Format o) vigiando pid=$($p.Id)" | Add-Content $log
$p.WaitForExit()
$code = $p.ExitCode
"$(Get-Date -Format o) MORREU pid=$($p.Id) exit=$code hex=0x{0:X8}" -f $code | Add-Content $log
Get-Process | Where-Object { $_.ProcessName -match 'chronos|taskkill|powershell' } | ForEach-Object { "   vivo: $($_.ProcessName) pid=$($_.Id) start=$($_.StartTime)" } | Add-Content $log
