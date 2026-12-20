# Port para Windows — design (2026-11-22)

## Alvo
- **Windows 10 versão 1809 (build 17763) ou mais novo, incluindo Windows 11.** Só x64 por enquanto (ARM64 depois).
- Edições Home e Pro. Nada que exija domínio, Intune ou `gpedit` (a Home não tem). Políticas vão direto no registro.
- Proibido usar API mais nova que a 1809 sem fallback. Na dúvida, Win32 clássico em vez de WinRT.
- Testes manuais em VM: Windows 10 22H2 e Windows 11 (libvirt no Linux do usuário).

## Princípio
A camada de plataforma (fases 1 e 2: `rust/src/platform/`, `lib/platform/`) já define os contratos. O port **implementa
`rust/src/platform/windows.rs` (+ `windows/`) e `lib/platform/windows_platform_services.dart`** sem mudar a lógica
comum (motor, regras, contrato, IA). Se algum contrato não servir para o Windows, ajuste o trait e mantenha o Linux verde.

## Mapeamento Linux → Windows
| Área | Linux hoje | Windows 10+ |
|---|---|---|
| ActiveWindow | Wayland/X11 | `GetForegroundWindow` + `GetWindowThreadProcessId` + `QueryFullProcessImageNameW`; título com `GetWindowTextW` |
| ProcessInfo / matar app | `/proc`, sinais | `CreateToolhelp32Snapshot`, `TerminateProcess` (pelo serviço quando o alvo é elevado) |
| ScreenCapture (IA de tela) | portal/wlr | **DXGI Desktop Duplication** (Win8+). Não usar `Windows.Graphics.Capture` (precisa da 1903+) |
| Overlay (censura, bloqueio de tela) | layer-shell | janela `WS_EX_LAYERED \| WS_EX_TRANSPARENT \| WS_EX_TOPMOST \| WS_EX_TOOLWINDOW`, click-through, uma por monitor |
| Pílula | layer-shell | janela topmost sem borda, com o mesmo desenho do painel |
| TrayIcon | SNI | `Shell_NotifyIconW` |
| Notifier | libnotify | toast (WinRT `ToastNotificationManager`, precisa de AUMID e atalho no Menu Iniciar criados pelo instalador); fallback: balão do tray |
| Autostart | `.desktop` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| Guard (helper root `system/guard/chronos-guard`) | script + sudo/pkexec | **Serviço do Windows** (`chronos-guard.exe`, LocalSystem, início automático), IPC por named pipe com ACL |
| Bloqueio web (hosts) | `/etc/hosts` | `%SystemRoot%\System32\drivers\etc\hosts` pelo serviço, com `ipconfig /flushdns` |
| Extensões | perfis + políticas | Firefox: `policies.json` na pasta de instalação + XPI assinado. Chrome/Edge: ver questão aberta 1 |
| Contrato de admin | grupos wheel/sudo, root travado, sudoers | ver seção abaixo |
| Banco/dados | `~/.local/share/chronos` | `%LOCALAPPDATA%\Chronos` (usuário), `%ProgramData%\Chronos` (serviço) |

## Contrato de admin no Windows
- **Autocontrole:** toda conta local humana sai de `Administrators` (`NetLocalGroupDelMember`); a conta `Administrator`
  embutida é desativada; UAC para usuário padrão = negar automaticamente (`ConsentPromptBehaviorUser = 0`). Manutenção
  (atualizar o Chronos, Windows Update) passa pelo serviço, que já roda como LocalSystem, no lugar da allowlist do sudoers.
- **Sessão atual:** o token de admin continua valendo até o logoff (mesmo problema da B no Linux). O serviço força o
  logoff (`WTSLogoffSession`) com aviso de 60 s ao ativar o contrato.
- **Parental:** só a conta da criança perde o admin.
- Mesmas salvaguardas da B2: estado salvo antes, restauração exata e idempotente que sobrevive a reinício, testes com
  "registro/grupos falsos" (abstrair as chamadas atrás de um trait e testar no Linux com um mock).
- Contas Microsoft (online) contam como contas locais para os grupos. Se ao fim do contrato nenhum admin sobrar,
  a restauração é obrigatória antes de liberar.

## Build e distribuição
- Rust: alvo `x86_64-pc-windows-msvc`; crate `windows` (feature flags só do necessário). Tudo com
  `#[cfg(target_os = "windows")]`; a compilação no Linux continua igual.
- Flutter Windows (runner em `windows/`), com o manifesto declarando suporte a Win10 e DPI per-monitor v2.
- Instalador **Inno Setup** (não MSIX: o sandbox do MSIX atrapalha o serviço e o hosts). O instalador registra o
  serviço, o AUMID e o atalho; o desinstalador passa pelo mesmo fluxo do Anti-Burla do Linux (não desinstala com contrato ativo).
- CI: job `windows-latest` em `.github/workflows/release.yml` gerando o `.exe` do instalador; testes Rust no Windows.
- Atualização: o `update_service` baixa o instalador e o serviço o executa em modo silencioso.

## Fases (cada uma é um handoff para o Antigravity, modelo pesado)
- **W1 — Compilar e rodar:** runner Flutter, `cargo build` no alvo Windows, ActiveWindow, ProcessInfo, Notifier,
  autostart, tray, CI. Pronto: o app abre no Win10, registra uso por app e o job da CI fica verde.
- **W2 — Bloqueio:** serviço guard + IPC, matar apps, hosts, overlay de bloqueio, pílula, extensão do Firefox.
- **W3 — IA de tela:** captura DXGI + overlay de censura multi-monitor.
- **W4 — Contrato de admin e Anti-Burla** (seção acima) + instalador/desinstalador/atualização.

## Questões abertas (decidir antes da W2)
1. **Chrome/Edge no Windows bloqueiam extensões fora da loja instaladas por política**, a não ser que a máquina seja
   gerenciada (domínio/MDM). Opções: publicar na Chrome Web Store e na loja do Edge (recomendado), ou só avisar o usuário.
2. Logoff forçado ao ativar o contrato: aceitável, ou basta avisar que só vale no próximo login?
3. Windows Defender/SmartScreen: assinar o instalador (certificado de código pago) ou aceitar o aviso de "editor desconhecido" no começo.

## Não está no escopo
Sincronização entre dispositivos, Android, macOS.

## Decisões do usuário (2026-11-23)
1. **Chrome/Edge:** publicar a extensão na **Chrome Web Store** e na **loja do Edge** (Microsoft Edge Add-ons); o
   instalador força a instalação pelo ID da loja (`ExtensionInstallForcelist` no registro).
2. **Contrato de admin:** passa a valer **no próximo login**; ao ativar, o serviço **avisa o usuário e força o logoff em
   60 segundos** (contagem visível).
3. **Assinatura:** instalador SEM assinatura por enquanto (testes e primeiros usuários; documentar o "Mais informações → Executar mesmo assim" do SmartScreen). Reavaliar (Azure Trusted Signing ou certificado) perto de um lançamento público.
