# Chronos — configuração única da VM de testes (rodar como Administrador)
$ErrorActionPreference = 'Continue'
$log = 'C:\chronos-setup.log'
Start-Transcript -Path $log -Append
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
function Step($m) { Write-Host "`n=== $m ===" -ForegroundColor Cyan }

Step 'Energia: sem suspensão nem desligar tela'
powercfg -change -standby-timeout-ac 0
powercfg -change -monitor-timeout-ac 0

Step 'Rede: marcar perfil como Private (para OpenSSH / libvirt)'
Get-NetConnectionProfile -ErrorAction SilentlyContinue |
  Where-Object { $_.NetworkCategory -ne 'Private' } |
  ForEach-Object {
    try {
      Set-NetConnectionProfile -InterfaceIndex $_.InterfaceIndex -NetworkCategory Private -ErrorAction Stop
    } catch {
      Write-Warning "Falha ao ajustar perfil da interface $($_.InterfaceIndex): $_"
    }
  }

Step 'OpenSSH Server'
Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
Set-Service sshd -StartupType Automatic
Start-Service sshd
if (Get-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -ErrorAction SilentlyContinue) {
  Set-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -Enabled True -Action Allow -Profile Any
} else {
  New-NetFirewallRule -Name 'OpenSSH-Server-In-TCP' -DisplayName 'OpenSSH Server (sshd)' -Enabled True -Direction Inbound -Protocol TCP -Action Allow -LocalPort 22 -Profile Any
}
$keyPath = Join-Path $here 'host_key.pub'
if (Test-Path $keyPath) {
  $key = Get-Content $keyPath
  $admKeys = 'C:\ProgramData\ssh\administrators_authorized_keys'
  Set-Content -Path $admKeys -Value $key -Encoding ascii
  icacls $admKeys /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null
  $userSsh = Join-Path $env:USERPROFILE '.ssh'
  New-Item -ItemType Directory -Force -Path $userSsh | Out-Null
  Set-Content -Path (Join-Path $userSsh 'authorized_keys') -Value $key -Encoding ascii
}

Step 'Ferramentas (winget)'
$wg = @('--silent','--accept-package-agreements','--accept-source-agreements')
winget install --id Git.Git -e @wg
winget install --id Microsoft.VisualStudio.2022.BuildTools -e @wg --override '--quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
winget install --id Rustlang.Rustup -e @wg
winget install --id LLVM.LLVM -e @wg

Step 'Rust (msvc)'
$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User')
& "$env:USERPROFILE\.cargo\bin\rustup.exe" default stable-x86_64-pc-windows-msvc

Step 'Flutter 3.47.9'
if (-not (Test-Path 'C:\flutter')) {
  & 'C:\Program Files\Git\cmd\git.exe' clone --depth 1 --branch 3.47.9 https://github.com/flutter/flutter.git C:\flutter
}
$mp = [Environment]::GetEnvironmentVariable('Path','Machine')
foreach ($p in @('C:\flutter\bin', "$env:USERPROFILE\.cargo\bin", 'C:\Program Files\Git\cmd', 'C:\Program Files\LLVM\bin')) {
  if ($mp -notlike "*$p*") { $mp = "$mp;$p" }
}
[Environment]::SetEnvironmentVariable('Path', $mp, 'Machine')
$env:Path = $mp
& C:\flutter\bin\flutter.bat config --no-analytics
& C:\flutter\bin\flutter.bat config --enable-windows-desktop
& C:\flutter\bin\flutter.bat precache --windows
& C:\flutter\bin\flutter.bat doctor -v

Step 'Pasta do código'
New-Item -ItemType Directory -Force -Path 'C:\chronos-src' | Out-Null

Step 'Reiniciar sshd (PATH novo)'
Restart-Service sshd
Write-Host "`nPRONTO. Log em $log" -ForegroundColor Green
Stop-Transcript
