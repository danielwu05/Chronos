# Roadmap das próximas QoL

**Data:** 2026-11-21 · **Divisão:** o Antigravity implementa (trabalho pesado); o Claude escreve spec/handoff,
faz ajustes pequenos e revisa/aprova. Cada item vira uma spec curta em `docs/superpowers/specs/` antes de começar.

## Os 5 itens (decisões do Claude; ⚠ = precisa de resposta do usuário)

### A. "Bloquear este site agora" (extensões)
- Botão no popup das extensões (Chrome + Firefox, em sincronia) que cria uma regra SITE para o domínio da aba
  (cota 0 = bloqueio total; opção de 15/30/60 min/dia no próprio popup).
- Novo endpoint `POST /api/rules/quick-block` no `local_api.rs` (mesma autenticação dos endpoints atuais), que chama
  `engine::save_rule`. Apertar regra é sempre permitido, inclusive com o Anti-Burla ativo.
- Domínio normalizado (sem `www.`, só o host registrável); se já existir regra, só reduz a cota (nunca afrouxa).
- **Modelo:** Hydrogen (Rust + JS). **Testes:** Rust do endpoint (cria, não afrouxa, Anti-Burla); JS do popup.

### B. Resumo semanal
- Domingo às 20h (horário local; se o PC estava desligado, na próxima abertura até terça), notificação com:
  tempo total da semana vs. anterior (±%), top 3 apps/sites, e a meta mais estourada.
- Agregação em Rust (`weekly.rs`, função pura sobre `usage_intervals`) + DTO; card "Semana" nas Métricas com o mesmo
  resumo. Marca `weekly_summary_last_sent` em `app_config` para não repetir.
- **Modelo:** Hydrogen. **Testes:** agregação com semanas fixas (virada de semana, semana sem dados, regra excluída).

### C. "Pausa de 5 min" com custo
- Botão na tela de bloqueio e no card da sessão: libera o app/site por 5 min e **desconta da cota de amanhã**.
- Estado em `app_config` (`pause_until_utc`, `pause_entity`, débito pendente aplicado na virada do dia), com
  `trusted_time`; limite de pausas por dia.
- ⚠ **Pergunta 1:** custo 1:1 (5 min hoje = 5 min a menos amanhã) ou com juros (ex.: 1:2)? E quantas pausas por dia?
- ⚠ **Pergunta 2:** com o Anti-Burla ativo, a pausa fica **proibida** (minha recomendação: é um afrouxamento) ou
  permitida por ter custo?
- **Modelo:** Hydrogen (motor de bloqueio — revisão mais rigorosa do Claude: travas do banco, relógio, burlas).

### D. Atalhos globais
- `Alt+Shift+O` abre o Chronos; `Alt+Shift+T` mostra por 3 s, na pílula, o tempo restante do app em foco.
- Mesmo mecanismo do `Alt+Shift+C` (bind em runtime no Hyprland, sem sobrescrever atalhos do usuário, rechecado a
  cada minuto); listados em Configurações → Pílula. Fora do Hyprland: só a bandeja (como hoje).
- **Modelo:** Hydrogen (desktop_pill/daemon). **Testes:** não sobrescreve bind existente; parsing do comando.

### E. Agendas prontas + calendário semanal
- E1: "Modos" com 1 clique — "Modo prova" e "Modo trabalho" (conjunto de regras + janela de horário), editáveis,
  com ativar/desativar; ativar só aperta (permitido sob Anti-Burla); desativar segue a regra do Anti-Burla.
- E2: calendário semanal visual (grade seg–dom × horas) mostrando janelas de bloqueio e modos.
- **Maior item:** entregue em duas specs (E1, depois E2). **Modelo:** Hydrogen (E1), Flash (E2, só UI).

## Ordem e paralelismo (duas instâncias do Antigravity, arquivos disjuntos)
| Onda | Instância 1 | Instância 2 | Conflito evitado |
|---|---|---|---|
| 1 | A (extensões + `local_api.rs`) | B (`weekly.rs` + Métricas) | só B roda o codegen |
| 2 | C (motor) — após as respostas ⚠ | D (pílula/daemon) | só C roda o codegen |
| 3 | E1 | E2 (depois de E1 aprovado) | sequencial |

**Arquivos de tradução (.arb):** só uma instância por onda edita; a outra escreve os textos em
`docs/l10n-pending-<item>.json` e o Claude junta (tarefa pequena).

## Revisão do Claude (cada entrega)
Diff contra a spec; regras do Anti-Burla e catraca (nada pode afrouxar por um caminho novo); `trusted_time` em
tudo que for prazo; travas do banco (nunca ler config com a trava presa); `flutter analyze`, `flutter test`
(inclui overflow/legibilidade), `cargo test`. Itens A–E também entram nos testes de overflow/legibilidade.

## Pedidos novos (2026-11-21) — entram na onda 2
- **Início — cabeçalhos iguais:** o ícone e o nome do grupo (bloqueado) estão maiores que os do Pomodoro. Provável causa:
  `_LiveMonitorCard` em `lib/main.dart` ainda usa ícone 32 + `titleLarge` (não foi migrado para `HomeCardHeader`). Migrar
  para `HomeCardHeader`/`HomeHeroTime`/`HomeProgressBar` e preencher o vazio do bloco de tempo (consumido hoje, reinício da cota).
- **F. Símbolo do grupo:** ao criar/editar uma regra ou grupo, escolher um ícone (grade de ~40 ícones Material
  pertinentes: jogos, vídeo, redes sociais, estudo, trabalho, música, compras, notícias, chat…). Coluna nova `icon TEXT`
  (nome do ícone; nulo → ícone atual por tipo) em `rules` e `whitelist_groups` com migração; exibido na lista de Regras,
  no card do Início, na tela de bloqueio e na pílula (mapa nome→glifo no Rust; desconhecido → ícone por tipo).
  Incluir no backup (export/import). Trocar o ícone nunca afrouxa nada (permitido sob Anti-Burla).
  **Modelo:** Hydrogen (schema + codegen + Dart + pílula).

## Sugestões aprovadas pelo usuário (2026-11-21) — cada uma vira spec curta antes de começar
| # | Item | Toggle | Notas de design (Claude) | Modelo |
|---|---|---|---|---|
| G | **Intenção antes de abrir** | — | Ao abrir app/site com regra: "por quanto tempo?" (5/15/30/cota); ao fim, aviso e bloqueio; a escolha não aumenta a cota (só limita a sessão). Pílula mostra o timer da intenção. | Hydrogen |
| H | **Motivo do bloqueio** | — | Campo opcional "por quê?" na regra/grupo; exibido na tela de bloqueio, na cobertura e no painel da pílula; vai no backup. Editar o motivo nunca afrouxa (livre sob Anti-Burla). | Flash (+coluna no Rust) |
| I | **Sequência de dias na meta** | — | Dias seguidos sem estourar nenhuma cota (feriado/dia inativo não quebra); atual + recorde no Início e no resumo semanal. Cálculo puro em Rust sobre `usage_intervals`. | Hydrogen |
| J | **Sugestões de regra** | — | Top apps/sites dos últimos 7 dias SEM regra → cartão com "Criar regra" (cota = média diária −20%); dispensar some por 30 dias. | Hydrogen |
| K | **Esconder a pílula automaticamente** | ✔ | Em janela em tela cheia (Hyprland `fullscreen`) e durante compartilhamento de tela (portal ScreenCast ativo / apps de chamada com share). Volta sozinha. | Hydrogen |
| L | **Hora de desacelerar** | ✔ | Horário configurável; nos 60 min anteriores, reaproveita o grayscale existente (`global_grayscale`, navegador) e, no Hyprland, aplica um screen shader de tons de cinza progressivo na tela inteira; cotas de lazer encolhem até 0 no horário. Sob Anti-Burla: só pode adiantar o horário, nunca atrasar/desligar. | Hydrogen |
| M | **Banco de tempo** | ✔ | Sobra de cota em dia útil vira crédito (ex.: 50%, teto 2 h) usável sáb/dom; expira no domingo. Ligar/desligar segue o Anti-Burla (desligar não afrouxa; ligar sim → só sem Anti-Burla). Conversa com C (pausa com custo). | Hydrogen |
| N | **Exportar histórico (CSV)** | — | Tempo por app/site por dia, intervalo de datas, em `~/Documents/chronos-historico-AAAAMMDD.csv`; botão nas Métricas. | Flash |
| O | **"Programação" de automações** | — | Ideia do usuário: editor visual estilo Scratch/n8n/Notion (gatilhos → condições → ações). **Discutir antes** (escopo, modelo de dados, segurança com o Anti-Burla). Substitui o antigo item 8 (modo por contexto). | — |
| P | **Esconder a pílula com o app aberto** (pedido 2026-11-26) | ✔ | Janela principal visível → pílula some; heartbeat de 15 s para nunca ficar escondida se o app travar. Padrão desligado. Spec `2026-11-26-pilula-esconde-app-aberto.md`; Android vai na tarefa da pílula Android. | Hydrogen |

**Ordem proposta (depois da onda 2 atual):** H + N (baratos) → G + K → I + J → L + M → E (agendas) → O (só após a conversa).

## Multiplataforma — compartilhamento de tempo entre dispositivos (decisões do usuário, 2026-11-21)
- **Arquitetura:** banco P2P; cada dispositivo grava seus `usage_intervals` (já têm `device_id`/`synced`) e troca
  **intervalos** (não totais); consumo = união dos intervalos. Regras também sincronizam, sem permitir afrouxar o contrato do outro.
- **Transporte:** direto na rede local quando possível; senão **relay**. Em redes restritas (Wi-Fi de faculdade: isolamento
  de clientes, UDP/portas bloqueados) o relay usa **WebSocket sobre TLS na porta 443**, com reserva por HTTPS long-polling.
  Payload **criptografado ponta a ponta** (o relay só repassa). Relay = único componente hospedado (ex.: VPS pequena).
- **Uso simultâneo:** conta **1 vez** quando ao mesmo tempo **no mesmo grupo**; grupos diferentes contam separado.
- Ordem: camada de plataforma → contrato de admin → sincronização.

### Atualização (2026-11-21) — sincronização: local-first com nuvem opcional (substitui o relay)
- **Fonte da verdade:** o banco local de cada aparelho; funciona sozinho, sem internet.
- **Canais plugáveis:** (1) rede local direta, (2) **Bluetooth LE** (reserva 100% local; resolve Wi-Fi de faculdade com
  isolamento de clientes), (3) **nuvem = "caixa de correio cega" num armazenamento do próprio usuário** (pasta no Google
  Drive / Nextcloud / WebDAV) — decisão do usuário: opção (b). Servidor próprio do Chronos fica para depois.
- **Segurança:** pacotes criptografados ponta a ponta; cada registro assinado pela chave do aparelho (guardada no cofre);
  registros em corrente numerada por aparelho → edição é recusada e apagamento é detectado e reenviado. Desligar a
  sincronização não libera nada (cai para a reserva de tempo).
- **Separados sem conexão:** **reserva de tempo** — ao sincronizar, a sobra da cota do dia é dividida entre os aparelhos;
  cada um bloqueia ao esgotar a própria parte; ao reconectar, une os intervalos (simultâneo no mesmo grupo conta 1×) e
  redivide. Divisão padrão proposta pelo Claude: **automática pelo uso recente**, com mínimo de 10 min por aparelho
  (a confirmar com o usuário).

## Pendente (Início)
- Card "Sessão de foco": buraco grande logo abaixo de "nenhuma atividade detectada" (provável `Spacer` do modo `stretch` sem conteúdo abaixo). Corrigir depois.

## Multiplataforma — prioridade (2026-11-21)
- Alvos agora: **Linux (atual) + Windows + Android**. macOS e iOS ficam para depois (a camada de plataforma já os prevê, mas sem implementação).

## Linux universal (pílula/coberturas fora do layer-shell) — decidir junto com o multiplataforma (usuário, 2026-11-22)
- Hoje pílula, cobertura da IA e tela de bloqueio usam layer-shell (não funcionam em X11 nem no GNOME Wayland); a IA de
  tela também depende do Hyprland (`hyprctl`, toplevel export).
- Opções: (1) só a pílula com `PillHost` de reserva X11/XWayland (`_NET_WM_STATE_ABOVE`, ex. `x11rb`); (2) Linux
  universal completo (pílula, coberturas, janela ativa e captura via X11/portais/KDE). Decidir ao começar o multiplataforma.

## Aprovados pelo usuário (2026-11-25)
- Itens 1 (respiro), 2 (tentativas), 5 (linha do tempo), 6 (diário de foco), 7 (lembretes de cota), 8 (Não perturbe),
  9 (widget Android), 10 (bloco do painel rápido) → `specs/2026-11-25-qol-impulso-e-android-design.md` (Q1–Q3).
- 11 (parceiro de responsabilidade, só parental) + sincronização (rede local direta; nuvem do usuário: Drive/OneDrive/
  Dropbox; dados não apagáveis → apagar é inútil e detectável) → `specs/2026-11-25-sync-dispositivos-design.md` (S1–S4).

## Ordem de desenvolvimento (usuário, 2026-11-27) — vale sobre as ordens acima
1. **Multiplataforma primeiro:** terminar Windows e Android.
2. **Depois:** comunicação entre dispositivos (`specs/2026-11-25-sync-dispositivos-design.md`, S1–S4).
3. **Depois:** bugs achados em todas as plataformas (lista abaixo).
4. **Por último:** tradução de tudo (en/zh/zh_Hant) a partir de `build/l10n_untranslated.json` + QA de textos
   (W-7, W-8, W-19, A-7, A-8, B-9). Até lá, texto novo só em `app_pt.arb`.

### Bugs/burlas achados (fila da etapa 3 — não começar antes)
- **Burla do desafio de digitação (Anti-Burla) — W-26, comprovada no Windows e no Android em 2026-11-27.** Spec:
  `specs/2026-11-27-desafio-anti-agente.md`. Dá para usar agentes de IA (ou colar/automatizar) para resolver o
  typing challenge. Ideias a avaliar na spec: bloquear colar/eventos sintéticos, medir cadência humana de teclas,
  texto renderizado como imagem/distorcido (não copiável por leitura de tela/DOM), desafio variável por tentativa.
- **Detox global da pílula sem grayscale de dispositivo:** o detox global aciona o grayscale só no escopo do navegador;
  falta aplicar o grayscale na tela inteira do dispositivo (Linux/Hyprland shader, Windows, Android) junto.

## Prioridade mínima — fim da fila (usuário, 2026-11-27; depois de tudo, inclusive da tradução e das QoL)
- **Barra de título nativa branca:** no Windows (e talvez em outras distros Linux fora do Hyprland) a barra com
  fechar/minimizar/maximizar da janela é a padrão do sistema (branca) e destoa do app. Deve seguir o tema escolhido
  (barra própria desenhada pelo app ou cor da barra nativa conforme o tema claro/escuro).
- **Atualizar os ícones do app** (ícone do executável/atalhos/bandeja nas plataformas).
- **Tema "Warm Studio":** remover (o usuário não gostou da paleta) e substituir por um tema novo, com outra paleta.

## QoL novas aprovadas (usuário, 2026-12-01) — depois da fila atual (MULTI-FIX → PILL-FOCUS → M2)
Cada uma vira spec curta (aprovada pelo usuário) antes do código. Texto novo só em `app_pt.arb`.
- **Q-N1 Silenciar notificações de apps com regra (Android):** app bloqueado (cota esgotada/bloqueio total/foco) não
  mostra notificação (NotificationListenerService); liga/desliga.
- **Q-N2 Modo prova:** um toque bloqueia tudo exceto uma lista curta por N horas, sem desfazer.
- **Q-N3 Contagem de desbloqueios (Android):** quantas vezes o celular foi desbloqueado e o 1º uso do dia, em Métricas.
- **Q-N4 Compartilhar regra por QR/link:** QR (ou link/arquivo se grande) com nome, apps, sites, cota, dias e ícone;
  importar mostra prévia e só ADICIONA/APERTA (nunca afrouxa, mesmo com Anti-Burla); apps de outra plataforma são
  pulados com aviso. Reaproveita `qr_scanner_dialog.dart` e o backup (`api/backup.rs`).
- **Descartadas (2026-12-01):** lista "faça isto em vez", regras por local/Wi-Fi, ganhar tempo com apps bons, pausa
  para os olhos 20-20-20.

## Próxima release (usuário, 2026-12-04)
- **Parental por filho + configuração remota:** `specs/2026-12-04-parental-regras-por-filho.md` (rascunho; perguntas
  abertas antes do plano). Junto com MULTI M3 (Família/pessoas).
