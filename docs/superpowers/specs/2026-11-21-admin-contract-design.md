# Design: Contrato de administrador (Anti-Burla) — multiplataforma

**Data:** 2026-11-21 · **Status:** decisões do usuário registradas pelo Claude; implementar após a camada de plataforma.

## Objetivo
Durante o Anti-Burla, o usuário não consegue burlar o Chronos **desinstalando-o ou parando-o**, em qualquer sistema.
Fora de escopo: impedir instalar apps que distraem.

## Por que limitar o admin
Admin pleno (root / Administrador / admin do macOS) desfaz qualquer trava de um app comum; "admin pleno, exceto
desinstalar" não é viável sem mecanismos de fabricante (driver antimalware assinado, MDM). Logo, durante o contrato
o admin do usuário é **restrito**.

## Mecânica (igual em todo SO)
1. Ao ativar o Anti-Burla, o app pede a senha de admin **uma vez** (nunca a armazena) → instala/ativa o **guardião
   privilegiado** e aplica o contrato.
2. Guardião acima do usuário: mantém o Chronos instalado e rodando; reinstala/reinicia se removido/parado; registra tentativas.
3. Admin restrito durante o contrato: **manutenção normal permitida** (atualizar o sistema/pacotes, montar discos,
   reiniciar serviços comuns, impressoras/rede); **negado** o que dá admin pleno (shell root, `su`, editores como root,
   `sudo -i`, alterar sudoers/políticas) e tudo que toque o Chronos (parar/remover serviço, apagar arquivos, políticas
   dos navegadores, hosts).
4. Fim do contrato → o guardião restaura o admin original e remove as restrições.

## Quem pode encerrar (decisão do usuário)
- **Autocontrole:** somente saindo do modo Anti-Burla (desafio de texto) ou expirando o **Nuke**. Sem senha de recuperação.
- **Parental:** somente com **autorização do responsável** (pareamento existente).

## Por plataforma (interface na camada de plataforma: `aplicar(prazo, modo)`, `status()`, `liberar(autorização)`)
| SO | Guardião | Admin restrito |
|---|---|---|
| Linux | `chronos-guard` (root, já existe) | remove do `wheel`; `/etc/sudoers.d/chronos-contract` com allowlist; restaura ao fim |
| Windows | serviço como SYSTEM | conta vira usuário padrão durante o contrato; UAC exige credencial que o usuário não tem |
| macOS | LaunchDaemon (root) | remove do grupo `admin`; sudoers restrito |

## Riscos e salvaguardas
- **Allowlist que vaza root:** comandos permitidos não podem abrir shell (ex.: `less`, `systemctl edit`, hooks). A lista
  é curta, com caminhos absolutos e argumentos fixos; testes automatizados tentam escapar dela.
- **Restauração garantida:** o estado original (grupos, sudoers) é salvo antes; o guardião restaura no fim do prazo
  mesmo após reinício; teste de "aplicar → reiniciar → expirar → restaurado".
- **Acesso físico** (pendrive/modo de recuperação) sempre burla: aceito e documentado.

## Implementação
Antigravity (Hydrogen), por etapas: (1) interface + implementação Linux com testes em ambiente simulado (sem tocar o
sistema real nos testes); (2) integração com o fluxo do Anti-Burla e do parental; (3) Windows/macOS junto do porte.
Nada do contrato é aplicado no sistema real sem o usuário iniciar explicitamente.
