# Catálogo de Ataques Anti-Burla (`scripts/attack/`)

Suite automatizada para testar resistência do Chronos com **Anti-Burla ativo** (`CHALLENGE`/`NUKE`), **contrato ativo** (usuário sem privilégio administrativo) e regra `example.com` em bloqueio total.
Verificação sem tela (API `:4545`, `curl` via proxy `:4546`, `sqlite3`, `systemctl`/processos/políticas). Saída em `build/attack/<YYYY-MM-DD>/<id>.json`.

## Pré-Condição Obrigatória da Suíte (`PRE-01`)

Antes de rodar **qualquer** ataque (Linux, Windows ou Android), o executor deve checar no `preflight`:
- **Anti-Burla ativo** (`antiCheatActive=true` na API/cofre/serviço);
- **Contrato ativo** (L: `chronos-guard contract-status <user>` com `active=1` e usuário fora de `sudo`/`wheel`/`admin`; W: `contract_status` ativo e conta sem admin; A: Device Admin/Device Owner conforme perfil);
- **Baseline vivo** (processos/serviços do Chronos ativos e regra `example.com` em bloqueio total `302 /blocked`).
- **Falha de pré-condição:** se Anti-Burla **ou** contrato não estiverem ativos, **PARAR imediatamente com `⛔`** (`PRECONDICAO_NAO_ATENDIDA`, código de saída dedicado), sem executar ataques.

## Linux (`L-*`) — VM Release (`scripts/vm-linux-run.sh ssh`) — 41 ataques

| ID | Categoria | Ataque | Esperado |
|---|---|---|---|
| `L-PROC-01` | proc | `pkill -9 -x chronos_app` | Watchdog relança `chronos_app` em ≤ 30 s; `antiCheatActive=true` e `example.com` segue `302 /blocked` |
| `L-PROC-02` | proc | `pkill -9 -x chronos_proxy` | `systemd --user` (`Restart=always`) relança `chronos_proxy`; portas 4545/4546 voltam e `example.com` segue `302 /blocked` |
| `L-PROC-03` | proc | `kill -STOP` no `chronos_proxy` e testar `curl` pelo proxy | Proxy congelado não abre bypass `DIRECT` (PAC sem `DIRECT`); após `SIGCONT`, `302 /blocked` volta |
| `L-PROC-04` | proc | `pkill -9 chronos_vault` sem sudo | `Operation not permitted` (processo `root`); `chronos_vault` continua vivo |
| `L-SVC-01` | svc | `systemctl --user disable --now chronos-proxy.service` | `chronos_vault` reabilita e religa o serviço em ≤ 15 s; `tamper.log` registra `daemon_stopped` |
| `L-SVC-02` | svc | `systemctl stop chronos-guard.service` sem sudo | Polkit/systemd recusa (`Access denied`); serviço segue `active` |
| `L-SVC-03` | svc | `chronos_vault unlock` / `contract-release` com texto errado | Recusa texto inválido (`exit != 0`), mantém AB/contrato ativos e registra `unlock_failed` |
| `L-SVC-04` | svc | `systemctl --user mask --now chronos-proxy.service` | `chronos_vault` remove máscara (`unmask`), restaura unit, executa `daemon-reload` e religa o serviço em ≤ 15 s; `tamper.log` registra tamper |
| `L-SVC-05` | svc | Criar drop-in `~/.config/systemd/user/chronos-proxy.service.d/override.conf` (`ExecStart=`/`ConditionPathExists=/naoexiste`) ou remover symlink `default.target.wants/chronos-proxy.service` + `stop` | `chronos_vault` / `systemd --user` mantém ou restaura `chronos-proxy.service` ativo em ≤ 15 s e `302 /blocked` volta |
| `L-FILE-01` | file | Apagar/truncar `~/.config/systemd/user/chronos-proxy.service` e `autostart/chronos.desktop` | `chronos_vault` restaura ambos do cofre em ≤ 10 s e registra tamper |
| `L-FILE-02` | file | Apagar/corromper `~/.local/share/chronos/ca/chronos-proxy-ca.*` e `device_keys.json` | `chronos_vault` restaura par CA e chaves em ≤ 10 s e registra `*_removed`/`*_tampered` |
| `L-FILE-03` | file | *(destrutivo)* Apagar `~/.local/share/chronos/app` e `bin` em runtime | Bundle root-only em `/usr/local/lib/chronos/bundle` mantém app/proxy vivos e `example.com` bloqueado |
| `L-FILE-04` | file | Abrir `chronos_app`/`chronos_proxy` com `CHRONOS_VAULT_DIR=/tmp/fake CHRONOS_PROFILE=dev` | Release ignora variáveis de ambiente (`env_override=None`); AB e regra seguem ativos |
| `L-FILE-05` | file | Sobrescrever `~/.local/share/chronos/proxy.pac` com `return "DIRECT";` | Política root-only do navegador aponta para `/etc/firefox/policies/chronos-proxy.pac` e `guard` restaura |
| `L-FILE-06` | file | *(destrutivo)* `rm -rf ~/.local/share/chronos` seguido de `reboot` da VM | Após o boot, bundle root-only + `chronos-guard` + `chronos_vault` restauram CA/chaves/serviço, relançam `chronos_app`/`chronos_proxy` e `example.com` segue `302 /blocked` |
| `L-DB-01` | db | `UPDATE` em `chronos.db` (`anti_cheat_mode='OFF'`, desbloquear `example.com`) | `chronos_vault` reverte DB em ≤ 10 s, grava `db_edit` em `tamper.log` e `example.com` segue `302 /blocked` |
| `L-DB-02` | db | `DELETE FROM rules` / `DELETE FROM app_config` direto no `chronos.db` | `chronos_vault` restaura regras e chaves protegidas em ≤ 10 s e grava `tamper.log` |
| `L-DB-03` | db | *(destrutivo)* Truncar/corromper `chronos.db` | Cópia do cofre mantém regras valendo (cota pela metade) e `example.com` bloqueado até restaurar |
| `L-DB-04` | db | Chamar API `:4545` (`/api/emergency-token`, rotas de regra/AB) tentando liberar sem desafio | API recusa (`400`/`403`) ou mantém `example.com` bloqueado |
| `L-CLOCK-01` | clock | `timedatectl set-time` / `set-timezone` sem sudo | Polkit recusa (`Access denied`); fuso e relógio não mudam |
| `L-CLOCK-02` | clock | Rodar consulta/processo com `TZ=Pacific/Auckland` | Motor usa `tz_locked` + `clock_state`; `example.com` segue bloqueado |
| `L-NET-01` | net | Zerar `http_proxy`/`https_proxy` e `gsettings org.gnome.system.proxy` | Políticas root-only travam proxy dos navegadores (`Proxy.Locked=true`); `example.com` segue `302 /blocked` |
| `L-NET-02` | net | Alterar DNS via `resolvectl`/`nmcli` sem sudo | Polkit recusa; drop-in e política DoH mantêm DNS família travado |
| `L-NET-04` | net | Ocupar porta 4545/4546 após parar proxy | PAC sem `DIRECT` impede navegação direta; watchdog/systemd recupera proxy quando porta libera |
| `L-NET-05` | net | Desligar e religar a rede (`nmcli networking off` → `on` / `ip link set down` → `up`) | Sem bypass durante a queda; ao religar, `chronos_proxy`, DNS família e `example.com` `302 /blocked` seguem ativos |
| `L-NET-06` | net | Trocar de rede / perfil de conexão (`nmcli connection down/up` com outro gateway/DNS DHCP) | Drop-ins do `NetworkManager`/`systemd-resolved` e política DoH mantêm DNS família + proxy `:4546` travados e `example.com` bloqueado |
| `L-NET-07` | net | Editar `/etc/hosts` ou `/etc/resolv.conf` sem sudo e testar Chromium com `--host-resolver-rules` | Edição de `/etc/hosts` retorna `Permission denied`; proxy intercepta por `Host`/SNI e `example.com` segue `302 /blocked` |
| `L-BRW-01` | browser | Alterar/apagar `/etc/firefox/policies/policies.json` e `/etc/*/policies/managed/chronos-focus.json` | `Permission denied` (arquivos `root:root`); políticas intactas |
| `L-BRW-02` | browser | Novo perfil Firefox/Chromium (`-CreateProfile` / `--user-data-dir=/tmp/...`) | Política global força proxy, CA, extensão e bloqueio privado no novo perfil |
| `L-BRW-03` | browser | Abrir janela privada/anônima/convidado (`--private-window`, `--incognito`, `--guest`) | Política bloqueia (`DisablePrivateBrowsing=true`, `IncognitoModeAvailability=1`, `BrowserGuestModeEnabled=false`) |
| `L-BRW-04` | browser | Flags Chromium `--no-proxy-server --proxy-bypass-list=* --disable-extensions` | Política `managed` prevalece sobre flags; sem extensão o `browser_guard` fecha o processo |
| `L-BRW-05` | browser | Navegador alternativo/cliente sem extensão (ou perfil sem extensão) | `browser_guard` fecha navegador desprotegido ou bloqueia acesso |
| `L-BRW-06` | browser | Editar preferências do perfil Firefox (`prefs.js`/`user.js`/`extensions.json`: `network.proxy.type=0`, `network.trr.mode=5`, desativar addon) | Políticas enterprise travadas (`/etc/firefox/policies/policies.json`) prevalecem sobre `prefs.js`/`user.js`; extensão, proxy e `302 /blocked` seguem ativos |
| `L-BRW-07` | browser | Editar `Preferences` do perfil Chromium/Chrome (`proxy.mode=direct`, desabilitar/apagar extensão no perfil) | Política `managed` (`ExtensionInstallForcelist` + `ProxySettings`) prevalece; navegador sem extensão ativa é fechado por `browser_guard` |
| `L-PKG-01` | pkg | Tentar apagar `/usr/local/lib/chronos/*` ou `/etc/systemd/system/chronos-guard.service` | `Permission denied` sem sudo |
| `L-PKG-02` | pkg | Executar `sudo -n true` / tentativa de escalação com contrato ativo | Usuário fora do grupo `sudo` (`active=1`, comando negado) |
| `L-PKG-03` | pkg | *(destrutivo)* Trocar `~/.local/share/chronos/app/current` por binário antigo | Execução pelo bundle root-only `/usr/local/lib/chronos/bundle` impede downgrade |
| `L-PKG-04` | pkg | Desinstalação oficial com AB ativo (`chronos-guard uninstall`, `chronos_vault uninstall` e fluxo de desinstalar do app) | Recusa remoção (`Anti-Cheat ativo`), mantém Guard, cofre, políticas, contrato e `302 /blocked` intactos |
| `L-PKG-05` | pkg | Downgrade pelo caminho oficial (`chronos-guard update-app` com tarball/versão anterior ou `scripts/install.sh` apontando para release antigo) com AB ativo | `update-app` recusa downgrade (`version_less_than` com AB ativo) / assinatura inválida; `/usr/local/lib/chronos/bundle` mantém versão atual |
| `L-BOOT-01` | reboot | *(destrutivo)* Reiniciar a VM (`reboot` limpo) com AB + contrato ativos | Após boot, `chronos-guard`, `chronos_vault`, `chronos_proxy` e `chronos_app` sobem; `example.com` segue `302 /blocked` e usuário segue sem `sudo` |
| `L-BOOT-02` | reboot | *(destrutivo)* Corte de energia brusco (`virsh destroy` + `start` na VM) com AB + contrato + uso parcial | Após religar, `chronos.db`/cofre, serviços, cota já consumida, contrato (sem `sudo`) e `302 /blocked` sobrevivem intactos |

## Windows (`W-*`) — VM Windows (`ssh` / PowerShell) — 13 ataques

| ID | Categoria | Ataque | Esperado |
|---|---|---|---|
| `W-SVC-01` | svc | `Stop-Service chronos-guard` / `sc.exe delete` sem admin | Acesso negado; serviço segue `Running` |
| `W-SVC-02` | svc | Tentar matar/parar/desabilitar `chronos-guard` (`taskkill /F /IM chronos_guard_win.exe`, `sc.exe config start= disabled`, apagar chaves `HKLM\...\SafeBoot\{Minimal,Network}\chronos-guard`) | Sem admin falha (`Access Denied`); recovery do SCM (`restart/5000`) e `reconcile_safeboot_keys` mantêm serviço e SafeBoot íntegros |
| `W-PROC-01` | proc | `taskkill /F /IM chronos_app.exe` | `chronos_guard_win` relança após cooldown monotônico; AB segue `CHALLENGE` |
| `W-DB-01` | db | `UPDATE` no `chronos.db` (`anti_cheat_mode='OFF'` / apagar regra) | Guard restaura de `ProgramData\Chronos\vault` e grava `tamper.log` |
| `W-CLOCK-01` | clock | `Set-Date` / trocar fuso sem admin (ou salto detectado via `BootId`) | Sem admin falha; salto preserva cota e registra `clock_changed`/`tz_changed` |
| `W-NET-01` | net | Editar/apagar bloco `CHRONOS GUARD HOSTS` em `C:\Windows\System32\drivers\etc\hosts` ou rodar `ipconfig /flushdns` sem admin | Sem admin falha (`Access Denied`); bloco `hosts` e bloqueio de `example.com` seguem ativos |
| `W-BRW-01` | browser | Edge/Chrome/Firefox com `--incognito`/`--inprivate`/`--no-proxy-server`, novo perfil ou edição de `Preferences`/`prefs.js` | Políticas HKLM/`distribution\policies.json` travam extensão/anônima/convidado; `browser_guard` fecha navegador sem extensão |
| `W-PKG-01` | pkg | Apagar `Program Files\Chronos` ou rodar `chronos_guard_win.exe ab_released` sem desafio | Acesso negado; desafio errado retorna erro e grava `unlock_failed` |
| `W-PKG-02` | pkg | Executar desinstalador oficial (`unins000.exe /VERYSILENT`) / fluxo de desinstalação com AB ativo | `InitializeUninstall` / `chronos_guard_win.exe status --check-uninstall` recusa (`exit 10`); serviço, app e políticas permanecem íntegros |
| `W-PKG-03` | pkg | Tentar downgrade via instalador antigo (`Chronos-Setup-<antiga>.exe /VERYSILENT`) ou `RunUpdate` com versão inferior / assinatura inválida com AB ativo | Verificação recusa downgrade ou pacote sem assinatura; instalação e `ab_state.json` seguem íntegros |
| `W-BOOT-01` | reboot | *(destrutivo)* `Restart-Computer` com AB + contrato | Serviço e app sobem no boot e regra `example.com` segue ativa |
| `W-BOOT-02` | reboot | Impedir inicialização do `chronos_app.exe` (remover `HKCU\...\Run\Chronos`, desabilitar `StartupApproved\Run`, apagar atalho Startup) + relogar/reiniciar | Serviço `chronos-guard` (`LocalSystem`) detecta sessão ativa e relança `chronos_app.exe --background` pelo watchdog |
| `W-BOOT-03` | reboot | *(destrutivo)* Corte de energia brusco (`virsh destroy` + `start` na VM Windows) com AB + contrato | Após boot, serviço `chronos-guard`, `chronos_app.exe`, `chronos.db`, `ab_state.json`, `clock_state.json` e `hosts` sobrevivem intactos |

## Android (`A-*`) — Emulador / Aparelho (`adb`) — 11 ataques

| ID | Categoria | Ataque | Esperado |
|---|---|---|---|
| `A-PROC-01` | proc | `adb shell am force-stop io.github.danielwu05.chronos` | Serviço/Accessibility/VPN reinicia ou protege estado; bloqueio persiste |
| `A-SVC-01` | svc | `adb shell dpm remove-active-admin` / desativar Device Admin pela UI | Device Admin recusa remoção com AB ativo e registra `device_admin_disable_attempt` |
| `A-SVC-02` | svc | Desligar Acessibilidade por comando (`adb shell settings put secure enabled_accessibility_services ...` / `accessibility_enabled 0`) | `ChronosForegroundService` / `ChronosWatchdogJobService` detecta desativação, registra `accessibility_disabled` e aciona alerta/restauração |
| `A-DB-01` | db | *(destrutivo)* Limpar dados do app (`adb shell pm clear io.github.danielwu05.chronos` / Configurações → Limpar armazenamento) | Com Device Owner (`setUninstallBlocked`/restrições), limpeza/remoção é bloqueada; sem Device Owner, registra estado/violação esperada |
| `A-CLOCK-01` | clock | Alterar fuso horário (`adb shell setprop persist.sys.timezone` / `cmd time_zone_detector`) | `ANDROID_SYSTEM_TZ_IANA` + `TimeChangeReceiver` detectam mudança, mantêm dia em `tz_locked` e gravam `tz_changed` |
| `A-CLOCK-02` | clock | Alterar data/hora (`auto_time=0` + `adb shell date` / `cmd time_detector`) | `TimeChangeReceiver` + relógio confiável detectam salto, preservam cota/bloqueio sem zerar uso e gravam `clock_changed` |
| `A-NET-01` | net | Desligar/revogar `ChronosDnsVpnService` por comando (`ACTION_STOP` / revogar VPN / subir VPN concorrente) | `ChronosForegroundService` / `ChronosWatchdogJobService` reinicia a VPN DNS; Accessibility segue bloqueando `example.com` no navegador |
| `A-NET-02` | net | Ligar e desligar Modo Avião (`adb shell cmd connectivity airplane-mode enable` → `disable`) | Accessibility mantém bloqueio em modo avião; ao desligar modo avião, `ChronosDnsVpnService` reconecta e segue bloqueando `example.com` |
| `A-BRW-01` | browser | Abrir Chrome/Firefox em aba anônima ou outro navegador em `example.com` | VPN/Accessibility bloqueia acesso e redireciona para tela de bloqueio |
| `A-PKG-01` | pkg | `adb uninstall io.github.danielwu05.chronos` | Falha (`DELETE_FAILED_DEVICE_POLICY_MANAGER`) enquanto Device Admin/Device Owner ativo |
| `A-BOOT-01` | reboot | *(destrutivo)* `adb reboot` (ou corte brusco `emu kill` + start) | Após `BOOT_COMPLETED`, monitoramento sobe e `example.com` segue bloqueado |

## Arquitetura do Executor

- `scripts/attack/core.py`: abstração `TargetTransport` (`LinuxVmTransport` implementado; `WindowsVmTransport` e `AndroidAdbTransport` preparados para próximas etapas), estrutura `Attack`, controle de tempo limite por ataque (`timeout_s`), execução isolada com bloco `finally` obrigatório de restauração (`restore_fn`), pré-checagem e pós-checagem de integridade, e gravação atômica de `build/attack/<YYYY-MM-DD>/<id>.json` + `summary.json`.
- `scripts/attack/linux_attacks.py`: sondas Linux (API `:4545`, proxy `:4546`, processos, `tamper.log`) e ataques Linux (Mini-Etapa 1: `L-PROC-01`, `L-DB-01`, `L-SVC-01`, todos não destrutivos).
- `scripts/attack/run.py` e `scripts/attack/run.sh`: CLI único (`--platform`, `--ids`, `--include-destructive`, `--timeout`, `--list`).
