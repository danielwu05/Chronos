// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for English (`en`).
class AppLocalizationsEn extends AppLocalizations {
  AppLocalizationsEn([String locale = 'en']) : super(locale);

  @override
  String get chronosAntiCheatStrictFocusEngine =>
      'Chronos - Anti-Bypass & Strict Focus Engine';

  @override
  String get chronosFocusEngine => 'Chronos Focus Engine';

  @override
  String get reiniciarBancoDeDados => 'Reset database?';

  @override
  String get desejaResetarCompletamenteOSqliteIntervalos =>
      'Fully reset SQLite? Intervals will be cleared, the ratchet unlocked and the initial setup restarted.';

  @override
  String get cancelar => 'Cancel';

  @override
  String get reiniciarTudo => 'Reset everything';

  @override
  String get parentalPai => 'Parental (Parent)';

  @override
  String get parentalFilho => 'Parental (Child)';

  @override
  String get autoControle => 'Self-control';

  @override
  String focoP0(Object p0) {
    return 'Focus: $p0';
  }

  @override
  String get autoDeteccaoAtiva => 'Auto-detection on';

  @override
  String get deteccaoAutomatica => 'Automatic detection';

  @override
  String get antiCheatOff => 'Anti-Bypass: OFF';

  @override
  String nukeP0DP1(Object p0, Object p1) {
    return 'Nuke: ${p0}d $p1';
  }

  @override
  String nukeP0(Object p0) {
    return 'Nuke: $p0';
  }

  @override
  String get antiCheatAtivo => 'Anti-Bypass on';

  @override
  String get refazerCadastroTrocarModo => 'Redo setup / Change mode';

  @override
  String get instalarExtensoesNosNavegadores => 'Install browser extensions';

  @override
  String get sairDoAntiCheatDebug => '🛠️ Exit Anti-Bypass (Debug)';

  @override
  String get reiniciarBancoCompleto => 'Reset whole database';

  @override
  String get zerarConsumoDiario => 'Reset daily usage';

  @override
  String destravarCatracaP0(Object p0) {
    return 'Unlock ratchet ($p0)';
  }

  @override
  String get restaurarTokens2 => 'Restore tokens (+2)';

  @override
  String get tempoDeTela => 'Screen time';

  @override
  String get monitorEmTempoReal => 'Real-time monitor';

  @override
  String get estatisticas => 'Statistics';

  @override
  String get metricasDeConsumo => 'Usage metrics';

  @override
  String get regrasWhitelist => 'Rules & Whitelist';

  @override
  String get limitesEGrupos => 'Limits and groups';

  @override
  String get configuracoes => 'Settings';

  @override
  String get aparenciaEAlertas => 'Appearance and alerts';

  @override
  String get quarentena => 'Quarantine';

  @override
  String get modoNukeBloqueios => 'Nuke mode & blocks';

  @override
  String get sqliteTestes => 'SQLite / Tests';

  @override
  String get depuracaoDoBanco => 'Database debugging';

  @override
  String get chronos => 'Chronos';

  @override
  String get focusEngine => 'Focus Engine';

  @override
  String get alternarParaModoClaro => 'Switch to light mode';

  @override
  String get alternarParaModoEscuro => 'Switch to dark mode';

  @override
  String get modoClaro => 'Light mode';

  @override
  String get modoEscuro => 'Dark mode';

  @override
  String get estatisticasDeConsumoHistorico => 'Usage statistics & history';

  @override
  String get regrasDeBloqueioWhitelist => 'Block rules & whitelist';

  @override
  String get configuracoesGeraisNotificacoes =>
      'General settings & notifications';

  @override
  String get quarentenaModoNuke => 'Quarantine & Nuke mode';

  @override
  String get bancoDeDadosTestesSqlite => 'Database & SQLite tests';

  @override
  String get debugSairDoAntiCheat => '🛠️ [DEBUG] Exit Anti-Bypass';

  @override
  String get instalarExtensoesEmNavegadores => 'Install extensions in browsers';

  @override
  String get acoesGlobais => 'Global actions';

  @override
  String get telaDeCadastro => 'Setup screen';

  @override
  String get debugSairDoAntiCheatImediatamente =>
      '🛠️ [DEBUG] Exit Anti-Bypass now';

  @override
  String get instalarExtensoesEmTodosNavegadores =>
      'Install extensions in all browsers';

  @override
  String get acoesConfiguracao => 'Actions & settings';

  @override
  String get tempo => 'Time';

  @override
  String get metricas => 'Metrics';

  @override
  String get regras => 'Rules';

  @override
  String get ajustes => 'Settings';

  @override
  String get nuke => 'Nuke';

  @override
  String get sqlite => 'SQLite';

  @override
  String get sincronizandoComOMotorDeMonitoramento =>
      'Syncing with the monitoring engine...';

  @override
  String get tentarConectarAgora => 'Try to connect now';

  @override
  String get etapaInicialTesteAQualquerMomento =>
      'Initial step: try setting up and customizing blocks at any time.';

  @override
  String get voltarAoCadastro => 'Back to setup';

  @override
  String p0SessoesAtivasSimultaneamenteOTempo(Object p0) {
    return '⚡ $p0 sessions active at once! Screen time is being tracked in parallel.';
  }

  @override
  String get sessao => 'Session';

  @override
  String get emExecucao => 'Running';

  @override
  String get tempoAtivo => 'ACTIVE TIME';

  @override
  String consumidoHojeP0(Object p0) {
    return 'Used today: $p0';
  }

  @override
  String limiteP0P1(Object p0, Object p1) {
    return 'Limit: $p0 ($p1%)';
  }

  @override
  String get catracaAtiva => 'Ratchet on';

  @override
  String tokensP02(Object p0) {
    return 'Tokens: $p0/2';
  }

  @override
  String limiteDeTempoDeTelaP0(Object p0, Object p1) {
    return 'Screen time limit: $p0 ($p1%)';
  }

  @override
  String get controlesDeTempoDeTelaCatraca => 'Screen time & ratchet controls';

  @override
  String get reduzirTempoDeTelaTeste15s => 'Reduce screen time (15s test)';

  @override
  String get tentarAumentarTempoDeTela2h => 'Try to increase screen time (+2h)';

  @override
  String get trancarCatraca24h => 'Lock ratchet (24h)';

  @override
  String get catracaTrancadaPor24hAumentosProibidos =>
      'Ratchet locked for 24h! Increases are forbidden.';

  @override
  String get usarTokenDeEmergencia1h => 'Use emergency token (+1h)';

  @override
  String get bemVindoAoChronos => 'Welcome to Chronos';

  @override
  String get seuMotorDeFocoEstritoE =>
      'Your strict focus and productivity engine for Linux.\nHow do you plan to use this app?';

  @override
  String get controlePessoalAutoControle => 'Personal control (Self-control)';

  @override
  String get paraGerenciarSeuProprioTempoE =>
      'To manage your own time and studies.';

  @override
  String get modoCatracaRatchetReducoesSaoImediatas =>
      'Ratchet mode: reductions apply immediately, increases are blocked.';

  @override
  String get t2TokensMensaisDeEmergencia1h =>
      '2 monthly emergency tokens (+1h with a 24h leisure-lock penalty).';

  @override
  String get bloqueioAtivoComSobreposicaoDeJanela =>
      'Active blocking with window overlay and automatic media pause.';

  @override
  String get configurarBloqueiosPessoais => 'Set up personal blocks';

  @override
  String get controleParentalSupervisao => 'Parental control (Supervision)';

  @override
  String get paraPaisEResponsaveisGerenciaremDispositivos =>
      'For parents and guardians to manage their dependents\' devices.';

  @override
  String get dispositivoDoDependenteProtegidoContraAlteracoes =>
      'Dependent\'s device protected against changes and workarounds.';

  @override
  String get pareamentoSeguroViaQrCodeOu =>
      'Secure pairing via QR code or master password.';

  @override
  String get gestaoDeAprovacaoDeBinariosE =>
      'Approval of programs and app quarantine.';

  @override
  String get configurarControleParental => 'Set up parental control';

  @override
  String get personalizacaoDeBloqueioTempoDeTela =>
      'Customize blocks & screen time';

  @override
  String get ajusteOTempoDeTelaDiario =>
      'Set the initial daily screen time and the strictness level';

  @override
  String get distracoesABloquear => 'Distractions to block';

  @override
  String get adicionarAppOuSite => 'Add app or site';

  @override
  String get nenhumaSessaoPreConfiguradaCliqueEm =>
      'No preset sessions.\nClick \"Add app or site\" above to create your own sessions.';

  @override
  String get tempoDeTelaDiario => 'Daily screen time:';

  @override
  String get bloqueioTotal => 'Full block';

  @override
  String get t15Min => '15 min';

  @override
  String get t30Min => '30 min';

  @override
  String get t1Hora => '1 hour';

  @override
  String get t2Horas => '2 hours';

  @override
  String get diretrizesDeEnforcementDoChronos => 'Chronos enforcement rules';

  @override
  String get ativarTravaDaCatraca24hIniciais =>
      'Turn on ratchet lock (first 24h)';

  @override
  String get impedeAumentosDeTempoDeTela =>
      'Blocks screen time increases on the first day. You can only reduce screen time.';

  @override
  String get sequestroVisualDeFocoAlwaysOn =>
      'Visual focus takeover (always-on-top fullscreen)';

  @override
  String get maximizaETravaAJanelaDo =>
      'Maximizes and locks the Chronos window on top when screen time runs out.';

  @override
  String get pausaAtivaDeMidiaPlayerctlMpris2 =>
      'Active media pause (playerctl / MPRIS2)';

  @override
  String get interrompeAutomaticamenteVideosEMusicasEm =>
      'Automatically stops videos and music playing in the background.';

  @override
  String get salvarBloqueiosEIniciarChronos => 'Save blocks and start Chronos';

  @override
  String get controleParental => 'Parental control';

  @override
  String get qualEOPapelDesteComputador =>
      'What is this computer\'s role in the family?';

  @override
  String get dispositivoDoResponsavelPaiMae => 'Guardian\'s device (Parent)';

  @override
  String get esteComputadorTeraAutoridadeParaControlar =>
      'This computer will have authority to control rules and screen time.';

  @override
  String get recebeSolicitacoesDeEmergenciaEAprovacoes =>
      'Receives emergency requests and quarantine approvals.';

  @override
  String get conectaAoComputadorDoFilhoUsando =>
      'Connects to the child\'s computer using a QR code or password.';

  @override
  String get configurarComoDispositivoPai => 'Set up as parent device';

  @override
  String get dispositivoDoDependenteFilho => 'Dependent\'s device (Child)';

  @override
  String get esteComputadorSeraMonitoradoEProtegido =>
      'This computer will be monitored and protected against distractions.';

  @override
  String get asAlteracoesDeTempoDeTela =>
      'Screen time changes require the guardian\'s authorization or password.';

  @override
  String get exibeQrCodeECodigoPin =>
      'Shows a QR code and PIN for the guardian to connect.';

  @override
  String get configurarComoDispositivoFilho => 'Set up as child device';

  @override
  String chronosPairCodeP0(Object p0) {
    return 'chronos://pair?code=$p0';
  }

  @override
  String get pareamentoDispositivoFilho => 'Pairing: child device';

  @override
  String get pareamentoDispositivoDoResponsavel => 'Pairing: guardian device';

  @override
  String get conecteEsteComputadorAoAplicativoDo =>
      'Connect this computer to the guardian\'s app using a QR code or PIN/password.';

  @override
  String get escaneieOQrCodeOuInsira =>
      'Scan the QR code or enter the PIN shown on the child\'s device.';

  @override
  String get viaQrCode => 'Via QR code';

  @override
  String get viaSenhaPin => 'Via password / PIN';

  @override
  String get concluirEIniciarProtecao => 'Finish and start protection';

  @override
  String get concluirEAbrirPainelDoResponsavel =>
      'Finish and open the guardian panel';

  @override
  String get protecaoObrigatoriaEmTodosOsNavegadores =>
      'Mandatory protection in all browsers';

  @override
  String get configuraTodosOsNavegadoresDoDispositivo =>
      'Sets up every browser on this device to show remaining time and apply HTML/CSS filters (Shorts, home feed, grayscale). Removal is only allowed after the Anti-Bypass check.';

  @override
  String get instalandoConfigurando => 'Installing & configuring...';

  @override
  String get instalarAtualizarEmTodosOsNavegadores =>
      'Install / update in all browsers';

  @override
  String get terminalAbertoDigiteSuaSenhaSudo =>
      'Terminal opened! Type your sudo password once to finish the Guard.';

  @override
  String executeManualmenteP0(Object p0) {
    return 'Run manually: $p0';
  }

  @override
  String get terminalAbertoDigiteSuaSenhaSudo2 =>
      'Terminal opened! Type your sudo password just once.';

  @override
  String executeNoTerminalP0(Object p0) {
    return 'Run in the terminal: $p0';
  }

  @override
  String get aponteODispositivoDoResponsavelPara =>
      'Point the guardian\'s device at this QR code.';

  @override
  String get seEstiverUsandoAVersaoMobile =>
      'If you are using the mobile version or a camera, point it at the QR code on the child\'s screen.';

  @override
  String get ouColeAChaveUriDo => 'Or paste the QR code key/URI here';

  @override
  String get chronosPairId => 'chronos://pair?id=...';

  @override
  String get codigoPinDePareamentoDesteDispositivo =>
      'Pairing PIN of this device:';

  @override
  String get definirSenhaMestraDeDesbloqueioLocal =>
      'Set a local unlock master password (optional)';

  @override
  String get digiteUmaSenhaParaAlterarTempo =>
      'Type a password to change screen time in person';

  @override
  String get digiteOCodigoPinOuSenha =>
      'Type the PIN or password shown on the child\'s screen:';

  @override
  String get chrXxxxOuSenha => 'CHR-XXXX or password';

  @override
  String get validarEParear => 'Validate and pair';

  @override
  String get orgKdeStatusnotifierwatcher => 'org.kde.StatusNotifierWatcher';

  @override
  String get abrirChronos => 'Open Chronos';

  @override
  String get desinstalarChronos => 'Uninstall Chronos…';

  @override
  String get antiBurlaAtivoOChronosNao =>
      'Anti-Bypass is on: Chronos cannot be uninstalled while it is on.';

  @override
  String get chronosFocus => 'Chronos Focus';

  @override
  String get chronosMonitoramentoAtivo => 'Chronos - Monitoring on';

  @override
  String oAplicativoP0EstaSendoMonitorado(Object p0, Object p1) {
    return 'The app \"$p0\" is being monitored in the session \"$p1\".';
  }

  @override
  String get chronosTempoDeTelaRestante => 'Chronos - Remaining screen time';

  @override
  String p0RestamApenasP1MinutoP2(Object p0, Object p1) {
    return '$p0: only $p1 min of screen time left!';
  }

  @override
  String get chronosTempoDeTelaEsgotado => 'Chronos - Screen time used up';

  @override
  String p0OTempoDeTelaDiario(Object p0) {
    return '$p0: today\'s screen time is completely used up!';
  }

  @override
  String chronosAlertaPeriodicoP0Min(Object p0) {
    return 'Chronos - Periodic alert ($p0 min)';
  }

  @override
  String p0P1MinUtilizadosHojeRestam(Object p0, Object p1, Object p2) {
    return '$p0: $p1 min used today • $p2 min of screen time left.';
  }

  @override
  String get todas => 'All';

  @override
  String get jogos => 'Games';

  @override
  String get navegadores => 'Browsers';

  @override
  String get comunicacao => 'Communication';

  @override
  String get internet => 'Internet';

  @override
  String get midia => 'Media';

  @override
  String get desenvolvimento => 'Development';

  @override
  String get escritorio => 'Office';

  @override
  String get graficos => 'Graphics';

  @override
  String get educacao => 'Education';

  @override
  String get sistema => 'System';

  @override
  String get utilitarios => 'Utilities';

  @override
  String get outros => 'Other';

  @override
  String adicionarTagP0(Object p0) {
    return 'Add tag: $p0';
  }

  @override
  String get nomeDaTagExRedesSociais =>
      'Tag name (e.g. Social media, Work, Games)';

  @override
  String get adicionarTag => 'Add tag';

  @override
  String p0JaFoiAdicionadoAoGrupo(Object p0) {
    return '\"$p0\" is already in the group.';
  }

  @override
  String get sessaoDeFoco => 'Focus session';

  @override
  String get listaBranca => 'Whitelist';

  @override
  String get selecionePeloMenosUmAplicativoOu =>
      'Select at least one app or site for the group.';

  @override
  String p0HP1Min(Object p0, Object p1) {
    return '$p0 h $p1 min';
  }

  @override
  String get editarGrupoDeListaBranca => 'Edit whitelist group';

  @override
  String get novoGrupoDeListaBranca => 'New whitelist group';

  @override
  String get adicionarAplicativosSitesAoGrupo =>
      'Add apps / sites to the group';

  @override
  String get editarSessaoDeFoco => 'Edit focus session';

  @override
  String get criarSessaoDeFoco => 'Create focus session';

  @override
  String get appsESitesNaListaBranca =>
      'Whitelisted apps and sites will NEVER be blocked or closed, even if they are in other groups.';

  @override
  String get digiteONomeDoGrupoDe =>
      'Type the whitelist group name (e.g. Study tools)...';

  @override
  String get digiteONomeDaSessaoDe =>
      'Type the focus session name (e.g. Distractions & leisure)...';

  @override
  String get nomeDoGrupoDeListaBranca => 'Whitelist group name';

  @override
  String get nomeDaSessaoDeFoco => 'Focus session name';

  @override
  String aplicativosP0(Object p0) {
    return 'Apps ($p0)';
  }

  @override
  String sitesEPalavrasP0(Object p0) {
    return 'Sites and words ($p0)';
  }

  @override
  String youtubeP0(Object p0) {
    return 'YouTube ($p0)';
  }

  @override
  String p0AppsP1Sites(Object p0, Object p1) {
    return '$p0 apps • $p1 sites';
  }

  @override
  String get salvarListaBranca => 'Save whitelist';

  @override
  String get salvarAppsNoGrupo => 'Save apps in the group';

  @override
  String get avancarTempoDeTelaRegras => 'Next: screen time & rules';

  @override
  String get buscarPorNomeExecutavelOuTag =>
      'Search by name, executable or tag (e.g. Games, Media)...';

  @override
  String get selecionarTudo => 'Select all';

  @override
  String get limpar => 'Clear';

  @override
  String get carregandoAplicativosInstalados => 'Loading installed apps...';

  @override
  String get nenhumAplicativoEncontradoParaOFiltro =>
      'No app found for this filter/tag.';

  @override
  String get limparFiltroDeTag => 'Clear tag filter';

  @override
  String get filtrarPorTag => 'Filter by tag';

  @override
  String get jaNoGrupo => 'Already in the group';

  @override
  String get tag => '+ Tag';

  @override
  String get videosDessesTiposNaoDescontamO =>
      'Videos of these types don\'t use YouTube screen time. Use the cap to limit how much time per day is exempt (empty = no cap).';

  @override
  String get tetoMinDia => 'Cap (min/day)';

  @override
  String get semTeto => 'no cap';

  @override
  String get digiteDominioOuPalavraChaveEx =>
      'Type a domain or keyword (e.g. youtube.com, reels, shorts)...';

  @override
  String get adicionar => 'Add';

  @override
  String sitesEPalavrasChaveAdicionadosP0(Object p0) {
    return 'Sites and keywords added ($p0):';
  }

  @override
  String get limparNovos => 'Clear new';

  @override
  String get limparTodos => 'Clear all';

  @override
  String get nenhumSiteOuPalavraChaveAdicionado =>
      'No site or keyword added to this session yet.';

  @override
  String p0JaNoGrupo(Object p0) {
    return '$p0 (already in the group)';
  }

  @override
  String editarTempoDeBloqueioP0(Object p0) {
    return 'Edit block time: $p0';
  }

  @override
  String tempoDeTelaP0(Object p0) {
    return 'Screen time: $p0';
  }

  @override
  String sessaoP0(Object p0) {
    return 'Session: $p0';
  }

  @override
  String get grupoDeFocoUnificado => 'UNIFIED FOCUS GROUP';

  @override
  String p0AplicativosEP1SitesInclusos(Object p0, Object p1) {
    return '$p0 apps and $p1 sites included.';
  }

  @override
  String get todosOsAplicativosESitesDesta =>
      'All apps and sites in this session share the same daily screen time quota.';

  @override
  String get limiteDeTempoDeTelaRelogio => 'Screen time limit (digital clock):';

  @override
  String get bloqueioTotal2 => 'FULL BLOCK';

  @override
  String get nenhumAcessoPermitidoDuranteODia =>
      'No access allowed during the day';

  @override
  String p0DeUsoPermitido(Object p0) {
    return '$p0 of use allowed';
  }

  @override
  String get bloquearTotalmente0MinDeTempo =>
      'Block completely (0 min of screen time)';

  @override
  String get impedeQualquerInicializacaoDoGrupoImediatamente =>
      'Prevents any app in the group from starting, right away';

  @override
  String get tempoDeTelaDiferenciadoNoFinal =>
      'Different screen time on weekends';

  @override
  String get permiteConfigurarMaisTempoParaSabado =>
      'Lets you set more time for Saturday and Sunday';

  @override
  String tempoFimDeSemanaP0(Object p0) {
    return 'Weekend time: $p0';
  }

  @override
  String get tempoDeTelaDiferenciadoEmFeriados =>
      'Different screen time on holidays';

  @override
  String valeNosFeriadosNacionaisENas(Object p0) {
    return 'Applies on national holidays and on the dates you add in Settings. Takes priority over the weekend.$p0';
  }

  @override
  String tempoEmFeriadosP0(Object p0) {
    return 'Holiday time: $p0';
  }

  @override
  String get diasDaSemanaAtivos => 'Active weekdays:';

  @override
  String get todos => 'All';

  @override
  String get diasUteis => 'Weekdays';

  @override
  String get finsDeSemana => 'Weekends';

  @override
  String get seg => 'Mon';

  @override
  String get ter => 'Tue';

  @override
  String get qua => 'Wed';

  @override
  String get qui => 'Thu';

  @override
  String get sex => 'Fri';

  @override
  String get sab => 'Sat';

  @override
  String get dom => 'Sun';

  @override
  String get bloqueioPorJanelaDeHorario => 'Block by time window';

  @override
  String get bloqueiaOGrupoDentroDeUm =>
      'Blocks the group during a fixed time of day';

  @override
  String inicioP0(Object p0) {
    return 'Start: $p0';
  }

  @override
  String fimP0(Object p0) {
    return 'End: $p0';
  }

  @override
  String get modo => 'Mode:';

  @override
  String get bloquearDentro => 'Block inside';

  @override
  String get permitirSomenteDentro => 'Allow only inside';

  @override
  String get notificacaoPorTempoRestante => 'Remaining-time notification';

  @override
  String get avisaAos155E1 =>
      'Warns at 15, 5 and 1 minutes before screen time ends';

  @override
  String get notificacaoPeriodica => 'Periodic notification';

  @override
  String get emiteLembretesRegularesEnquantoASessao =>
      'Sends regular reminders while the session is in use';

  @override
  String get intervaloDaNotificacaoPeriodica =>
      'Periodic notification interval:';

  @override
  String aCadaP0Min(Object p0) {
    return 'Every $p0 min';
  }

  @override
  String get salvarGrupoDeFoco => 'Save focus group';

  @override
  String get permitaAExtensaoNoAnonimo => 'Allow the extension in incognito';

  @override
  String get abrirNosNavegadores => 'Open in browsers';

  @override
  String get entendi => 'Got it';

  @override
  String get guiaAnonimaBloqueadaNosNavegadores =>
      'Incognito blocked in browsers.';

  @override
  String get guiaAnonimaLiberada => 'Incognito allowed.';

  @override
  String get nenhumNavegadorChromiumEncontrado => 'No Chromium browser found.';

  @override
  String abertoEmP0(Object p0) {
    return 'Opened in $p0: turn on \"Allow in Incognito\" in the Chronos extension.';
  }

  @override
  String get ativarProtecaoPorDns => 'Turn on DNS protection?';

  @override
  String get oDnsFamiliaPassaAValer =>
      'The family DNS applies to the whole computer. Some apps and networks may lose features:\n\n• school, company or hotel networks that block external DNS may lose internet;\n• internal network sites and services (intranet, printers by name) may not open;\n• VPNs, online games, streaming apps or containers (Docker) may fail to resolve addresses;\n• the router\'s DNS and the browsers\' \"secure DNS\" stop being used.\n\nTurning it off later asks for the admin password, and is locked while Anti-Bypass is on.';

  @override
  String get entendiAtivar => 'Got it, turn on';

  @override
  String get filtroDeConteudoAdulto => 'Adult content filter';

  @override
  String get modoParentalOFiltroFicaSempre =>
      'Parental mode: the filter is always on.';

  @override
  String get ativarFiltro => 'Turn on filter';

  @override
  String get bloqueiaSitesAdultosComATela =>
      'Blocks adult sites with the Chronos block screen.';

  @override
  String get bloquearGuiaAnonimaEConvidado => 'Block incognito and guest mode';

  @override
  String impedeJanelasAnonimasPrivadasEO(Object p0) {
    return 'Blocks incognito/private windows and guest mode in all browsers$p0. Allowing them asks for the admin password and is locked while Anti-Bypass is on.';
  }

  @override
  String get permitirAExtensaoNoAnonimoAbrir =>
      'Allow the extension in incognito (open in browsers)';

  @override
  String extensaoPermitidaNoAnonimoEmP0(Object p0) {
    return 'Extension allowed in incognito in $p0 open browser(s).';
  }

  @override
  String extensaoSemPermissaoNoAnonimoEm(Object p0, Object p1, Object p2) {
    return 'Extension not allowed in incognito in $p0 of $p1 browser(s)$p2.';
  }

  @override
  String get filtroLigadoMasNadaEstaBloqueando =>
      'Filter on, but nothing is blocking: turn on the adult sites list, SafeSearch or DNS.';

  @override
  String get filtroLigadoMasNadaEstaBloqueandoWindows =>
      'Filtro ligado, mas nada está bloqueando: ligue a lista de sites adultos ou o SafeSearch.';

  @override
  String get listaDeSitesAdultos => 'Adult sites list';

  @override
  String p0SitesConhecidosAtualizaTodaSemana(Object p0) {
    return '$p0 known sites (updated every week).';
  }

  @override
  String get baixandoALista => 'Downloading the list…';

  @override
  String get iaDeImagensLocal => 'Image AI (local)';

  @override
  String get desfocaImagensAteUmModeloDe =>
      'Blurs images until an AI model running on your computer checks them; 18+ ones stay blurred and pages with several are blocked. Nothing is sent out.';

  @override
  String get safesearchForcado => 'Forced SafeSearch';

  @override
  String get googleBingEDuckduckgoEmModo =>
      'Google, Bing and DuckDuckGo in safe mode; YouTube in Restricted Mode.';

  @override
  String get protecaoPorDnsComputadorInteiro =>
      'DNS protection (whole computer)';

  @override
  String get usaUmDnsFamiliaEmTodo =>
      'Uses a family DNS across the system: covers every browser and app. Applied by Chronos Guard (turning it off asks for the admin password).';

  @override
  String get dnsFamiliaIndisponivelWindows =>
      'Ainda não disponível no Windows: o DNS deste computador não é alterado.';

  @override
  String get dnsFamiliaSalvaSemEfeitoWindows =>
      'Esta opção está salva como ligada, mas não protege este computador.';

  @override
  String get dnsFamiliaDesligarOpcaoSalva => 'Desligar opção salva';

  @override
  String get servicoDeDnsFamilia => 'Family DNS service';

  @override
  String get dnsDoChronosDesligadoMasO =>
      'Chronos DNS is off, but the network\'s DNS (router/provider) already filters adult content — only on this network.';

  @override
  String get dnsDoSistemaNormalSemDns => 'System DNS: normal (no family DNS).';

  @override
  String dnsDoSistemaP0AtivoP1(Object p0, Object p1) {
    return 'System DNS: $p0 on$p1.';
  }

  @override
  String get registrarTentativas => 'Log attempts';

  @override
  String anotaDataESiteDeCada(Object p0) {
    return 'Records the date and site of each block$p0.';
  }

  @override
  String get ultimasTentativas => 'Latest attempts';

  @override
  String get verHistoricoCompleto => 'See full history';

  @override
  String get excecoesSitesNuncaBloqueadosPorEste =>
      'Exceptions (sites never blocked by this filter)';

  @override
  String get exSiteDaEscolaCom => 'e.g. school-site.com';

  @override
  String get hoje => 'Today';

  @override
  String get t7Dias => '7 days';

  @override
  String get t30Dias => '30 days';

  @override
  String get tudo => 'All';

  @override
  String get listaDeSites => 'site list';

  @override
  String get reddit => 'Reddit';

  @override
  String get iaDeImagens => 'image AI';

  @override
  String get historicoDeTentativas => 'Attempt history';

  @override
  String p0TentativaS(Object p0) {
    return '$p0 attempt(s)';
  }

  @override
  String get nenhumaTentativaNestePeriodo => 'No attempts in this period.';

  @override
  String get fechar => 'Close';

  @override
  String p0HP1M(Object p0, Object p1) {
    return '${p0}h ${p1}m';
  }

  @override
  String get semDados => 'No data';

  @override
  String get estatisticasDeTempoDeTela => 'Screen time statistics';

  @override
  String get consumoConsolidadoTendenciasSemanaisERanking =>
      'Overall usage, weekly trends and a ranking of apps and sites.';

  @override
  String get atualizar => 'Refresh';

  @override
  String get consumoHoje => 'Usage today';

  @override
  String get tempoEmAppsSitesMonitorados => 'Time in monitored apps/sites';

  @override
  String get mediaSemanal => 'Weekly average';

  @override
  String get baseadoNosUltimos7Dias => 'Based on the last 7 days';

  @override
  String get diaDePico => 'Peak day';

  @override
  String get tendenciaVsSemanaAnterior => 'Trend vs. previous week';

  @override
  String get estavel => 'Stable';

  @override
  String get maisTempoDeTela => 'More screen time';

  @override
  String get menosTempoDeTela => 'Less screen time';

  @override
  String get appsSitesMonitorados => 'Monitored apps/sites';

  @override
  String get mediaDiaria => 'Daily average';

  @override
  String get ultimos7Dias => 'Last 7 days';

  @override
  String get tendencia => 'Trend';

  @override
  String get maisTela => 'More screen';

  @override
  String get menosTela => 'Less screen';

  @override
  String get tempoIsentoNoYoutubeListaBranca =>
      'Exempt time on YouTube (whitelist)';

  @override
  String p0P1Em7Dias(Object p0, Object p1) {
    return '$p0: $p1 in 7 days';
  }

  @override
  String get consumoDiarioNosUltimos7Dias => 'Daily usage in the last 7 days';

  @override
  String totalP0(Object p0) {
    return 'Total: $p0';
  }

  @override
  String get nenhumDadoDiarioRegistrado => 'No daily data recorded.';

  @override
  String get top5AppsSitesMaisConsumidos =>
      'Top 5 most used apps & sites (last 7 days)';

  @override
  String get nenhumaAtividadeRegistradaNaSemanaAinda =>
      'No activity recorded this week yet.';

  @override
  String p0DoTotal(Object p0) {
    return '$p0% of total';
  }

  @override
  String get colarNaoEPermitidoDigiteO =>
      '❌ Pasting is not allowed: type the text.';

  @override
  String get erroDetectadoNoModoStayfocusdQualquer =>
      '❌ Mistake detected! In StayFocusd mode any wrong character resets the whole text. Type very carefully!';

  @override
  String get selecioneUmaDuracaoValidaMaiorQue =>
      'Select a valid duration longer than 0 minutes for Nuke mode.';

  @override
  String get ativarOAntiBurla => 'Turn on Anti-Bypass?';

  @override
  String enquantoOAntiBurlaEstiverAtivo(Object p0) {
    return 'While Anti-Bypass is on:\n\n• Chronos CANNOT be uninstalled;\n• it keeps running in the background and reopens by itself if closed;\n• rules, filters and extensions cannot be loosened.\n\n$p0';
  }

  @override
  String get noModoNukeIssoSoAcaba =>
      'In Nuke mode this only ends when the time is up.';

  @override
  String get paraDesativarSeraPrecisoCompletarO =>
      'To turn it off you will have to complete the challenge.';

  @override
  String modoNukeAtivadoPorP0Configuracoes(Object p0) {
    return '☢️ Nuke mode on for $p0! Settings and extensions locked.';
  }

  @override
  String get modoAntiCheatAtivadoComDesafio =>
      '🛡️ Anti-Bypass mode on with strict challenge!';

  @override
  String erroAoAtivarP0(Object p0) {
    return 'Error turning on: $p0';
  }

  @override
  String get antiCheatDesativadoComSucessoModificacoes =>
      '🔓 Anti-Bypass turned off! Changes allowed.';

  @override
  String erroP0(Object p0) {
    return 'Error: $p0';
  }

  @override
  String get protecaoAntiCheatAtiva => 'Anti-Bypass protection on';

  @override
  String get configurarModoAntiCheat => 'Set up Anti-Bypass mode';

  @override
  String get oAntiCheatImpedeVoceDe =>
      'Anti-Bypass stops you from getting around Chronos, unblocking or raising limits in weak moments, and protects the extension from removal.';

  @override
  String get escolhaOMetodoDeTravamento => 'Choose the lock method:';

  @override
  String get desafioDeDigitacaoEstritoEstiloStayfocusd =>
      'Strict typing challenge (StayFocusd style)';

  @override
  String get qualquerTentativaDeDesativarOuAumentar =>
      'Any attempt to turn it off or raise screen time limits requires retyping a long commitment text without a single mistake. One wrong character? The text resets!';

  @override
  String get modoNukeBloqueioTotalPorTempo =>
      'Nuke mode (full block for a period)';

  @override
  String get trava100OChronosPorUm =>
      'Locks Chronos 100% for a period of time. During it there is NO way to unlock or change anything until the time ends.';

  @override
  String get duracaoDoTravamentoNukeScrollPara =>
      'Nuke lock duration (scroll to adjust):';

  @override
  String ativarModoNukeP0(Object p0) {
    return 'TURN ON NUKE MODE ($p0)';
  }

  @override
  String get ativarAntiCheatRestrito => 'TURN ON STRICT ANTI-BYPASS';

  @override
  String get modoNukeEmAndamento => 'NUKE MODE RUNNING';

  @override
  String get nenhumaAlteracaoDeTempoDeTela =>
      'No changes to screen time, rules or extension removal are allowed until this time expires.';

  @override
  String get desafioDeDigitacaoStayfocusd => 'StayFocusd typing challenge';

  @override
  String get paraDestravarOAplicativoELiberar =>
      'To unlock the app and allow changes, type exactly the text below without a single mistake:';

  @override
  String progressoP0P1Caracteres(Object p0, Object p1) {
    return 'Progress: $p0 / $p1 characters';
  }

  @override
  String get comeceADigitarOTextoAqui => 'Start typing the text here...';

  @override
  String get destravarAntiCheat => 'UNLOCK ANTI-BYPASS';

  @override
  String get debugDesativarAntiCheatImediatamente =>
      '🛠️ Debug: turn off Anti-Bypass now';

  @override
  String get debugAntiCheatENukeDesativados =>
      '🛠️ [DEBUG] Anti-Bypass and Nuke turned off!';

  @override
  String get instalarAtualizarExtensaoEmTodosNavegadores =>
      'Install / update extension in all browsers';

  @override
  String get pacoteEmbutido => 'Bundled package';

  @override
  String get atualizarGuard => 'Update Guard';

  @override
  String get politicaGuard => 'Guard policy';

  @override
  String get ativoNosNavegadores => 'Active in browsers';

  @override
  String get nenhumNavegadorSuportadoDetectado =>
      'No supported browser detected.';

  @override
  String get protegidoPeloProxySeletivoLocal127 =>
      'Protected by the local selective proxy (127.0.0.1:4546) + CA certificate — Firefox Release doesn\'t list unsigned .xpi files in about:addons, but blocks and HTML/CSS filters work normally.';

  @override
  String get instalacaoManualFallbackAvancado =>
      'Manual install / advanced fallback';

  @override
  String get baixarChromeZip => 'Download Chrome (.zip)';

  @override
  String extensaoSalvaEmP0(Object p0) {
    return 'Extension saved to: $p0';
  }

  @override
  String get erroAoSalvarZipEmDownloads => 'Error saving the zip to Downloads.';

  @override
  String get baixarFirefoxXpi => 'Download Firefox (.xpi)';

  @override
  String get erroAoSalvarXpiEmDownloads => 'Error saving the xpi to Downloads.';

  @override
  String get ativarNoChromeManual => 'Turn on in Chrome (manual)';

  @override
  String get ativarNoFirefoxManual => 'Turn on in Firefox (manual)';

  @override
  String get comandoTerminalGuard => 'Terminal command (Guard)';

  @override
  String get reiniciarNavegadoresParaAtivar => 'Restart browsers to activate?';

  @override
  String osSeguintesNavegadoresJaEstaoAbertos(Object p0) {
    return 'These browsers are already open and must be closed and reopened to load the Chronos extension:\n\n$p0\n\nClose and reopen them now?';
  }

  @override
  String get agoraNao => 'Not now';

  @override
  String get fecharEReabrirAgora => 'Close and reopen now';

  @override
  String navegadoresReiniciadosP0(Object p0) {
    return 'Browsers restarted ($p0)!';
  }

  @override
  String get acessoBloqueadoPeloChronos => 'ACCESS BLOCKED BY CHRONOS';

  @override
  String oTempoDeTelaDiarioPara(Object p0) {
    return 'Today\'s screen time for $p0 is completely used up.';
  }

  @override
  String get reproducaoMprisPausadaAutomaticamente =>
      'MPRIS playback paused automatically.';

  @override
  String get janelaSobrepostaAtivaEnquantoOApp =>
      'Overlay window active while the distracting app is in focus.';

  @override
  String usarTokenDeEmergencia1hP0(Object p0) {
    return 'Use emergency token (+1h) [$p0/2]';
  }

  @override
  String get avisoConsumirUmTokenDeEmergencia =>
      'Warning: using an emergency token blocks all leisure activities for 24h!';

  @override
  String get nenhumTokenDeEmergenciaRestantePara =>
      'No emergency tokens left this month. Get back to your studies and focus!';

  @override
  String get idiomaPrincipalSteamApiDefinidoPara =>
      'Main language set to English.';

  @override
  String get idiomaPrincipalSteamApiDefinidoPara2 =>
      'Main language set to Portuguese (Brazil).';

  @override
  String get modoNukeAtivoRemocaoDaExtensao =>
      'Nuke mode on: extension removal blocked until time runs out.';

  @override
  String get remocaoCanceladaConcluaAVerificacaoAnti =>
      'Removal canceled: complete the Anti-Bypass check to remove the extension.';

  @override
  String get antiCheatAindaAtivoRemocaoBloqueada =>
      'Anti-Bypass still on. Removal blocked.';

  @override
  String get removerExtensaoPoliticas => 'Remove extension & policies?';

  @override
  String get verificacaoAntiCheatConcluidaIssoRemovera =>
      'Anti-Bypass check passed. This removes the Chronos extension, the External Extensions links and Chronos Guard (Chrome/Chromium/Firefox policies) from every browser until you reinstall.\n\nConfirm removal?';

  @override
  String get removerDeTodosOsNavegadores => 'Remove from all browsers';

  @override
  String get filtrosAntiDistracaoSalvosComSucesso =>
      'Anti-distraction filters saved!';

  @override
  String p0JaEstaNaLista(Object p0) {
    return '\"$p0\" is already in the list.';
  }

  @override
  String get antiCheatAtivoDesativeOAnti =>
      'Anti-Bypass on: turn off Anti-Bypass to remove tags or game names.';

  @override
  String get antiCheatAtivoDesativeOAnti2 =>
      'Anti-Bypass on: turn off Anti-Bypass to remove the launcher store protection.';

  @override
  String get configuracoesGerais => 'General settings';

  @override
  String get ajustesDeNotificacoesExtensoesLocaisModo =>
      'Notifications, local extensions, mode and security';

  @override
  String get versaoEAtualizacoes => 'Version and updates';

  @override
  String chronosP0AsAtualizacoesSaoVerificadas(Object p0) {
    return 'Chronos $p0 — updates are checked when the app opens.';
  }

  @override
  String chronosP0BuildDeDesenvolvimentoSem(Object p0) {
    return 'Chronos $p0 (development build — no automatic updates).';
  }

  @override
  String get procurarAtualizacoes => 'Check for updates';

  @override
  String get desinstalarChronos2 => 'Uninstall Chronos';

  @override
  String get notificacoesDeDesktop => 'Desktop notifications';

  @override
  String get oModoNaoPerturbeDoSistema =>
      'The system\'s \"Do not disturb\" mode is on: Chronos notifications won\'t show until you turn it off.';

  @override
  String get verificar => 'Check';

  @override
  String get notificarInicioDeAppMonitorado =>
      'Notify when a monitored app starts';

  @override
  String get exibeUmaNotificacaoNoDesktopAvisando =>
      'Shows a desktop notification saying the running app is being timed.';

  @override
  String get notificacaoDeAppMonitoradoAtivada =>
      'Monitored app notification on';

  @override
  String get notificacaoDeAppMonitoradoDesativada =>
      'Monitored app notification off';

  @override
  String get alertasDeTempoDeTelaRestante => 'Remaining screen time alerts';

  @override
  String get avisosAutomaticosQuandoRestarem15m5m =>
      'Automatic alerts when 15m, 5m and 1m of daily screen time are left.';

  @override
  String get avisosPeriodicosDeUsoAtivo => 'Periodic active-use alerts';

  @override
  String get lembretesEmIntervalosRegularesExA =>
      'Reminders at regular intervals (e.g. every 15 min) with the time already used.';

  @override
  String get extensoesDosNavegadores => 'Browser extensions';

  @override
  String get protegeTodosOsNavegadoresDoDispositivo =>
      'Protects every browser on the device offline: local extension in Chromium browsers (Chrome, Chromium, Brave, Edge, Vivaldi, Opera) and the selective Focus proxy + local CA in Firefox.';

  @override
  String get navegadoresDetectadosNoSistema =>
      'Browsers detected on the system:';

  @override
  String get extensaoRemovidaAposVerificacaoAntiCheat =>
      'Extension removed after the Anti-Bypass check. Click below to reinstall in all browsers.';

  @override
  String get configurandoNavegadoresGuard => 'Configuring browsers & Guard...';

  @override
  String get protecaoPermanenteDoSistemaAntiBurla =>
      'Permanent system protection (browser Anti-Bypass)';

  @override
  String get protecaoDoSistemaAtivaTrancada => 'System protection on & locked';

  @override
  String get politicasForcadasAtivasEmChromeChromium =>
      'Forced policies active in Chrome/Chromium/Brave/Edge/Vivaldi/Opera (signed CRX3) and Firefox Release (selective Focus proxy + local CA + PAC, no warnings in about:policies). Extension removal and incognito browsing are blocked.';

  @override
  String get reAplicarPoliticasDoSistema => 'Reapply system policies';

  @override
  String get politicasDoSistemaVerificadasERe =>
      'System policies checked and reapplied!';

  @override
  String get falhaAoReAplicarPoliticas => 'Failed to reapply policies.';

  @override
  String get removendo => 'Removing...';

  @override
  String get removerExtensaoVerificarAntiCheat =>
      'Remove extension (Anti-Bypass check)';

  @override
  String get oChronosGuardInstaladoPossuiPoliticas =>
      'The installed Chronos Guard has old policies (e.g. unsigned ExtensionSettings in Firefox Release). Click \"Install / update in all browsers\" above to fix it in 1 click.';

  @override
  String get oChronosGuardGravaPoliticasPermanentes =>
      'Chronos Guard writes permanent policies to /etc/ (with your Polkit authorization) to prevent manual uninstall and incognito browsing. Use the main button above to turn it on in 1 click.';

  @override
  String get atualizarGuardViaPolkit1Clique =>
      'Update Guard via Polkit (1 click)';

  @override
  String get ativarGuardViaPolkit1Clique =>
      'Turn on Guard via Polkit (1 click)';

  @override
  String get ativarGuardWindows1Clique =>
      'Turn on protection (1 click, asks for administrator permission)';

  @override
  String get atualizarGuardWindows1Clique =>
      'Update protection (1 click, asks for administrator permission)';

  @override
  String get guardWindowsGravaPoliticas =>
      'Chronos protection writes system policies to the Windows Registry (with administrator permission) to prevent manual uninstall and private browsing. Use the button below to turn it on in 1 click.';

  @override
  String get guardWindowsEtapaConfigura =>
      'This step writes the official browser policies to the Windows Registry and installs the Chronos protection service to lock the extensions against bypass.';

  @override
  String get modoDoAplicativoCadastro => 'App mode & setup';

  @override
  String modoAtivoP0(Object p0) {
    return 'Active mode: $p0';
  }

  @override
  String get configuradoComPinEProtecaoParental =>
      'Set up with PIN and parental restrictions.';

  @override
  String get focadoEmAutonomiaComprometimentoPessoalE =>
      'Focused on autonomy, personal commitment and productivity.';

  @override
  String get trocarModoRefazerCadastro => 'Change mode / Redo setup';

  @override
  String get antiCheatProtecaoContraBurlar =>
      'Anti-Bypass & protection against workarounds';

  @override
  String modoNukeAtivoP0SRestantes(Object p0) {
    return 'Nuke mode on (${p0}s left)';
  }

  @override
  String get antiCheatAtivoDesafioStayfocusd =>
      'Anti-Bypass on (StayFocusd challenge)';

  @override
  String get antiCheatDesativado => 'Anti-Bypass off';

  @override
  String get bloqueiaModificacoesDeRegrasAumentoDe =>
      'Blocks rule changes, limit increases in weak moments and extension removal.';

  @override
  String get gerenciarAntiCheat => 'Manage Anti-Bypass';

  @override
  String get ativarAntiCheat => 'Turn on Anti-Bypass';

  @override
  String get textosDoDesafio => 'Challenge texts';

  @override
  String get antiBurlaAtivoOsTextosDo =>
      'Anti-Bypass on: the challenge texts can\'t be changed now.';

  @override
  String get gerenciamentoDeDadosLocaisOffline =>
      'Local data management (offline)';

  @override
  String get todasAsInformacoesRegrasETempos =>
      'All Chronos information, rules and screen times are stored 100% locally on your computer.';

  @override
  String get zerarConsumoDiarioDeHoje => 'Reset today\'s usage';

  @override
  String get reiniciarBancoDeDadosCompleto => 'Reset the whole database';

  @override
  String get reiniciarBancoDeDados2 => 'Reset database';

  @override
  String get atencaoIssoIraApagarTodasAs =>
      'Warning: this deletes every block rule you created and resets the database to its initial state. Continue?';

  @override
  String get zerarTudo => 'Reset everything';

  @override
  String get instalarProtecaoPermanente => 'Install permanent protection';

  @override
  String get estaEtapaConfiguraOsArquivosDe =>
      'This step writes the official policy files to /etc/ and enables the systemd service that permanently locks the extensions against workarounds.';

  @override
  String get comoDesejaProsseguir => 'How do you want to proceed?';

  @override
  String get opcao1CliqueEmAbrirTerminal =>
      'Option 1: click \"Open terminal\" to open a window where you type your sudo password ONCE.\nOption 2: or copy the command below and run it in your favorite terminal:';

  @override
  String get copiarComando => 'Copy command';

  @override
  String get comandoCopiadoParaAAreaDe => 'Command copied to the clipboard!';

  @override
  String get verificarStatus => 'Check status';

  @override
  String get protecaoDoSistemaAtivaEConfirmada =>
      'System protection on and confirmed!';

  @override
  String get protecaoAindaPendenteDeInstalacao =>
      'Protection still pending installation.';

  @override
  String get abrirTerminal => 'Open terminal';

  @override
  String get terminalAbertoDigiteSuaSenhaNa =>
      'Terminal opened! Type your password in the window to finish.';

  @override
  String get naoFoiPossivelAbrirOTerminal =>
      'Couldn\'t open the terminal automatically. Command copied!';

  @override
  String get ativarNoGoogleChrome => 'Turn on in Google Chrome';

  @override
  String get oGoogleChromeOficialBloqueiaInjecoes =>
      'Official Google Chrome blocks hidden command-line injections for security. To turn it on, just load the local folder once (takes 10 seconds).';

  @override
  String get passoAPassoRapido => 'Quick steps:';

  @override
  String get cliqueNoBotaoAbrirChromeAbaixo =>
      'Click \"Open Chrome\" below. Chrome opens chrome://extensions and the folder path is copied.';

  @override
  String get noChromeAtiveAChaveModo =>
      'In Chrome, turn on \"Developer mode\" in the top-right corner.';

  @override
  String get cliqueNoBotaoCarregarSemCompactacao =>
      'Click \"Load unpacked\" (top-left corner).';

  @override
  String get pressioneCtrlVOuSelecioneA =>
      'Press Ctrl+V or select the extension folder and confirm.';

  @override
  String get copiarCaminho => 'Copy path';

  @override
  String get caminhoCopiadoParaAAreaDe => 'Path copied to the clipboard!';

  @override
  String get baixarZip => 'Download .zip';

  @override
  String arquivoSalvoEmP0(Object p0) {
    return 'File saved to: $p0';
  }

  @override
  String get erroAoGerarZipParaDownloads =>
      'Error creating the zip in Downloads.';

  @override
  String get abrirChrome => 'Open Chrome';

  @override
  String get chromeAbertoCaminhoCopiadoParaA =>
      'Chrome opened! Path copied to the clipboard.';

  @override
  String get ativarExtensaoNoFirefox => 'Turn on the extension in Firefox';

  @override
  String get noFirefoxReleasePadraoAMozilla =>
      'In standard Firefox Release, Mozilla requires a signature for external .xpi files — so Chronos\' permanent protection works through the local selective proxy + CA certificate via Chronos Guard. For Firefox ESR/Dev/LibreWolf/Zen or temporary tests in about:debugging, use the .xpi:';

  @override
  String get cliqueNoBotaoAbrirFirefoxAbaixo =>
      'Click \"Open Firefox\" below to go straight to the debugging tab.';

  @override
  String get cliqueNoBotaoCarregarExtensaoTemporaria =>
      'Click \"Load Temporary Add-on...\".';

  @override
  String get selecioneOArquivoManifestJsonNa =>
      'Select the \"manifest.json\" file in the folder below or the .xpi file in ~/Downloads.';

  @override
  String get caminhoDoManifestJsonCopiado => 'manifest.json path copied!';

  @override
  String get erroAoGerarXpiParaDownloads =>
      'Error creating the xpi in Downloads.';

  @override
  String get abrirFirefox => 'Open Firefox';

  @override
  String get firefoxAbertoCaminhoCopiadoParaA =>
      'Firefox opened! Path copied to the clipboard.';

  @override
  String get aparenciaModoDeTema => 'Appearance & theme';

  @override
  String get personalizeOTemaVisualDoChronos =>
      'Customize the Chronos look. Light mode is tuned for bright places with high contrast, and dark mode reduces eye strain.';

  @override
  String get idiomaPrincipalTagsAutocompleteSteamApi => 'Language';

  @override
  String get asTagsSaoEnviadasEmIngles =>
      'Language of the app, the extensions and the block pages. Steam tags are shown in this language when available.';

  @override
  String get portuguesBr => 'Português (BR)';

  @override
  String get englishUs => 'English (US)';

  @override
  String get configBravesoftwareBraveBrowser =>
      '.config/BraveSoftware/Brave-Browser';

  @override
  String get aoAtivarOAntiBurlaO =>
      'If you add your own texts, Chronos draws only from them (the default texts are no longer used). Without your own, it uses the defaults. Write one text per block, separated by a blank line (at least 120 characters each). Can\'t be changed while Anti-Bypass is on.';

  @override
  String get seuTextoAqui => 'Your text here…';

  @override
  String get salvar => 'Save';

  @override
  String get atualizacoesDaExtensao => 'Extension updates';

  @override
  String get atualizarExtensoesAutomaticamente =>
      'Update extensions automatically';

  @override
  String get quandoOChronosForAtualizadoOs =>
      'When Chronos is updated, browsers install the new extension by themselves.';

  @override
  String get firefoxAtualizaAoReabrirONavegador =>
      'Firefox: updated through Chronos too (signed versions).';

  @override
  String get atualizarExtensoesAgora => 'Update extensions now';

  @override
  String get pedidoEnviadoOChromeInstalaA =>
      'Request sent. Browsers install the new version in a few seconds.';

  @override
  String get mostrarApenasVideosDestesTipos =>
      'Show only videos of these types';

  @override
  String get escolhaAoMenosUmTipoAbaixo =>
      'Choose at least one type below to turn it on.';

  @override
  String get aHomeEOsRelacionadosSo =>
      'The home page and related videos only show the chosen types. Search still shows everything (and counts time).';

  @override
  String get escolhaAoMenosUmTipoAntes =>
      'Choose at least one type before turning it on.';

  @override
  String get importarDaListaBranca => 'Import from whitelist';

  @override
  String get nenhumTipoDoYoutubeNaLista => 'No YouTube type in the whitelist.';

  @override
  String get tiposPorCanalPalavra => 'Types by channel/word';

  @override
  String get filtrosDeConteudoAntiDistracaoPor =>
      'Content filters & anti-distraction by platform (StayFocusd style)';

  @override
  String get configureFiltrosDeCssEHtml =>
      'Set up CSS and HTML filters for each app or social network. Remove dopamine triggers without blocking the sites entirely.';

  @override
  String get detoxGlobalTodosOsSites => 'Global detox (all sites)';

  @override
  String get modoPretoEBrancoGrayscaleDetox =>
      'Black and white mode (grayscale detox)';

  @override
  String get aplicaEscalaDeCinzaEmTodas =>
      'Applies grayscale to every page to discourage compulsive visual consumption.';

  @override
  String get bloquearNotificacoesEBadges => 'Block notifications and badges';

  @override
  String get removeSinosVermelhosEAlertasNumericos =>
      'Removes red bells and number badges on every site to avoid interruptions.';

  @override
  String get youtubeFocus => 'YouTube Focus';

  @override
  String get bloquearYoutubeShorts => 'Block YouTube Shorts';

  @override
  String get ocultaCarrosseisDeShortsNaHome =>
      'Hides Shorts carousels on the home page, in search and in the sidebar.';

  @override
  String get ocultarFeedDaHome => 'Hide home feed';

  @override
  String get ocultaTodasAsRecomendacoesAlgoritmicasDa =>
      'Hides all algorithmic recommendations on the YouTube home page.';

  @override
  String get ocultarVideosRelacionadosBarraLateral =>
      'Hide related videos (sidebar)';

  @override
  String get removeSugestoesDeVideosAoLado =>
      'Removes video suggestions next to the player to avoid distractions.';

  @override
  String get ocultarComentariosDoYoutube => 'Hide YouTube comments';

  @override
  String get ocultaTodaASecaoDeComentarios =>
      'Hides the whole comments section on every video.';

  @override
  String get instagramFocus => 'Instagram Focus';

  @override
  String get bloquearInstagramReels => 'Block Instagram Reels';

  @override
  String get removeAAbaEOCarrossel =>
      'Removes the Reels tab and short-video carousel on Instagram Web.';

  @override
  String get ocultarFeedPrincipalExplore => 'Hide main feed & Explore';

  @override
  String get ocultaOFeedInfinitoDePostagens =>
      'Hides the endless feed of posts and suggestions on the home page.';

  @override
  String get ocultarComentariosDoInstagram => 'Hide Instagram comments';

  @override
  String get ocultaComentariosSobPostagensEVideos =>
      'Hides comments under posts and videos.';

  @override
  String get tiktokFocus => 'TikTok Focus';

  @override
  String get bloquearFeedDeVideosRecomendados =>
      'Block recommended videos feed';

  @override
  String get bloqueiaOFluxoInfinitoDeVideos =>
      'Blocks TikTok\'s endless \"For You\" stream of short videos.';

  @override
  String get redditFocus => 'Reddit Focus';

  @override
  String get bloquearFeedPrincipalPopular => 'Block main / Popular feed';

  @override
  String get ocultaATimelineDePostsInfinitos =>
      'Hides the endless timeline of posts on r/all and the Reddit home page.';

  @override
  String get ocultarSecoesDeComentarios => 'Hide comment sections';

  @override
  String get ocultaAsArvoresDeDiscussaoE =>
      'Hides discussion trees and comments on Reddit posts.';

  @override
  String get bloquearConteudo18Nsfw => 'Block 18+ content (NSFW)';

  @override
  String get escondePostsNsfwNosFeedsE =>
      'Hides NSFW posts in feeds and search and blocks 18+ subreddits and posts. Can\'t be turned off while Anti-Bypass is on.';

  @override
  String get xTwitterFocus => 'X / Twitter Focus';

  @override
  String get bloquearTimelineFeedPrincipal => 'Block timeline / main feed';

  @override
  String get ocultaATimelineParaVoceE =>
      'Hides the \"For you\" and \"Following\" timelines on X (Twitter).';

  @override
  String get ocultarAssuntosDoMomentoTrending => 'Hide trending topics';

  @override
  String get removeABarraLateralDeTendencias =>
      'Removes the trends and exploratory news sidebar.';

  @override
  String get bloquearConteudo18Sensivel => 'Block 18+ content (sensitive)';

  @override
  String get escondePostsComMidiaSensivelE =>
      'Hides posts with sensitive media and blocks profiles marked as sensitive. Can\'t be turned off while Anti-Bypass is on.';

  @override
  String get linkedinFocus => 'LinkedIn Focus';

  @override
  String get bloquearFeedDeNoticiasDoLinkedin => 'Block LinkedIn news feed';

  @override
  String get ocultaATimelineDePostagensPara =>
      'Hides the post timeline so you focus only on messages and profiles.';

  @override
  String get hudFlutuanteNosNavegadoresPilula =>
      'Floating HUD in browsers (pill)';

  @override
  String get opacidadeDaPilulaAlfa => 'Pill opacity (alpha)';

  @override
  String get controlaATransparenciaDaPilulaRecolhida =>
      'Controls the transparency of the collapsed pill and the closed eye in browsers.';

  @override
  String get tamanhoDaPilula => 'Pill size';

  @override
  String get ajustaAEscalaDaPilulaE =>
      'Adjusts the pill scale and the closed-eye diameter (always equal to the pill height).';

  @override
  String get aoEsconderPilulaMostrarIconeDe =>
      'When hiding the pill, show a draggable eye icon';

  @override
  String get quandoAtivoMinimizarTransformaAPilula =>
      'When on, minimizing turns the pill into a draggable round closed-eye button of the same height; when off, it hides completely (Alt+Shift+C shows it again).';

  @override
  String get launchersJogosSteamApiHeroicEpic =>
      'Launchers & games (Steam API, Heroic, Epic, GOG, Lutris)';

  @override
  String get antiCheatAtivoRemocaoBloqueada =>
      'Anti-Bypass on (removal blocked)';

  @override
  String get ativarFiltroEmLaunchersLojasDe =>
      'Turn on filter in launchers & game stores';

  @override
  String get bloqueiaJogosEmExecucaoPaginasDe =>
      'Blocks running games, store pages, guides, discussions and artwork by name or tag via the Steam API. Adding is always allowed; removing requires Anti-Bypass off.';

  @override
  String get antiCheatAtivoDesativeOAnti3 =>
      'Anti-Bypass on: turn off Anti-Bypass to turn off the launcher filter.';

  @override
  String get tagsProibidasSteamApi => 'Forbidden tags (Steam API)';

  @override
  String get buscarTagNaSteamApiEx =>
      'Search a tag on the Steam API (e.g. Action, Souls-like, Horror, FPS)...';

  @override
  String get nomesDeJogosProibidos => 'Forbidden game names';

  @override
  String get buscarJogoNaSteamApiEx =>
      'Search a game on the Steam API (e.g. Counter-Strike 2, Elden Ring)...';

  @override
  String get protegerLojaComunidadeDentroDaSteam =>
      'Protect store/community inside Steam/Heroic (proxy + NSS)';

  @override
  String ocultarJogosDetectadosP0(Object p0) {
    return 'Hide detected games ($p0)';
  }

  @override
  String get consultarJogosDosLaunchersSteamApi =>
      'Look up launcher games (Steam API)';

  @override
  String get nenhumJogoInstaladoDetectadoNosLaunchers =>
      'No installed game detected in local launchers (Steam, Heroic, Lutris, Bottles).';

  @override
  String get bloquearJogo => '+ Block game';

  @override
  String tagCanonicaSteamApiP0(Object p0) {
    return 'Steam API canonical tag: $p0';
  }

  @override
  String get sugestoesSteamApi => 'Steam API suggestions:';

  @override
  String enviaP0ParaASteamApi(Object p0) {
    return 'Sends \"$p0\" to the Steam API';
  }

  @override
  String get desativarTodos => 'Turn all off';

  @override
  String get ativarTodos => 'Turn all on';

  @override
  String get nomeDoFeriado => 'Holiday name';

  @override
  String get exFeriasAniversario => 'E.g. vacation, birthday';

  @override
  String get feriados => 'Holidays';

  @override
  String hojeEFeriadoP0AsCotas(Object p0) {
    return 'Today is a holiday: $p0 — the sessions\' holiday quotas apply.';
  }

  @override
  String get aCotaDeFeriadoEDefinida =>
      'The holiday quota is set in each session (like the weekend one).';

  @override
  String get proximosFeriados => 'Upcoming holidays';

  @override
  String get feriadosPersonalizados => 'Custom holidays';

  @override
  String get comOAntiBurlaLigadoNao =>
      'With Anti-Bypass on you can\'t add holidays (only remove).';

  @override
  String get adicionarUmaDataComACota =>
      'Add a date that uses the sessions\' holiday quota';

  @override
  String get adicionarData => 'Add date';

  @override
  String get antiBurlaLigadoAdicionarFeriadosEsta =>
      'Anti-Bypass on: adding holidays is blocked.';

  @override
  String get nenhum => 'None.';

  @override
  String get remover => 'Remove';

  @override
  String varreduraConcluidaP0ProcessosAuditadosQuarentena(Object p0) {
    return 'Scan finished. $p0 processes audited/quarantined.';
  }

  @override
  String get inspecaoDeBinariosQuarentena => 'Program inspection & quarantine';

  @override
  String get protecaoContraBinariosNaoEmpacotadosPelo =>
      'Protection against programs not packaged by pacman or run outside /usr/bin';

  @override
  String get escanearProcessos => 'Scan processes';

  @override
  String get nenhumProcessoNaoConfiavelEmQuarentena =>
      'No untrusted process in quarantine!';

  @override
  String get cliqueEmEscanearProcessosParaAuditar =>
      'Click \"Scan processes\" to audit running programs outside the official system.';

  @override
  String get aprovarBinario => 'Approve program';

  @override
  String get rejeitarBloquear => 'Reject & block';

  @override
  String get modoAntiCheatAtivo => 'Anti-Bypass mode on!';

  @override
  String oChronosEstaNoModoNuke(Object p0, Object p1) {
    return 'Chronos is in Nuke mode (${p0}m left). You can\'t $p1 until the timer ends.';
  }

  @override
  String naoEPermitidoP0EnquantoO(Object p0) {
    return 'You can\'t $p0 while Anti-Bypass is on. To change rules, first solve the Anti-Bypass strict typing challenge.';
  }

  @override
  String get entendido => 'Understood';

  @override
  String get resolverDesafio => 'Solve challenge';

  @override
  String get desbloquearEntidades => 'unblock items';

  @override
  String get removerRegrasDeBloqueio => 'remove block rules';

  @override
  String get editarTempoDeBloqueioEAgendamento =>
      'edit block time and schedule';

  @override
  String finsDeSemanaP0(Object p0) {
    return 'Weekends: $p0';
  }

  @override
  String tempoDeTelaP0P1P2(Object p0, Object p1, Object p2) {
    return 'Screen time: $p0$p1 • $p2';
  }

  @override
  String get renomear => 'Rename';

  @override
  String get nome => 'Name';

  @override
  String get adicionarAppsOuSitesAoGrupo =>
      'add apps or sites to the group (only renaming is allowed)';

  @override
  String get editarGruposDeListaBranca => 'edit whitelist groups';

  @override
  String get adicionarGruposDeListaBranca => 'add whitelist groups';

  @override
  String get removerGrupoDeListaBranca => 'Remove whitelist group';

  @override
  String get desejaRealmenteRemoverEsteGrupoDe =>
      'Really remove this whitelist group? Its apps and sites will no longer be protected and will be counted or blocked again.';

  @override
  String get removerAplicativoDoGrupoDeBloqueio =>
      'remove an app from the block group';

  @override
  String get removerDoGrupoDeBloqueio => 'Remove from block group';

  @override
  String desejaRealmenteRemoverP0DesteGrupo(Object p0) {
    return 'Really remove \"$p0\" from this block group?';
  }

  @override
  String erroAoRemoverAplicativoP0(Object p0) {
    return 'Error removing app: $p0';
  }

  @override
  String get removerDaListaBranca => 'Remove from whitelist';

  @override
  String desejaRemoverP0DestaListaBranca(Object p0) {
    return 'Remove \"$p0\" from this whitelist? The app will no longer be protected from blocks.';
  }

  @override
  String erroAoRemoverDaListaBranca(Object p0) {
    return 'Error removing from whitelist: $p0';
  }

  @override
  String get t0mBloqueioTotal => '0m (full block)';

  @override
  String p0AplicativoS(Object p0) {
    return '$p0 app(s)';
  }

  @override
  String p0SiteSPalavraS(Object p0) {
    return '$p0 site(s)/word(s)';
  }

  @override
  String get permitirSomente => 'Allow only';

  @override
  String get bloquear => 'Block';

  @override
  String janelaP0P1P2(Object p0, Object p1, Object p2) {
    return 'Window: $p0 $p1-$p2';
  }

  @override
  String get extensaoProtecaoDosNavegadores => 'Extension & browser protection';

  @override
  String get oChronosAplicaAExtensaoEm =>
      'Chronos applies the extension in Chromium browsers and the selective proxy + CA in Firefox, fully offline.';

  @override
  String navegadoresInstaladosDetectadosP0(Object p0) {
    return 'Installed browsers detected ($p0):';
  }

  @override
  String servidorLocalAtivoNaPortaP0(Object p0) {
    return 'Local server running on port $p0';
  }

  @override
  String get chromeAbertoEmChromeExtensionsCole =>
      'Chrome opened at chrome://extensions! Paste the copied path when loading unpacked.';

  @override
  String get firefoxAbertoEmAboutPoliciesPara =>
      'Firefox opened at about:policies to inspect the local policies.';

  @override
  String get terminalAbertoParaAutorizacaoDoChronos =>
      'Terminal opened for the Chronos Guard authorization!';

  @override
  String get comandoCopiadoExecuteNoTerminalPara =>
      'Command copied! Run it in the terminal to install the Guard.';

  @override
  String get configurando => 'Configuring...';

  @override
  String get comandoGuardCopiadoParaOTerminal =>
      'Guard command copied for the terminal!';

  @override
  String sessoesBloqueiosP0(Object p0) {
    return 'Sessions & blocks ($p0)';
  }

  @override
  String listaBrancaWhitelistP0(Object p0) {
    return 'Whitelist ($p0)';
  }

  @override
  String conflitosEncontradosP0(Object p0) {
    return 'Conflicts found ($p0)';
  }

  @override
  String eMaisP0(Object p0) {
    return '… and $p0 more.';
  }

  @override
  String get extensaoWeb => 'Web extension';

  @override
  String get novaSessaoDeBloqueio => 'New block session';

  @override
  String sessoesConfiguradasP0(Object p0) {
    return 'Configured sessions ($p0)';
  }

  @override
  String get nenhumaSessaoCriadaAindaCliqueEm =>
      'No sessions created yet.\nClick \"New block session\" to group apps or sites.';

  @override
  String get catracaTravadaAumentosProibidos =>
      'Ratchet locked (increases forbidden)';

  @override
  String get recolher => 'Collapse';

  @override
  String get expandir => 'Expand';

  @override
  String get editarTempoDeBloqueio => 'Edit block time';

  @override
  String get adicionarAppsSitesAoGrupo => 'Add apps / sites to the group';

  @override
  String get focarNoDashboard => 'Focus on the dashboard';

  @override
  String get desbloquear => 'Unblock';

  @override
  String get bloquearCompletamente => 'Block completely';

  @override
  String get removerSessao => 'Remove session';

  @override
  String get recolherItensDaSessao => 'Collapse session items';

  @override
  String get expandirParaVerTodosOsApps => 'Expand to see every app and site';

  @override
  String get adicionarAplicativosSitesPermitidoNoAnti =>
      'Add apps / sites (allowed with Anti-Bypass)';

  @override
  String get sessaoSelecionada => 'Selected session';

  @override
  String aplicativosBloqueadosP0(Object p0) {
    return 'Blocked apps ($p0):';
  }

  @override
  String removerP0DoGrupoAntiCheat(Object p0) {
    return 'Remove $p0 from the group (Anti-Bypass restricted)';
  }

  @override
  String sitesEPalavrasChaveBloqueadosP0(Object p0) {
    return 'Blocked sites and keywords ($p0):';
  }

  @override
  String get nenhumAplicativoOuSiteListadoNesta =>
      'No app or site listed in this session.';

  @override
  String gruposDeListaBrancaP0(Object p0) {
    return 'Whitelist groups ($p0)';
  }

  @override
  String get nenhumGrupoDeListaBrancaCriado =>
      'No whitelist group created.\nWhitelisted apps and sites are protected from blocks and closing.';

  @override
  String get protecaoTotal => 'FULL PROTECTION';

  @override
  String p0TiposYoutube(Object p0) {
    return '$p0 YouTube types';
  }

  @override
  String get itensProtegidosContraContagemDeTempo =>
      'Items protected from screen time counting and automatic closing';

  @override
  String youtubePermitidoP0(Object p0) {
    return 'YouTube allowed: $p0';
  }

  @override
  String get recolherItens => 'Collapse items';

  @override
  String get expandirItens => 'Expand items';

  @override
  String get editarGrupo => 'Edit group';

  @override
  String get removerGrupo => 'Remove group';

  @override
  String aplicativosProtegidosP0(Object p0) {
    return 'Protected apps ($p0):';
  }

  @override
  String removerP0DaListaBranca(Object p0) {
    return 'Remove $p0 from the whitelist';
  }

  @override
  String sitesEPalavrasProtegidosP0(Object p0) {
    return 'Protected sites and words ($p0):';
  }

  @override
  String tiposDoYoutubePermitidosP0(Object p0) {
    return 'Allowed YouTube types ($p0):';
  }

  @override
  String get registroDeBurlas => 'Tampering log';

  @override
  String get cofreDoChronosAtivoComO =>
      'Chronos vault on: with Anti-Bypass on, editing the database, stopping the service, deleting the autostart or changing the clock is undone in seconds and recorded here.';

  @override
  String get cofreDoChronosNaoInstaladoInstale =>
      'Chronos vault not installed: install/update the browser protection (Chronos Guard) to turn on the Anti-Bypass layers.';

  @override
  String relogioDoSistemaCorrigidoEmP0(Object p0) {
    return 'System clock corrected by $p0 min (Chronos uses the trusted time).';
  }

  @override
  String penalidadeAtivaTodasAsSessoesBloqueadas(Object p0) {
    return 'Penalty active: every session blocked until $p0.';
  }

  @override
  String get aoDetectarUmaBurla => 'When tampering is detected';

  @override
  String get restaurarERegistrar => 'Restore and record';

  @override
  String get restaurarRegistrarEBloquearTudoAte =>
      'Restore, record and block everything until midnight';

  @override
  String get comOAntiBurlaAtivoNao =>
      'With Anti-Bypass on you can\'t switch back to the lighter option.';

  @override
  String get nenhumaTentativaDeBurlaRegistrada =>
      'No tampering attempts recorded.';

  @override
  String get bancoEditado => 'Database edited';

  @override
  String get bancoApagado => 'Database deleted';

  @override
  String get servicoParado => 'Service stopped';

  @override
  String get servicoApagado => 'Service deleted';

  @override
  String get autostartApagado => 'Autostart deleted';

  @override
  String get relogioAlterado => 'Clock changed';

  @override
  String get desbloqueioRecusado => 'Unlock refused';

  @override
  String get historicoDeBurlas => 'Tampering history';

  @override
  String p0EventoS(Object p0) {
    return '$p0 event(s)';
  }

  @override
  String get nenhumaBurlaNestePeriodo => 'No tampering in this period.';

  @override
  String get naoEPossivelDesinstalar => 'Can\'t uninstall';

  @override
  String get oAntiBurlaEstaAtivoEnquanto =>
      'Anti-Bypass is on. While it is on, Chronos can\'t be closed or uninstalled.';

  @override
  String get desinstalarOChronos => 'Uninstall Chronos?';

  @override
  String get istoRemoveOChronosDoComputador =>
      'This removes Chronos from the computer: the background app, the browser extension, the system protection (may ask for your password), autostart and the Chronos service.';

  @override
  String get apagarTambemMeusDados => 'Also delete my data';

  @override
  String get regrasHistoricoDeUsoEConfiguracoes =>
      'Rules, usage history and settings. Without this they stay saved for a reinstall.';

  @override
  String get desinstalar => 'Uninstall';

  @override
  String get atualizacaoAutomaticaSoFuncionaNaVersao =>
      'Automatic updates only work in the installed version (not in development builds).';

  @override
  String oChronosJaEstaNaVersao(Object p0) {
    return 'Chronos is already on the latest version ($p0).';
  }

  @override
  String get baixando => 'Downloading…';

  @override
  String get verificandoAssinatura => 'Checking signature…';

  @override
  String get instalando => 'Installing…';

  @override
  String get atualizandoAProtecaoDoSistemaPode =>
      'Updating the system protection (may ask for your password)…';

  @override
  String get reiniciandoOChronos => 'Restarting Chronos…';

  @override
  String get aProtecaoDoSistemaGuardNao =>
      'The system protection (Guard) wasn\'t updated now. You can update it later in Settings.';

  @override
  String novaVersaoDoChronosP0(Object p0) {
    return 'New Chronos version: $p0';
  }

  @override
  String voceEstaNaVersaoP0Deseja(Object p0) {
    return 'You are on version $p0. Update now?';
  }

  @override
  String voceEstaNaVersaoP0BaixeNaPagina(Object p0) {
    return 'Você está na versão $p0. Para atualizar, baixe o instalador na página da versão nova.';
  }

  @override
  String get verNoGithub => 'Ver no GitHub';

  @override
  String get confirmeNoInstaladorDoAndroid =>
      'Confirme na janela do Android. Na primeira vez, ele pede para permitir instalações pelo Chronos.';

  @override
  String get instaladorDoAndroidNaoAbriu =>
      'O instalador do Android não abriu.';

  @override
  String get chronosVaiFecharEReabrir =>
      'O Chronos vai fechar e reabrir sozinho, na bandeja, quando terminar.';

  @override
  String get instalacaoNaoTerminou =>
      'a instalação não terminou. Tente de novo ou baixe pelo GitHub.';

  @override
  String navegadorNaoAbriuUseOEnderecoP0(Object p0) {
    return 'Não foi possível abrir o navegador. Use este endereço: $p0';
  }

  @override
  String naoDeuParaConfirmarVersaoNovaP0(Object p0) {
    return 'Não foi possível confirmar se há uma versão nova. Você está na versão $p0. Tente de novo mais tarde.';
  }

  @override
  String falhaNaAtualizacaoP0(Object p0) {
    return 'Update failed: $p0';
  }

  @override
  String get depois => 'Later';

  @override
  String get tentarNovamente => 'Try again';

  @override
  String get atualizarAgora => 'Update now';

  @override
  String get deUmNomeAoTipoNovo => 'Give the new type a name.';

  @override
  String get tiposDoYoutubePorCanalOu => 'YouTube types by channel or word';

  @override
  String get exCanalFlowPodcastContaComo =>
      'E.g. the channel \"Flow Podcast\" counts as Podcasts; the word \"minecraft\" creates the type \"Minecraft\". Separate several channels or words with commas.';

  @override
  String get tipo => 'Type';

  @override
  String get novoTipo => 'New type…';

  @override
  String get nomeDoTipo => 'Type name';

  @override
  String get canais => 'Channels';

  @override
  String get palavrasNoTituloTags => 'Words in title/tags';

  @override
  String get adicionarRegra => 'Add rule';

  @override
  String hojeP0(Object p0) {
    return ' Today: $p0.';
  }

  @override
  String get escolhaDosPaisSuffix => ' (parents\' choice)';

  @override
  String get guiaAnonimaSeraBloqueadaSuffix =>
      ' — incognito will be blocked again';

  @override
  String get safesearchNosNavegadoresSuffix => ' + SafeSearch in browsers';

  @override
  String get todosOsNavegadoresJaPermitemAnonimo =>
      'Every browser already allows the extension in incognito.';

  @override
  String get iaDeImagensNaTelaInteira => 'Whole-screen image AI (local)';

  @override
  String get iaTelaInteiraDescricao =>
      'Checks the focused window every ~2 s in any app (not only browsers) and covers the screen if +18 content shows up. Everything stays on this computer; nothing is saved. Uses some CPU.';

  @override
  String get iaTelaInteiraNaoSuportada =>
      'Only available on Hyprland with grim installed.';

  @override
  String get conteudoAdultoDetectadoNaTela => '+18 content detected';

  @override
  String coberturaTelaTexto(String window) {
    return 'Chronos found adult content in the window \"$window\". Close or change it before going back.';
  }

  @override
  String get entendiVoltar => 'Got it, go back';

  @override
  String appBloqueadoTitulo(String app) {
    return '$app is blocked';
  }

  @override
  String get motivoQuota => 'Today\'s time limit is used up.';

  @override
  String get motivoAdulto => 'Adult content is blocked all the time.';

  @override
  String get motivoJanela => 'This time of day is blocked.';

  @override
  String get motivoForcado => 'This app is fully blocked.';

  @override
  String get motivoPenalidade => 'Penalty active after a bypass attempt.';

  @override
  String get motivoLazer => 'Mandatory leisure break in progress.';

  @override
  String get appFechadoPeloChronos => 'Chronos closed the app.';

  @override
  String get extVersaoAtualizada => '(up to date)';

  @override
  String extVersaoPendente(String version) {
    return '→ $version pending';
  }

  @override
  String extFirefoxPrecisaAssinar(String version) {
    return '→ $version waiting for Mozilla signing (run scripts/run-release.sh)';
  }

  @override
  String extVersaoDisponivel(String version) {
    return 'Available version: $version';
  }

  @override
  String get contaDaCriancaProtegida => 'Protected child account';

  @override
  String contaProtegidaDescricao(String user) {
    return 'The account \"$user\" is not an administrator: it can\'t remove Chronos. Wi-Fi, USB drives, printers, Bluetooth, power off and installing apps from the official repositories still work.';
  }

  @override
  String contaEhAdministradoraAviso(String user) {
    return 'The account \"$user\" is an administrator (sudo) and can remove Chronos as root. Protect it: it stops being an administrator and Chronos allows only everyday actions. Asks for another administrator\'s password (the guardian\'s).';
  }

  @override
  String contaSemAdministrador(String user) {
    return 'The account \"$user\" is already not an administrator: it can\'t remove Chronos.';
  }

  @override
  String get contaDaCriancaTitulo => 'Conta da criança';

  @override
  String get contaDaCriancaNaoVerificadaWindows =>
      'Não verificado no Windows. O Chronos ainda não confere aqui se esta conta é administradora.';

  @override
  String get protegerEstaConta => 'Protect this account';

  @override
  String get devolverAdministrador => 'Give administrator access back';

  @override
  String get feitoValeNoProximoLogin => 'Done. Takes effect at the next login.';

  @override
  String get guardNaoInstaladoAtiveAProtecao =>
      'Chronos Guard is not installed: turn on browser protection first.';

  @override
  String get autorizacaoCancelada => 'Authorization cancelled.';

  @override
  String get textosDesafioExplicacao =>
      'Your texts replace the default ones: the challenge draws only from them. Without your own, it uses the defaults. At least 120 characters each. Can\'t be changed while Anti-Bypass is on.';

  @override
  String get recusarTextosFaceis => 'Refuse texts that are too easy';

  @override
  String get recusarTextosFaceisDescricao =>
      'Blocks texts with repeated words, few different letters, keyboard sequences or chunks copied several times.';

  @override
  String get semTextosUsaOsPadrao =>
      'No texts of your own: the challenge uses the default texts.';

  @override
  String get adicionarTexto => 'Add text';

  @override
  String get editarTexto => 'Edit text';

  @override
  String p0Caracteres(int count) {
    return '$count characters';
  }

  @override
  String get textoAprovado => 'Text accepted.';

  @override
  String get ok => 'OK';

  @override
  String trayTempoRestante(String name, String time) {
    return '$name: $time left today';
  }

  @override
  String get pilulaNaAreaDeTrabalho => 'Chronos pill on screen';

  @override
  String get pilulaNaAreaDeTrabalhoDescricao =>
      'Stays on screen from login, above everything. Shows the time of what is being counted and, with the browser focused, the current tab\'s site. Click to open the panel; drag to move it. Replaces the pill that lived inside the browser. Shortcut: Alt+Shift+C shows or hides the pill (registered automatically on Hyprland).';

  @override
  String get pilulaEsconderSemContagem => 'Hide while nothing is being counted';

  @override
  String get pilulaOlhoAoEsconder => 'When hidden, leave an eye on screen';

  @override
  String get pilulaOlhoAoEsconderDescricao =>
      'When off, the hide button removes the pill until it is turned back on here.';

  @override
  String get pilulaTransparencia => 'Opacity';

  @override
  String get pilulaTamanho => 'Size';

  @override
  String get pilulaVoltarAoCanto => 'Move the pill back to the corner';

  @override
  String get pilulaVoltouAoCanto =>
      'The pill is back in the bottom-right corner.';

  @override
  String get esconderPilula => 'Hide pill';

  @override
  String get mostrarPilula => 'Show pill';

  @override
  String get tempoDeTelaFocoAoVivo => 'Live screen time & focus';

  @override
  String get onbAutoControleDesc =>
      'Screen time and blocks tailored to your habits.';

  @override
  String get onbParentalDesc =>
      'Remote authority: rules and limits controlled from the guardian\'s device.';

  @override
  String get onbPaiDesc =>
      'Full access to change screen time and approve extra time.';

  @override
  String get onbDaemonDesc =>
      'The daemon monitors windows and media in the background.';

  @override
  String reinicieParaAplicarVersao(String browsers, String version) {
    return 'Restart $browsers to apply version v$version.';
  }

  @override
  String get desatualizada => 'outdated';

  @override
  String extPendenteReabra(String from, String to, String browser) {
    return 'Extension $from -> v$to pending: close and reopen $browser.';
  }

  @override
  String extPendenteAbra(String from, String to, String browser) {
    return 'Extension $from -> v$to pending: open $browser.';
  }

  @override
  String politicaReabra(String version, String browser) {
    return 'Policy v$version set: close and reopen $browser to download the extension.';
  }

  @override
  String politicaAbra(String version, String browser) {
    return 'Policy v$version set: open $browser to download the extension.';
  }

  @override
  String get extensaoProxyAtivos => 'Extension + proxy active';

  @override
  String get proxySeletivoAtivo => 'Selective proxy active';

  @override
  String get requerGuardProxy => 'Needs Guard/proxy';

  @override
  String get aguardandoAbrirReiniciar => 'Waiting to open/restart';

  @override
  String get requerGuardAtivacao => 'Needs Guard / activation';

  @override
  String get pendente => 'Pending';

  @override
  String falhaBaixarAtualizacao(String code) {
    return 'Failed to download the update (HTTP $code)';
  }

  @override
  String get pacoteNaoConfereAssinatura =>
      'The downloaded package doesn\'t match the release signature (SHA-256).';

  @override
  String falhaExtrairAtualizacao(String error) {
    return 'Failed to extract the update: $error';
  }

  @override
  String get hojeNaoDescontou => 'Today — not counted against screen time';

  @override
  String get fonteExtensaoNaoEncontrada =>
      'chronos_extension source not found.';

  @override
  String falhaChaveRsa(String error) {
    return 'Failed to generate the extension RSA key: $error';
  }

  @override
  String falhaCompactarExtensao(String error) {
    return 'Failed to pack the Chromium extension: $error';
  }

  @override
  String falhaAplicarCodigo(String code) {
    return 'Failed to apply (code $code).';
  }

  @override
  String falhaAplicar(String error) {
    return 'Failed to apply: $error';
  }

  @override
  String falhaDnsCodigo(String code) {
    return 'Failed to apply the family DNS (code $code).';
  }

  @override
  String falhaDns(String error) {
    return 'Failed to apply the family DNS: $error';
  }

  @override
  String get installGuardNaoEncontrado =>
      'install-guard.sh not found in the Chronos assets.';

  @override
  String get guardInstaladoPoliticas =>
      'Chronos Guard installed and policies applied to every browser!';

  @override
  String get autenticacaoCancelada => 'Administrator authentication cancelled.';

  @override
  String get polkitIndisponivel =>
      'No graphical Polkit agent in this session. Use the manual terminal fallback.';

  @override
  String falhaPkexec(String error) {
    return 'Installation through pkexec failed: $error';
  }

  @override
  String falhaInstalarGuard(String code) {
    return 'Failed to install the Guard (code $code).';
  }

  @override
  String erroIniciarPkexec(String error) {
    return 'Error starting pkexec authentication: $error';
  }

  @override
  String get navegadoresConfiguradosGuard =>
      'Browsers configured and Guard protection applied!';

  @override
  String get remocaoBloqueadaNuke =>
      'Removal blocked: Nuke mode is on. Wait for the time to run out.';

  @override
  String get remocaoBloqueadaAntiBurla =>
      'Removal blocked: Anti-Bypass is on. Complete the challenge first.';

  @override
  String get nenhumGuardLimpeza =>
      'No system Guard installed; profile cleanup done.';

  @override
  String get guardRemovido => 'Chronos Guard and browser policies removed.';

  @override
  String falhaRemoverGuard(String error) {
    return 'Failed to remove the Guard: $error';
  }

  @override
  String autenticacaoCanceladaCodigo(String code) {
    return 'Administrator authentication cancelled (code $code).';
  }

  @override
  String erroDesinstalarGuard(String error) {
    return 'Error removing the Guard: $error';
  }

  @override
  String politicasAplicadasConfirmeReinicio(String browsers) {
    return 'Policies applied! Confirm the restart of $browsers.';
  }

  @override
  String get bloquearYoutubePlayables => 'Block Playables';

  @override
  String get ocultaPlayablesDoYoutube =>
      'Hides YouTube Playables shelves and mini-games and blocks /playables.';

  @override
  String get styleMinimalSlateName => 'Minimalist';

  @override
  String get styleMinimalSlateDesc =>
      'Neutral surfaces, generous whitespace, thin borders, and zero visual noise';

  @override
  String get styleIosCleanName => 'iOS Style';

  @override
  String get styleIosCleanDesc =>
      'Rounded groupings, system blue, and crisp visual hierarchy';

  @override
  String get styleTechOpsName => 'Tech Ops';

  @override
  String get styleTechOpsDesc =>
      'Dense dashboard with monospace typography, cyan, and terminal green';

  @override
  String get styleWarmStudioName => 'Warm Studio';

  @override
  String get styleWarmStudioDesc =>
      'Warm earthy tones, soft curves, and a welcoming editorial feel';

  @override
  String get styleBrutalistName => 'Brutalist';

  @override
  String get styleBrutalistDesc =>
      'Bold 2px black outlines, hard offset shadows, and expressive typography';

  @override
  String get stylePlayfulName => 'Playful';

  @override
  String get stylePlayfulDesc =>
      'Generously rounded corners, soft pastel colors, and a fun friendly look';

  @override
  String get styleAuroraName => 'Aurora';

  @override
  String get styleAuroraDesc =>
      'Deep dark background with layered violet and translucent cyan glow';

  @override
  String get styleHighContrastName => 'High Contrast';

  @override
  String get styleHighContrastDesc =>
      'Maximum contrast ≥ 7:1, bold focus outlines, and ultra-readable typography';

  @override
  String get backupDasConfiguracoes => 'Settings backup';

  @override
  String get backupDescricao =>
      'Export or restore your rules, allowlist, and preferences in ~/Documents/chronos-backup-*.json.';

  @override
  String get exportarConfiguracoes => 'Export';

  @override
  String get importarConfiguracoes => 'Import';

  @override
  String get exportandoBackup => 'Exporting...';

  @override
  String get importandoBackup => 'Importing...';

  @override
  String get backupsEncontrados => 'Backups in ~/Documents and ~/Downloads';

  @override
  String get nenhumBackupEncontrado =>
      'No chronos-backup-*.json files found in ~/Documents or ~/Downloads.';

  @override
  String get caminhoManualDoBackup => 'Backup file path';

  @override
  String get caminhoManualPlaceholder =>
      '/home/user/Documents/chronos-backup-20261120-1200.json';

  @override
  String get importarDoCaminho => 'Import path';

  @override
  String get atualizarLista => 'Refresh list';

  @override
  String get antiBurlaAtivoImportacaoBloqueada =>
      'Anti-Bypass active: importing a backup is blocked until Anti-Bypass is turned off.';

  @override
  String get confirmarImportacaoBackup => 'Import settings?';

  @override
  String confirmarImportacaoBackupMensagem(String fileName) {
    return 'Rules, allowlist groups, and preferences from \"$fileName\" will be merged into your current settings (existing items not in the backup are kept).';
  }

  @override
  String backupResumoImportado(int rules, int groups, int configs) {
    return 'Imported: $rules rule(s), $groups group(s), and $configs setting(s).';
  }

  @override
  String backupExportadoPara(String path) {
    return 'Backup saved to $path';
  }

  @override
  String get pomodoroTitulo => 'Focus Mode (Pomodoro)';

  @override
  String get pomodoroDescricao =>
      'During focus, every app and site with a rule is blocked; during breaks everything is released.';

  @override
  String get pomodoroFoco => 'Focus';

  @override
  String get pomodoroPausa => 'Break';

  @override
  String get pomodoroCiclos => 'Cycles';

  @override
  String get pomodoroIniciar => 'Start';

  @override
  String get pomodoroParar => 'Stop';

  @override
  String get pomodoroParado => 'Pomodoro stopped.';

  @override
  String get pomodoroFaseFoco => 'Focus — everything blocked';

  @override
  String get pomodoroFasePausa => 'Break — released';

  @override
  String pomodoroCicloXdeY(int x, int y) {
    return 'Cycle $x of $y';
  }

  @override
  String pomodoroMinutos(int n) {
    return '$n min';
  }

  @override
  String pomodoroNotifFoco(int x, int y) {
    return 'Focus, cycle $x of $y: everything blocked.';
  }

  @override
  String pomodoroNotifPausa(int n) {
    return '$n-minute break: released.';
  }

  @override
  String get pomodoroNotifFim => 'Focus session complete!';

  @override
  String get pomodoroErroAntiBurla =>
      'Anti-Bypass is active: the Pomodoro cannot be stopped now.';

  @override
  String get pomodoroErroGenerico =>
      'The Pomodoro action could not be completed.';

  @override
  String get motivoPomodoro => 'Pomodoro focus in progress.';

  @override
  String get aparencia => 'Appearance';

  @override
  String get cobrirATela => 'Cover screen';

  @override
  String get censurarSoAImagem => 'Censor only the image';

  @override
  String get temaEscuroCurto => 'Dark';

  @override
  String get temaClaroCurto => 'Light';

  @override
  String get configBuscarHint => 'Search settings';

  @override
  String configBuscarNenhum(String q) {
    return 'No settings found for “$q”.';
  }

  @override
  String get configBuscarLimpar => 'Clear search';

  @override
  String get desfazer => 'Undo';

  @override
  String get exclusaoDesfeita => 'Deletion undone.';

  @override
  String get naoFoiPossivelDesfazer => 'Could not undo deletion.';

  @override
  String get statusBloqueado => 'BLOCKED';

  @override
  String get extensaoAtiva => 'Extension active';

  @override
  String extensaoDesatualizadaVersao(String current, String expected) {
    return 'Outdated (v$current → v$expected)';
  }

  @override
  String extFirefoxPendenteAtualizar(String current, String expected) {
    return 'Outdated extension (v$current → v$expected): Firefox updates automatically via the local server; if it does not update, close and reopen the browser or reinstall the extension.';
  }

  @override
  String get fecharJanela => 'Close window';

  @override
  String get sensibilidade => 'Sensitivity';

  @override
  String get sensibilidadeSoExplicito => 'Explicit only';

  @override
  String get sensibilidadeEquilibrado => 'Balanced';

  @override
  String get sensibilidadeRigoroso => 'Strict';

  @override
  String get homeConsumido => 'Used';

  @override
  String get homeCotaDiaria => 'Daily quota';

  @override
  String get homeReinicio => 'Resets at';

  @override
  String get homeHoje => 'Today';

  @override
  String get homeTotalHoje => 'Total today';

  @override
  String get homeTopDistracoes => 'Most used (7 days)';

  @override
  String get homeNenhumUsoHoje => 'No monitored usage today. Full focus!';

  @override
  String get limiaresAvancado => 'Advanced';

  @override
  String get limiarPorn => 'Porn';

  @override
  String get limiarHentai => 'Hentai';

  @override
  String get limiarSexy => 'Suggestive (Sexy)';

  @override
  String get limiarCombinado => 'Combined (sum)';

  @override
  String get limiaresDicaAntiBurla =>
      'Anti-Bypass on: each threshold can only decrease.';

  @override
  String get exportarCsv => 'Export CSV';

  @override
  String historicoExportadoPara(String path) {
    return 'History exported to \'$path\'.';
  }

  @override
  String erroExportarHistorico(String error) {
    return 'Error exporting history: $error';
  }

  @override
  String get motivoBloqueioLabel => 'Why are you blocking this?';

  @override
  String get motivoBloqueioHint => 'E.g.: need to focus on studies (optional)';

  @override
  String get motivo => 'Reason';

  @override
  String get contratoAdminTitulo => 'Administrator contract';

  @override
  String get contratoAdminDescricaoSelfControl =>
      'When you confirm, Chronos Guard will temporarily restrict your administrator privileges (removing your account from admin groups such as wheel/sudo) while Anti-Bypass is active. Normal maintenance stays allowed (system updates, mounting disks, network, printers and common services). Full root access (su, sudo -i, editors as root) and changes to Chronos are blocked. Your original permissions return automatically when you complete the challenge or when Nuke Mode expires.';

  @override
  String get contratoAdminDescricaoParental =>
      'When you confirm, Chronos Guard will restrict this account\'s administrator privileges during the parental contract. Normal maintenance stays allowed (system updates, mounting disks, network, printers and common services). It is only released with the guardian\'s authorization.';

  @override
  String get contratoAdminAvisoSenha =>
      'The system will ask for your administrator password once (Chronos never stores it).';

  @override
  String get contratoAdminCheckbox =>
      'Apply administrator contract (prevents uninstalling or stopping Chronos)';

  @override
  String get contratoAdminGuardAusente =>
      'Chronos Guard is not installed yet; Anti-Bypass will be enabled without restricting system administrator access.';

  @override
  String get contratoAdminAplicado => 'Administrator contract applied.';

  @override
  String contratoAdminFalha(String erro) {
    return 'Could not apply the administrator contract: $erro';
  }

  @override
  String get contratoAdminCancelado =>
      'Administrator contract authorization cancelled. Anti-Bypass is on in the app, but without restricting system admin access.';

  @override
  String get simboloDoGrupo => 'Group icon';

  @override
  String get escolherSimbolo => 'Choose';

  @override
  String get escolherSimboloDoGrupo => 'Choose group icon';

  @override
  String get removerSimboloCustomizado => 'Remove custom icon';

  @override
  String get usarIconePadrao => 'Use default icon';

  @override
  String get padraoConformeTipo => 'Default (by type)';

  @override
  String get pilulaEsconderTelaCheiaCompartilhamento =>
      'Hide in fullscreen when sharing';

  @override
  String get pilulaEsconderTelaCheiaCompartilhamentoDescricao =>
      'Hides the pill when the focused window is fullscreen during screen sharing.';

  @override
  String get adicionarItensAListaBranca => 'Add items to whitelist';

  @override
  String get itensDaListaBranca => 'Whitelist Items';

  @override
  String get nenhumItemNaListaBranca =>
      'No items in the whitelist.\nApps and sites in the whitelist are protected from blocks and kills.';

  @override
  String homeStreakLabel(int current, int best) {
    String _temp0 = intl.Intl.pluralLogic(
      current,
      locale: localeName,
      other: '🔥 $current days on target in a row · record $best',
      one: '🔥 1 day on target in a row · record $best',
      zero: '🔥 0 days on target in a row · record $best',
    );
    return '$_temp0';
  }

  @override
  String appConflitoDias(String app, String group, String days) {
    return '$app is already in \'$group\' on $days.';
  }

  @override
  String get bloquearGuiaAnonima => 'Block incognito';

  @override
  String impedeJanelasAnonimasPrivadas(Object p0) {
    return 'Blocks incognito/private windows in all browsers$p0. Allowing them asks for the admin password and is locked while Anti-Bypass is on.';
  }

  @override
  String get bloquearModoConvidado => 'Block guest mode (and new profiles)';

  @override
  String impedeModoConvidadoENovosPerfis(Object p0) {
    return 'Blocks guest mode and creating new profiles in Chrome/Chromium$p0. Allowing it asks for the admin password and is locked while Anti-Bypass is on.';
  }

  @override
  String get modoConvidadoBloqueadoNosNavegadores =>
      'Guest mode blocked in browsers.';

  @override
  String get modoConvidadoLiberado => 'Guest mode allowed.';

  @override
  String get tonsDeCinzaTitulo => 'Grayscale';

  @override
  String get tonsDeCinzaDescricao =>
      'Reduce screen visual appeal manually or during wind-down time.';

  @override
  String get tonsDeCinzaModoManual => 'Manual mode (always on)';

  @override
  String get tonsDeCinzaModoManualDesc =>
      'Keeps the selected scope in black and white at all times.';

  @override
  String get tonsDeCinzaAlcance => 'Scope';

  @override
  String get tonsDeCinzaAlcanceNavegador => 'Browser';

  @override
  String get tonsDeCinzaAlcancePcInteiro => 'Whole PC';

  @override
  String get tonsDeCinzaAlcanceAmbos => 'Both';

  @override
  String get tonsDeCinzaPcIndisponivel =>
      'Whole PC mode is only available on Linux with Hyprland.';

  @override
  String get tonsDeCinzaHoraDeDesacelerar => 'Wind-down time';

  @override
  String tonsDeCinzaHoraDeDesacelerarDesc(Object minutes) {
    return 'Gradually ramps up to 100% over $minutes min before the set time and stays on until 06:00.';
  }

  @override
  String get tonsDeCinzaHorarioAlvo => 'Target time';

  @override
  String tonsDeCinzaIntensidadeAtual(Object pct) {
    return 'Current intensity: $pct%';
  }

  @override
  String get tonsDeCinzaDesligado => 'Off';

  @override
  String get tonsDeCinzaManualResumo => 'Manual';

  @override
  String get bloqueioBadge => 'CHRONOS • BLOCKED';

  @override
  String get voltarParaInicio => 'Back to home';

  @override
  String get bloqueioManualAtivo => 'Manual block active';

  @override
  String get foraDoHorarioPermitido => 'Outside allowed hours';

  @override
  String get ateOFimDoCicloDeFoco => 'Until the end of the focus cycle';

  @override
  String liberaEm(String tempo) {
    return 'Unlocks in $tempo';
  }

  @override
  String get appBloqueadoFallback => 'Blocked app';

  @override
  String get bloqueadoPelasRegras => 'Blocked by Chronos rules.';

  @override
  String get androidPermissoesTitulo => 'Android Permissions';

  @override
  String androidPermissoesProgresso(int atual, int total) {
    return 'Permission $atual of $total';
  }

  @override
  String get androidPermStatusFeito => 'Done';

  @override
  String get androidPermStatusFalta => 'Missing';

  @override
  String get androidPermAbrirConfig => 'Open permission screen';

  @override
  String get androidPermVerificarNovamente => 'Check status';

  @override
  String get androidPermPularPorEnquanto => 'Next';

  @override
  String get androidPermConcluir => 'Finish setup';

  @override
  String get androidPermAcessibilidadeTitulo => 'Accessibility';

  @override
  String get androidPermAcessibilidadeDesc =>
      'Allows Chronos to detect the open app or website in real time and show the block screen immediately when the limit is reached.';

  @override
  String get androidPermSemAcessibilidadeAviso =>
      'Without Accessibility enabled, Chronos only tracks screen time and cannot block apps or websites.';

  @override
  String get androidPermUsoTitulo => 'Usage access';

  @override
  String get androidPermUsoDesc =>
      'Reads daily app usage statistics to keep screen-time accounting accurate in the background.';

  @override
  String get androidPermNotifTitulo => 'Notifications (Android 13+)';

  @override
  String get androidPermNotifDesc =>
      'Keeps the background monitoring service active and shows remaining-time and anti-cheat alerts.';

  @override
  String get androidPermBateriaTitulo => 'Ignore battery optimization';

  @override
  String get androidPermBateriaDesc =>
      'Prevents Android from killing Chronos monitoring while the device is idle.';

  @override
  String get androidPermVpnTitulo => 'Local VPN (DNS filter)';

  @override
  String get androidPermVpnDesc =>
      'Blocks restricted domains locally via DNS without sending your traffic to any external server.';

  @override
  String get androidPermDeviceAdminTitulo => 'Device Admin';

  @override
  String get androidPermDeviceAdminDesc =>
      'Prevents uninstalling Chronos while Anti-Cheat or parental protection is active.';

  @override
  String get androidContinuarParaPermissoes => 'Continue to permissions';

  @override
  String get androidContinuar => 'Continue';

  @override
  String get androidParentalProtecaoTitulo => 'Parental device protection';

  @override
  String get androidParentalProtecaoDesc =>
      'Choose the protection level for this supervised device.';

  @override
  String get androidDeviceAdminOpcaoTitulo => 'Device Admin (default)';

  @override
  String get androidDeviceAdminOpcaoDesc =>
      'No device reset required. Protects against uninstallation while Anti-Cheat is active.';

  @override
  String get androidDeviceOwnerOpcaoTitulo =>
      'Device Owner (strong protection)';

  @override
  String get androidDeviceOwnerOpcaoDesc =>
      'Requires a reset/account-free device. Blocks uninstall, safe boot, factory reset, and adding users while parental mode is active.';

  @override
  String get androidDeviceOwnerAtivoBadge =>
      'Device Owner already active on this device';

  @override
  String get androidDeviceOwnerInativoBadge =>
      'Device Owner not configured yet';

  @override
  String get androidDeviceOwnerGuiaTitulo =>
      'Step-by-step guide to enable Device Owner';

  @override
  String get androidDeviceOwnerPasso1 =>
      '1. Use a freshly reset device or remove all Google/extra accounts in Android settings.';

  @override
  String get androidDeviceOwnerPasso2 =>
      '2. Enable USB Debugging in Developer Options and connect the device to your computer.';

  @override
  String get androidDeviceOwnerPasso3 =>
      '3. Run this command in your computer terminal (with ADB):';

  @override
  String get androidDeviceOwnerPasso4 => '4. Then tap Check status below.';

  @override
  String get androidComandoAdbCopiado => 'ADB command copied!';

  @override
  String get androidFirefoxPairingTitulo => 'Firefox extension pairing';

  @override
  String get androidFirefoxPairingDesc =>
      'On Android, Chronos local API requires this secret token to authorize the Firefox extension.';

  @override
  String get androidFirefoxPairingInstrucoes =>
      '1. Install the Chronos extension in Firefox for Android.\n2. Open the Chronos extension popup and tap \"Token\".\n3. Paste the token below and tap \"Pair\".';

  @override
  String get androidMostrarToken => 'Show token';

  @override
  String get androidOcultarToken => 'Hide token';

  @override
  String get androidCopiarToken => 'Copy token';

  @override
  String get androidTokenCopiado => 'Token copied to clipboard!';

  @override
  String get androidTokenCarregando => 'Generating local token...';

  @override
  String get winContratoAdminDescricaoSelfControl =>
      'When confirmed, Chronos Guard will restrict Windows administrator privileges (removing human accounts from the Administrators group, disabling the built-in Administrator account, and setting UAC to auto-deny elevation) while Anti-Bypass is active. Restrictions take effect on the next sign-in with an automatic 60-second logoff. Chronos updates continue through the system service. Original permissions are restored when you complete the challenge or when Nuke Mode expires.';

  @override
  String get winContratoAdminDescricaoParental =>
      'When confirmed, Chronos Guard will remove Windows administrator privileges from this account for the parental contract (another administrator account remains active). Changes take effect on the next sign-in with an automatic 60-second logoff. Release is only possible with the guardian token.';

  @override
  String get winContratoAdminAvisoLogoff =>
      'The Chronos Guard service will apply the contract without prompting for a password and will start an automatic 60-second sign-out countdown. Save your work before continuing.';

  @override
  String get winContratoAdminGuardAusente =>
      'The Chronos Guard service is not running; Anti-Bypass will be enabled in the app without Windows administrator restrictions.';

  @override
  String get winTokenResponsavelLabel => 'Guardian token';

  @override
  String get winTokenResponsavelHint => 'Enter the guardian secret token';

  @override
  String get winTokenResponsavelObrigatorio =>
      'Enter the guardian token for the parental contract.';

  @override
  String get winContratoParentalAtivoTitulo =>
      'Parental administrator contract active';

  @override
  String get winContratoParentalAtivoDesc =>
      'To end the parental contract on Windows and restore administrator privileges, enter the guardian token.';

  @override
  String get winLiberarContratoAdmin => 'Release administrator contract';

  @override
  String get winContratoAdminLiberado =>
      'Administrator contract released. Original permissions have been restored.';

  @override
  String get winLogoffDialogTitulo => 'Administrator contract activated';

  @override
  String get winLogoffDialogDesc =>
      'Administrator restrictions take effect on the next sign-in. Save your work now: Chronos Guard will automatically sign out affected sessions.';

  @override
  String winLogoffCountdown(Object p0) {
    return 'Forced sign-out in ${p0}s';
  }

  @override
  String get winIstoRemoveOChronosDoComputador =>
      'This removes Chronos from your computer: the app, browser extension policies, the Chronos Guard service, and autostart (Windows may prompt for UAC confirmation).';

  @override
  String get winDesinstaladorConcluidoLimpezaGuard =>
      'Chronos Guard policies removed. If the app remains installed, remove it in Windows Settings > Apps.';

  @override
  String get winProtegidoPorPoliticaFirefox =>
      'Protected by enterprise policy (policies.json) via the Chronos Guard service.';

  @override
  String get winPoliticasAplicadasPeloServico =>
      'On Windows, the Chronos Guard service applies Chrome/Edge store policies and Firefox policies.json directly without sudo or terminal commands.';

  @override
  String get winReaplicarPoliticasServico => 'Re-apply policies via service';

  @override
  String get winNavegadoresConfiguradosGuard =>
      'Chrome/Edge store policies and Firefox policies applied by the Chronos Guard service!';

  @override
  String winFalhaComunicacaoServico(Object p0) {
    return 'Failed to communicate with the Chronos Guard service: $p0';
  }

  @override
  String get parentalPinDialogTitulo => 'Guardian authorization';

  @override
  String get parentalPinDialogDesc =>
      'To change mode or redo setup in parental mode, enter the guardian\'s pairing PIN or master password.';

  @override
  String get parentalPinDialogLabel => 'Guardian PIN or password';

  @override
  String get parentalPinConfirmar => 'Confirm';

  @override
  String get parentalPinObrigatorio => 'Enter the guardian PIN or password.';

  @override
  String get parentalPinIncorreto =>
      'Incorrect PIN or password. Restrictions remain active.';

  @override
  String get resetBloqueadoNukeAtivo =>
      'Nuke mode is active: you cannot change mode or redo setup while the lock is active.';

  @override
  String get resetBloqueadoAntiBurlaAtivo =>
      'Complete the Anti-Bypass challenge before changing mode or redoing setup.';

  @override
  String get tonsDeCinzaAlcanceAparelhoInteiro => 'Entire device';

  @override
  String get tonsDeCinzaAparelhoIndisponivel =>
      'Entire-device grayscale is only available on desktop.';

  @override
  String get protecaoPorDnsAparelhoInteiro => 'DNS protection (entire device)';

  @override
  String get oDnsFamiliaPassaAValerAparelho =>
      'Family DNS will apply to the entire device. This may affect some apps and networks that block external DNS or local services.\n\nDisabling it later may require authorization if Anti-Cheat is active.';

  @override
  String get disponivelApenasNoComputador => 'Available only on desktop';

  @override
  String get funcionaApenasNoFirefoxAndroidComExtensao =>
      'Works only in Firefox for Android with the extension';

  @override
  String get filtrosFocoAvisoAndroid =>
      'On Android, page filters (Shorts, Reels, comments, feeds, and web grayscale) work exclusively in Firefox for Android with the Chronos extension installed. General website and app blocking remains active across the entire device.';

  @override
  String get extensaoProtecaoAndroidDesc =>
      'On Android, website and app blocking works natively via the Accessibility Service and DNS VPN. Detailed page filters work in Firefox for Android with the extension.';

  @override
  String get tonsDeCinzaAndroidAproximacao =>
      'Approximation using a semi-transparent gray Accessibility overlay. For true system-wide color filtering on Android, enable Device Owner or grant WRITE_SECURE_SETTINGS via ADB.';

  @override
  String get tonsDeCinzaAndroidFiltroSistemaAtivo =>
      'System color filter active (accessibility_display_daltonizer).';

  @override
  String get tonsDeCinzaAndroidComandoAdb =>
      'adb shell pm grant io.github.danielwu05.chronos android.permission.WRITE_SECURE_SETTINGS';

  @override
  String get tonsDeCinzaAndroidSemAcessibilidade =>
      'Enable Chronos Accessibility (or grant WRITE_SECURE_SETTINGS / Device Owner) to apply whole-screen grayscale.';

  @override
  String get tonsDeCinzaAndroidAdbTitulo =>
      'Unlock real grayscale (once, via ADB)';

  @override
  String get tonsDeCinzaAndroidAdbPassos =>
      '1. Turn on USB debugging in Android Developer options and connect to the PC.\n2. Run once in the PC terminal:\n3. Tap Check below.';

  @override
  String get tonsDeCinzaAndroidVerificar => 'Check';

  @override
  String get tonsDeCinzaAndroidComandoCopiado => 'ADB command copied.';

  @override
  String get tonsDeCinzaAndroidPermissaoAtiva =>
      'Permission confirmed! Real grayscale unlocked.';

  @override
  String get tonsDeCinzaAndroidPermissaoPendente =>
      'Permission not granted yet. Run the ADB command and tap Check.';

  @override
  String get continuar => 'Continue';

  @override
  String get salvarRegra => 'Save rule';

  @override
  String get winLojasOuPacote => 'Store / Package';

  @override
  String get winServicoGuardPoliticas => 'Guard Service (Policies)';

  @override
  String get winServicoGuardAusente => 'Guard Service (Missing)';

  @override
  String get winAtivarNoEdgeManual => 'Enable in Edge (Manual / Store)';

  @override
  String get winAtivarNoChromeManualLoja => 'Enable in Chrome (Manual / Store)';

  @override
  String get winAtivarNoFirefoxManualXpi => 'Enable in Firefox (Manual / XPI)';

  @override
  String get winServicoGuardNaoDetectadoModoManual =>
      'Guard service not active (development version or not installed). Load the extension unpacked in Chrome/Edge or use the XPI file in Firefox.';

  @override
  String get winModoDevInstaleManualmente =>
      'Development version: Chronos Guard service is not active. Use manual activation (\'Load unpacked\' in Chrome/Edge or XPI file in Firefox) via the buttons below.';

  @override
  String get winAguardandoLojaNavegador => 'Waiting for store / browser';

  @override
  String get winPoliticaAtivaAbraParaCarregar =>
      'Enterprise policy applied. Open the browser to load the extension.';

  @override
  String get winRequerAtivacaoLojaManual =>
      'Activation required (store / manual)';

  @override
  String get winPoliticaAplicadaAbraFirefox => 'Policy applied (open Firefox)';

  @override
  String get winAbraFirefoxParaAtivarExtensao =>
      'policies.json configured. Open Firefox to activate the extension.';

  @override
  String get winRequerAtivacaoManualXpi => 'Manual activation required (XPI)';

  @override
  String get ativarNoMicrosoftEdge => 'Enable in Microsoft Edge';

  @override
  String get abrirEdge => 'Open Edge';

  @override
  String get edgeAbertoCaminhoCopiado =>
      'Edge opened. The extension folder path was copied to the clipboard.';

  @override
  String get passoModoDevEdge =>
      'In Edge, open edge://extensions and toggle on \'Developer mode\'.';

  @override
  String get extensaoConectadaEAtiva => 'Extension connected and active.';

  @override
  String get cliqueParaVerInstrucoesAtivacao =>
      'Click to view extension activation instructions.';

  @override
  String get carregarSemCompactacao => 'Load unpacked';

  @override
  String get winModoDevRequerAtivacaoManual =>
      'Developer mode (manual activation required)';

  @override
  String get abrirChromeWebStore => 'Open Chrome Web Store';

  @override
  String get abrirEdgeAddons => 'Open Microsoft Edge Add-ons';

  @override
  String get winEstadoServicoGuard => 'Guard Service';

  @override
  String get winEstadoPoliticas => 'System policies';

  @override
  String get winEstadoConexaoExtensao => 'Extension connection';

  @override
  String get winExtensaoNaoPublicadaAviso =>
      'While the extension is not yet published on the official store or in development mode, use the \'Load unpacked\' option (Chrome/Edge) or load the XPI file (Firefox).';

  @override
  String get winConfiguracaoManualTitulo => 'Manual Extension Setup on Windows';

  @override
  String get winInstrucoesModoDev => 'Developer Mode Instructions';

  @override
  String get winPoliticaAtivaAguardandoInstalacao =>
      'Policies applied in Windows. Complete installation from the store or load the extension folder.';

  @override
  String get winExtensaoConectadaViaLocal =>
      'Connected locally via 127.0.0.1:4545';

  @override
  String get winExtensaoNaoConectada => 'No extension currently connected';

  @override
  String get winPoliticasNaoConfiguradas => 'Policies not applied';

  @override
  String get winPoliticasConfiguradasOk => 'Enterprise policies active';

  @override
  String get respiroAntesDeAbrir => 'Breath before opening';

  @override
  String get respiroAntesDeAbrirDesc =>
      'Shows a countdown pause before granting access. After opening, won\'t ask again for 10 minutes.';

  @override
  String get respiroDesligado => 'Off';

  @override
  String respiroSegundos(int seconds) {
    return '${seconds}s';
  }

  @override
  String get respiroAplicarATodasRegras => 'Apply to all rules';

  @override
  String respiroAplicadoATodas(int seconds) {
    return 'Breath applied to all rules (${seconds}s).';
  }

  @override
  String get respiroAntiBurlaBloqueado =>
      'Anti-Bypass active: reducing or turning off breath is not allowed.';

  @override
  String get respiroBadge => 'BREATH';

  @override
  String respiroPergunta(String name) {
    return 'Still want to open $name?';
  }

  @override
  String get respiroDesistir => 'Give up';

  @override
  String get respiroAbrir => 'Open';

  @override
  String get respiroJanelaGracaInfo => '10-minute grace window after opening.';

  @override
  String tentativasAbrirHoje(String name, int count) {
    return 'You tried to open $name $count× today';
  }

  @override
  String get metricasTentativasTitulo => 'Attempts & Give-ups';

  @override
  String get metricasTentativasHoje => 'Attempts today';

  @override
  String get metricasDesistenciasHoje => 'Give-ups today';

  @override
  String get metricasTentativas7d => 'Attempts (7 days)';

  @override
  String get metricasDesistencias7d => 'Give-ups (7 days)';

  @override
  String get metricasTentativasPorDia => 'Attempts per day';

  @override
  String get metricasTopEntidadesTentadas => 'Most attempted entities';

  @override
  String get metricasSemTentativas => 'No attempts recorded yet.';

  @override
  String metricasBloqueadasCount(int count) {
    return '$count blk';
  }

  @override
  String metricasDesistenciasCount(int count) {
    return '$count gave up';
  }

  @override
  String metricasAbertasCount(int count) {
    return '$count opened';
  }

  @override
  String get lembretesDeCotaTitulo => 'Configurable quota reminders';

  @override
  String get lembretesDeCotaDesc =>
      'Fires 1× per day per rule at each threshold reached (notification + pill + extension).';

  @override
  String get lembretesPorcentagem => 'Usage % thresholds';

  @override
  String get lembretesMinutosRestantes => 'Also by remaining minutes';

  @override
  String get lembretesAdicionarLimiar => 'Add';

  @override
  String get lembretesUsarPadraoGlobal => 'Use global default';

  @override
  String get lembretesSobrescreverRegra => 'Customize for this rule';

  @override
  String get lembretesSalvos => 'Quota reminders saved.';

  @override
  String lembreteCotaNotifTitulo(String name) {
    return 'Quota reminder: $name';
  }

  @override
  String lembreteCotaPctCorpo(int pct, int mins) {
    return '$pct% of daily quota used ($mins min left).';
  }

  @override
  String lembreteCotaMinCorpo(int mins) {
    return 'Only $mins minutes of usage left today.';
  }

  @override
  String duracaoMinutos(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n minutes',
      one: '1 minute',
      zero: '0 minutes',
    );
    return '$_temp0';
  }

  @override
  String duracaoHoras(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n hours',
      one: '1 hour',
      zero: '0 hours',
    );
    return '$_temp0';
  }

  @override
  String get dndDuranteFocoTitulo =>
      'Turn on system Do Not Disturb during focus';

  @override
  String get dndDuranteFocoDesc =>
      'Enables Do Not Disturb during focus (Pomodoro) and restores it on exit if Chronos turned it on.';

  @override
  String dndBackendDetectado(String backend) {
    return 'Detected backend: $backend';
  }

  @override
  String get dndIndisponivelWindows =>
      'Unavailable on Windows (no stable public Focus/DND API). Chronos silences only its own notifications during focus.';

  @override
  String get dndNenhumBackendLinux =>
      'No compatible notification daemon detected (mako, swaync, dunst, GNOME, or KDE).';

  @override
  String get motivoSiteForcado => 'This site is fully blocked.';

  @override
  String get siteAbaFechadaPeloChronos => 'Chronos closed the tab.';

  @override
  String get servicoNotificacaoTitulo => 'Chronos active';

  @override
  String get servicoNotificacaoCorpo =>
      'Tracking screen time in the background';

  @override
  String get servicoNotificacaoCanalDescricao =>
      'Chronos screen time and focus monitoring';

  @override
  String backupDescricaoEm(String path) {
    return 'Export or restore your rules, allowlist, and preferences in $path.';
  }

  @override
  String backupsEncontradosEm(String dirs) {
    return 'Backups in $dirs';
  }

  @override
  String nenhumBackupEncontradoEm(String dirs) {
    return 'No chronos-backup-*.json files found in $dirs.';
  }

  @override
  String get escolherArquivoBackup => 'Choose file';

  @override
  String enquantoOAntiBurlaEstiverAtivoAndroid(Object p0) {
    return 'While Anti-Bypass is on:\n\n• Device Admin prevents uninstalling Chronos and disables Force Stop in Android Settings;\n• Chronos blocks access to App Info, Accessibility, and Device Admin screens;\n• rules, filters, and extensions cannot be loosened;\n• note: Android does not allow apps to auto-restart or keep Accessibility on after a system/ADB Force Stop until Chronos is opened again.\n\n$p0';
  }

  @override
  String get pilulaEsconderAppAberto => 'Hide pill while Chronos is open';

  @override
  String get pilulaEsconderAppAbertoDescricao =>
      'Hides the pill while the main window is visible; it returns when minimized or closed to tray.';

  @override
  String get pilulaFlutuanteAndroid => 'Floating pill on screen';

  @override
  String get pilulaFlutuanteAndroidDescricao =>
      'Shows a draggable bubble with the group icon and remaining time while using an app or site with a rule. Tap to open Chronos or use the button to hide it.';

  @override
  String get pilulaOlhoAoEsconderAndroidDescricao =>
      'When off, the hide button removes the pill until you switch to another app or site with a rule.';

  @override
  String get pilulaEsconderAppAbertoAndroidDescricao =>
      'Hides the pill while Chronos is open in the foreground; it reappears when returning to the ruled app.';

  @override
  String get definirSenhaResponsavelTitulo =>
      'Guardian password (to unlock the child)';

  @override
  String get definirSenhaResponsavelHint =>
      'At least 4 characters — never use the pairing PIN';

  @override
  String get confirmarSenhaResponsavelHint => 'Confirm the guardian password';

  @override
  String get senhasNaoConferem => 'The guardian passwords do not match.';

  @override
  String get senhaResponsavelCurta =>
      'The guardian password must have at least 4 characters.';

  @override
  String get escanearQrComCamera => 'Scan QR code with the camera';

  @override
  String get codigoSeisPalavrasLabel => 'Or type the 6 words:';

  @override
  String get enderecosLocaisDisponiveis => 'Local addresses of this device';

  @override
  String get enderecoManualLabel => 'Manual address (ip:port)';

  @override
  String get enderecoManualHint => 'E.g.: 192.168.1.50:5548 or 127.0.0.1:5548';

  @override
  String get dispositivosNaRedeLocal => 'Devices found on the local network';

  @override
  String get gerarNovoCodigoPareamento => 'Generate new code';

  @override
  String codigoExpiraEm(int mins) {
    return 'Expires in $mins min';
  }

  @override
  String get pareamentoObrigatorioAviso =>
      'Finish pairing with the other device to continue.';

  @override
  String get aguardandoConexaoDoResponsavel =>
      'Waiting for the guardian\'s device to connect...';

  @override
  String pareamentoConcluidoCom(String nome) {
    return 'Paired with $nome!';
  }

  @override
  String get familiaTitulo => 'Family & Devices';

  @override
  String get familiaSubtitulo =>
      'Parental control between devices over an encrypted local network';

  @override
  String get sincronizarAgora => 'Sync now';

  @override
  String estadoConexaoSync(int port) {
    return 'Local server on port $port';
  }

  @override
  String get dispositivosDoFilho => 'Child\'s devices';

  @override
  String get nenhumFilhoPareado => 'No child device paired yet.';

  @override
  String get familiaAlertasTitulo => 'Alerts';

  @override
  String familiaAlertasNovos(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count new',
      one: '1 new',
    );
    return '$_temp0';
  }

  @override
  String get familiaAlertasMarcarVistos => 'Mark as seen';

  @override
  String get familiaAlertasVazio =>
      'No alerts. Bypass attempts, Chronos stopped and devices out of reach show up here.';

  @override
  String get familiaAlertasMostrarTodos => 'Show all';

  @override
  String get familiaAlertasMostrarMenos => 'Show less';

  @override
  String get relatorioSemanaTitulo => 'Last 7 days report';

  @override
  String relatorioTotal(String tempo) {
    return 'Total use: $tempo';
  }

  @override
  String relatorioTentativas(int n) {
    return 'Blocked attempts: $n';
  }

  @override
  String relatorioAlertas(int n) {
    return 'Alerts: $n';
  }

  @override
  String relatorioRegrasAlteradas(int n) {
    return 'Rules changed: $n';
  }

  @override
  String relatorioDiasNaCota(int n) {
    return 'Days within quota: $n/7';
  }

  @override
  String relatorioSequencia(int n) {
    return 'Current streak: $n days';
  }

  @override
  String get relatorioSemUso => 'No use recorded on the parental rules.';

  @override
  String ultimoContatoEm(String quando) {
    return 'Last contact: $quando';
  }

  @override
  String get usoHojePorRegra => 'Today\'s use by rule';

  @override
  String tentativasHoje(int count) {
    return 'Attempts today: $count';
  }

  @override
  String get regrasParaOFilho => 'Parental rules';

  @override
  String get novaRegraParental => 'New parental rule';

  @override
  String get parearOutroDispositivo => 'Pair another device';

  @override
  String get editarEnderecoManual => 'Edit address (ip:port)';

  @override
  String get desparearDispositivo => 'Unpair';

  @override
  String get desparearConfirmarTitulo => 'Unpair device?';

  @override
  String get desparearConfirmarDesc =>
      'Removes the link on both devices and rotates the group key.';

  @override
  String get desparearFilhoConfirmarDesc =>
      'Desfaz só o seu vínculo com este aparelho. Se houver outro responsável, ele continua cuidando. Quando o último sair, o aparelho fica livre: o Anti-Burla desliga e as regras ficam, mas podem ser editadas.';

  @override
  String get definidaPeloResponsavel => 'Set by the guardian';

  @override
  String get regraResponsavelNaoAfrouxa =>
      'Rules set by the guardian cannot be loosened or removed on the child\'s device.';

  @override
  String get apontarCameraParaQr =>
      'Point the camera at the QR code shown on the child\'s device';

  @override
  String get filhoSaiuDoModoParental => 'This device left parental mode.';

  @override
  String get removerAviso => 'Remove';

  @override
  String get regraParaQualFilho => 'Apps installed on:';

  @override
  String get appsDoFilhoAindaNaoRecebidos =>
      'No apps received from this child yet. Click \"Sync now\" with the child connected.';

  @override
  String get nuvemTitulo => 'Cloud sync';

  @override
  String get nuvemDescricao =>
      'Use your own cloud to keep devices in sync even on different networks. Everything is encrypted: the provider cannot read the data.';

  @override
  String get nuvemDesconectada => 'No cloud connected.';

  @override
  String nuvemConectadaA(String provider, String label) {
    return 'Connected: $provider ($label)';
  }

  @override
  String nuvemUltimaSync(String quando) {
    return 'Last sync: $quando';
  }

  @override
  String get nuvemNunca => 'not synced yet';

  @override
  String nuvemUltimoErro(String erro) {
    return 'Last error: $erro';
  }

  @override
  String nuvemAviso(String aviso) {
    return 'Warning: $aviso';
  }

  @override
  String nuvemApagamentos(int count) {
    return 'Deletions detected in the cloud: $count';
  }

  @override
  String get nuvemGerenciadaPeloResponsavel =>
      'This device\'s cloud was set by the guardian.';

  @override
  String get nuvemSincronizarAgora => 'Sync now';

  @override
  String get nuvemDesconectar => 'Disconnect';

  @override
  String get nuvemConectarWebdav => 'Connect WebDAV (Nextcloud and others)';

  @override
  String get nuvemWebdavUrl => 'WebDAV address (https://…)';

  @override
  String get nuvemWebdavUsuario => 'Username';

  @override
  String get nuvemWebdavSenha => 'App password';

  @override
  String get nuvemConectar => 'Connect';

  @override
  String nuvemEntrarCom(String provider) {
    return 'Sign in with $provider';
  }

  @override
  String nuvemProvedorIndisponivel(String provider) {
    return '$provider is not available in this version.';
  }

  @override
  String get nuvemAguardandoNavegador =>
      'Finish the authorization in the browser…';

  @override
  String get nuvemConfirmarDesconectar =>
      'Disconnect the cloud? Paired devices will be notified.';

  @override
  String get nuvemCamposObrigatorios =>
      'Fill in address, username and password.';

  @override
  String get meusAparelhosTitulo => 'My devices';

  @override
  String meusAparelhosSubtitulo(String provedor) {
    return 'Devices linked to your $provedor cloud';
  }

  @override
  String get meusAparelhosSemNuvem =>
      'Connect a cloud in Settings → Cloud sync to see and sync your other devices.';

  @override
  String get meusAparelhosCriarTitulo => 'Create your devices group';

  @override
  String get meusAparelhosCriarDesc =>
      'This cloud has no group yet. Create the sync password: the other devices will ask for it once.';

  @override
  String get meusAparelhosRecriarTitulo =>
      'This cloud does not have your group';

  @override
  String get meusAparelhosRecriarDesc =>
      'This device is already in a group, but the connected cloud does not have its key (folder deleted or another account). Recreate the group here with a sync password so the other devices can join.';

  @override
  String get meusAparelhosEntrarTitulo => 'Connect this device to the others';

  @override
  String get meusAparelhosEntrarDesc =>
      'This cloud already has a devices group. Type the sync password created on the first device.';

  @override
  String get senhaSincronizacao => 'Sync password';

  @override
  String get confirmarSenha => 'Confirm password';

  @override
  String get criarGrupo => 'Create group';

  @override
  String get recriarGrupo => 'Recreate group';

  @override
  String get entrarNoGrupo => 'Join group';

  @override
  String get esteAparelho => 'This device';

  @override
  String aparelhosCount(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n devices',
      one: '1 device',
    );
    return '$_temp0';
  }

  @override
  String get onlineAgora => 'Online now';

  @override
  String vistoHa(String tempo) {
    return 'Seen $tempo ago';
  }

  @override
  String hojeUso(String tempo) {
    return 'Today: $tempo';
  }

  @override
  String get renomearAparelho => 'Rename device';

  @override
  String get nomeDoAparelho => 'Device name';

  @override
  String get tipoDoAparelho => 'Type';

  @override
  String get tipoDesktop => 'Desktop';

  @override
  String get tipoLaptop => 'Laptop';

  @override
  String get tipoPhone => 'Phone';

  @override
  String get tipoTablet => 'Tablet';

  @override
  String get removerDaLista => 'Remove from list';

  @override
  String removerAparelhoConfirmar(String nome) {
    return 'Remove \"$nome\" from the device list? If the old device is still in the cloud with this ID, it will not show up here again.';
  }

  @override
  String filtroSemSuporteTitulo(String service) {
    return '$service blocked by the filter';
  }

  @override
  String filtroSemSuporteDesktop(String service) {
    return 'The $service filter is on. Use $service in a browser with the Chronos extension.';
  }

  @override
  String get filtroSemSuporteNavegadorMotivo =>
      'Filter not supported in this browser';

  @override
  String filtroSemSuporteAndroid(String service) {
    return 'The $service filter is on — open it in the Focused browser.';
  }

  @override
  String get filtroSemSuporteBadge => 'FILTER NOT SUPPORTED';

  @override
  String get navegadorSemSuporteAviso =>
      'Browser not supported. Use Chrome, Firefox, Edge, Brave or the Focused browser.';

  @override
  String get abrirNavegadorRecomendado => 'Open in browser';

  @override
  String get abrirNoNavegadorFocado => 'Open in Focused browser';

  @override
  String get navegadorFocadoTitulo => 'Focused browser';

  @override
  String get navegadorFocadoSubtitulo =>
      'Use your social networks here with the Chronos filters on.';

  @override
  String get navegadorFocadoTrocarServico => 'Switch service';

  @override
  String get navegadorFocadoVoltar => 'Back';

  @override
  String get navegadorFocadoRecarregar => 'Reload';

  @override
  String get navegadorFocadoEnderecoLeitura => 'Address (read-only)';

  @override
  String get navegadorFocadoFiltroAtivo => 'Filter on';

  @override
  String get navegadorFocadoSemFiltro => 'No filter on';

  @override
  String get gruposDeOutrosAparelhos => 'Groups from other devices';

  @override
  String get copiarParaEsteAparelho => 'Copy to this device';

  @override
  String get jaNesteAparelho => 'Already on this device';

  @override
  String get semOutrosAparelhos =>
      'No other device linked to the group yet. Connect the same cloud on the other devices and sign in with the sync password.';

  @override
  String get semGruposNosOutrosAparelhos =>
      'No groups created on the other devices yet.';

  @override
  String cotaDiariaCurta(String tempo) {
    return '$tempo/day';
  }

  @override
  String noAparelhoOrigem(String aparelho) {
    return 'From $aparelho';
  }

  @override
  String get painelFiltrosTitulo => 'Content filters';

  @override
  String get painelFiltrosAbrir => 'Open content filters';

  @override
  String get regrasDoResponsavelNaoAceitamToken =>
      'Guardian rules do not accept emergency tokens.';

  @override
  String get winFirefoxExtensaoAssinadaAusente =>
      'Firefox: signed extension missing';

  @override
  String get extensaoAusenteNotifTitulo => 'Chronos extension missing';

  @override
  String extensaoAusenteNotifCorpo(String navegador) {
    return 'Chronos extension missing in $navegador. Reinstall it to use this browser.';
  }

  @override
  String get extensaoAusenteNotifBotao => 'Reinstall extension';

  @override
  String get respiroSemExtensaoNotifCorpo =>
      'Open this site in a browser with the Chronos extension to take the breath.';

  @override
  String extensaoDesatualizadaNo(String navegador) {
    return 'Outdated extension in $navegador';
  }

  @override
  String extensaoDesatualizadaNoVersao(
    String navegador,
    String reported,
    String expected,
  ) {
    return 'Outdated extension in $navegador (v$reported → v$expected)';
  }

  @override
  String portaOcupadaAviso(int porta) {
    return 'Port $porta is in use by another program. Browser blocking is off until it is freed.';
  }

  @override
  String get dadosDanificadosTitulo => 'Chronos data is damaged';

  @override
  String get dadosDanificadosSubtitulo =>
      'The database could not be opened safely. Choose an option below to recover or start over.';

  @override
  String dadosDanificadosMotivo(String motivo) {
    return 'Reason: $motivo';
  }

  @override
  String dadosDanificadosArquivo(String caminho) {
    return 'File: $caminho';
  }

  @override
  String dadosDanificadosBackupDisponivel(String data) {
    return 'Backup available: $data';
  }

  @override
  String get dadosDanificadosRestaurar => 'Restore automatic backup';

  @override
  String get dadosDanificadosComecarDoZero => 'Start over';

  @override
  String get dadosDanificadosConfirmarTitulo => 'Start over?';

  @override
  String dadosDanificadosConfirmarMensagem(String caminho) {
    return 'Your rules and history on this device will be lost; the damaged file is kept at $caminho.';
  }

  @override
  String get dadosDanificadosCancelar => 'Cancel';

  @override
  String dadosDanificadosAindaInacessivel(String motivo) {
    return 'The database still could not be opened ($motivo).';
  }

  @override
  String get dadosDanificadosTentarDeNovo => 'Try again';

  @override
  String dadosDanificadosProtecaoAbComData(String data) {
    return 'Unavailable while Anti-Bypass is on (until $data).';
  }

  @override
  String get dadosDanificadosProtecaoAb =>
      'Unavailable while Anti-Bypass is on.';

  @override
  String get dadosDanificadosProtecaoParental => 'Ask the guardian.';

  @override
  String get dadosDanificadosProtecaoDesconhecida =>
      'Unavailable: could not confirm that protection is off.';

  @override
  String get dadosDanificadosRegrasAtivas =>
      'Your rules stay in effect, with half the quota, until you restore.';

  @override
  String sitesAdicionados(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count sites added',
      one: '1 site added',
    );
    return '$_temp0';
  }

  @override
  String sitesAdicionadosComRepetidos(int added, int duplicates) {
    String _temp0 = intl.Intl.pluralLogic(
      added,
      locale: localeName,
      other: '$added sites added',
      one: '1 site added',
    );
    String _temp1 = intl.Intl.pluralLogic(
      duplicates,
      locale: localeName,
      other: '$duplicates duplicates ignored',
      one: '1 duplicate ignored',
    );
    return '$_temp0 ($_temp1)';
  }

  @override
  String nenhumSiteNovoRepetidosIgnorados(int duplicates) {
    String _temp0 = intl.Intl.pluralLogic(
      duplicates,
      locale: localeName,
      other: '$duplicates duplicates ignored',
      one: '1 duplicate ignored',
    );
    return 'No new sites ($_temp0)';
  }

  @override
  String get fusoHorario => 'Time zone';

  @override
  String chronosUsaOFuso(String tz) {
    return 'Chronos uses the $tz time zone';
  }

  @override
  String sistemaEstaEmFuso(String tz) {
    return 'The system is on $tz';
  }

  @override
  String usarFusoDoSistema(String tz) {
    return 'Use the system time zone ($tz)';
  }

  @override
  String get fusoAlterado => 'Time zone changed';

  @override
  String get semEspacoContinuaContando =>
      'Out of disk space: Chronos keeps counting your use.';

  @override
  String get chronosNaoPodeBloquearASiMesmo => 'Chronos can\'t block itself.';

  @override
  String get padrao => 'Padrão';

  @override
  String get buscarSimboloHint => 'Buscar símbolo...';

  @override
  String get nenhumSimboloEncontrado => 'Nenhum símbolo encontrado';

  @override
  String get categoriaIconeVideo => 'Vídeo';

  @override
  String get categoriaIconeSocial => 'Social';

  @override
  String get categoriaIconeMensagens => 'Mensagens';

  @override
  String get categoriaIconeEstudo => 'Estudo';

  @override
  String get categoriaIconeTrabalho => 'Trabalho';

  @override
  String get categoriaIconeAudio => 'Áudio';

  @override
  String get categoriaIconeCompras => 'Compras';

  @override
  String get categoriaIconeVida => 'Vida';

  @override
  String get iconeJogosConsole => 'Jogos / Console';

  @override
  String get iconeFliperamaSciFi => 'Fliperama / Sci-Fi';

  @override
  String get iconeCassinoSorte => 'Cassino / Sorte';

  @override
  String get iconeRobosIa => 'Robôs / IA';

  @override
  String get iconePuzzlePassatempo => 'Puzzle / Passatempo';

  @override
  String get iconeCinemaFilmes => 'Cinema / Filmes';

  @override
  String get iconeTvSeries => 'TV / Séries';

  @override
  String get iconeVideoPlayer => 'Vídeo / Player';

  @override
  String get iconeStreamingAoVivo => 'Streaming ao vivo';

  @override
  String get iconeYoutube => 'YouTube';

  @override
  String get iconeWebNavegador => 'Web / Navegador';

  @override
  String get iconeRedesSociais => 'Redes Sociais';

  @override
  String get iconeFotosInstagram => 'Fotos / Instagram';

  @override
  String get iconeCurtidasReacoes => 'Curtidas / Reações';

  @override
  String get iconeHashtagTendencias => 'Hashtag / Tendências';

  @override
  String get iconeMencioneUsuarios => 'Mencione / Usuários';

  @override
  String get iconeChatMensagens => 'Chat / Mensagens';

  @override
  String get iconeForunsConversas => 'Fóruns / Conversas';

  @override
  String get iconeEmailNotificacoes => 'E-mail / Notificações';

  @override
  String get iconeChamadasVoz => 'Chamadas / Voz';

  @override
  String get iconeAulasFaculdade => 'Aulas / Faculdade';

  @override
  String get iconeLeituraLivros => 'Leitura / Livros';

  @override
  String get iconeBiblioteca => 'Biblioteca';

  @override
  String get iconePesquisaMente => 'Pesquisa / Mente';

  @override
  String get iconeCalculoExatas => 'Cálculo / Exatas';

  @override
  String get iconeTrabalhoNegocios => 'Trabalho / Negócios';

  @override
  String get iconeComputadorMonitor => 'Computador / Monitor';

  @override
  String get iconeNotebook => 'Notebook';

  @override
  String get iconeTerminalCli => 'Terminal / CLI';

  @override
  String get iconeProgramacaoCodigo => 'Programação / Código';

  @override
  String get iconeFerramentasSuporte => 'Ferramentas / Suporte';

  @override
  String get iconeNotasRedacao => 'Notas / Redação';

  @override
  String get iconeMusica => 'Música';

  @override
  String get iconeFonesAudio => 'Fones / Áudio';

  @override
  String get iconeRadioNoticias => 'Rádio / Notícias';

  @override
  String get iconePodcasts => 'Podcasts';

  @override
  String get iconeVozSom => 'Voz / Som';

  @override
  String get iconeCarrinhoEcommerce => 'Carrinho / E-commerce';

  @override
  String get iconeSacolaVarejo => 'Sacola / Varejo';

  @override
  String get iconeLojasVitrine => 'Lojas / Vitrine';

  @override
  String get iconeCartaoFinancas => 'Cartão / Finanças';

  @override
  String get iconeNoticiasImprensa => 'Notícias / Imprensa';

  @override
  String get iconeArtigosTextos => 'Artigos / Textos';

  @override
  String get iconeCronometroPomodoro => 'Cronômetro / Pomodoro';

  @override
  String get iconeAlarmeDespertador => 'Alarme / Despertador';

  @override
  String get iconeArteDesign => 'Arte / Design';

  @override
  String get iconeExerciciosTreino => 'Exercícios / Treino';

  @override
  String get iconeCafePausa => 'Café / Pausa';

  @override
  String get iconeComidaRestaurantes => 'Comida / Restaurantes';

  @override
  String get iconeViagensVoos => 'Viagens / Voos';

  @override
  String get iconeExploracaoTurismo => 'Exploração / Turismo';

  @override
  String get iconeSaudeBemEstar => 'Saúde / Bem-Estar';

  @override
  String get iconeCriatividadeDestaque => 'Criatividade / Destaque';

  @override
  String extensaoDescompactadaPronta(String version, String extensionId) {
    return 'Extensão descompactada v$version ($extensionId) pronta.';
  }

  @override
  String pacotesCrxXpiProntos(String version, String extensionId) {
    return 'Pacotes CRX3 v$version ($extensionId) e XPI prontos.';
  }

  @override
  String get raizProjetoNaoEncontradaExtensao =>
      'Raiz do projeto não encontrada para chronos_extension.';

  @override
  String diretorioExtensaoNaoEncontrado(String path) {
    return 'Diretório da extensão não encontrado: $path';
  }

  @override
  String get falhaCompactarPacoteExtensao =>
      'Falha ao compactar pacote da extensão.';

  @override
  String pacotesLojasGeradosComSucesso(String version) {
    return 'Pacotes das lojas gerados com sucesso para v$version.';
  }

  @override
  String get politicasPrivacidadeSincronizadas =>
      'Políticas de privacidade sincronizadas.';

  @override
  String get firefoxPolicyPipeSoWindows =>
      'applyFirefoxPolicy via pipe disponível apenas no Windows.';

  @override
  String get politicasLojasSoWindows =>
      'Políticas das lojas disponíveis apenas no Windows.';

  @override
  String get atualizacaoServicoSoWindows =>
      'Atualização via serviço disponível apenas no Windows.';

  @override
  String get contratoAdminSoLinuxWindows =>
      'Contrato de administrador disponível apenas no Linux e Windows.';

  @override
  String get novidades => 'Novidades';

  @override
  String get semNovidades => 'Sem novidades';

  @override
  String get versaoDeDesenvolvimento => 'Versão de desenvolvimento';

  @override
  String get versaoInstalada => 'instalada';

  @override
  String get novidadesDestaVersao => 'Veja as novidades desta versão';

  @override
  String get versaoDesconhecida => 'versão desconhecida';

  @override
  String get atualizeEsteAparelho => 'Atualize este aparelho';

  @override
  String get aparelhosDaFamilia => 'Aparelhos da família';

  @override
  String get aparelhosDaFamiliaSubtitulo =>
      'Todos os aparelhos de cada filho. Ao parear um aparelho, os outros do mesmo filho entram sozinhos quando ficarem online.';

  @override
  String get aguardandoAparelhoFicarOnline =>
      'Aguardando o aparelho ficar online';

  @override
  String get saiuDoControleParental => 'Saiu do controle parental';

  @override
  String get pendenteParearDiretoDica =>
      'Ele entra sozinho na próxima sincronização. Se não entrar (aparelho sem nuvem ou versão antiga), pareie direto.';

  @override
  String get nuncaSincronizou => 'Ainda não sincronizou';

  @override
  String get antiBurlaDoResponsavel => 'Anti-Burla do responsável';

  @override
  String get antiBurlaDoResponsavelExplicacao =>
      'Este aparelho está no controle parental. Só o responsável desliga o Anti-Burla, com a senha dele.';

  @override
  String get desligarComSenhaDoResponsavel =>
      'Desligar com a senha do responsável';

  @override
  String get senhaDoResponsavel => 'Senha do responsável';

  @override
  String get janelaInicioIgualFim =>
      'O início e o fim da janela de horário não podem ser iguais.';

  @override
  String familiaPessoasSubtitulo(String provedor) {
    return 'Pessoas e os aparelhos de cada uma · nuvem da família: $provedor';
  }

  @override
  String get familiaPessoasSubtituloSemNuvem =>
      'Pessoas e os aparelhos de cada uma';

  @override
  String get familiaTituloPessoas => 'Família';

  @override
  String get convidarAparelho => 'Convidar aparelho';

  @override
  String get dependentes => 'Dependentes';

  @override
  String get responsaveis => 'Responsáveis';

  @override
  String get responsaveisDesc =>
      'Todos veem as mesmas pessoas e regras. Cada um destrava os aparelhos com a própria senha.';

  @override
  String get novaPessoa => 'Nova pessoa';

  @override
  String pessoaResumo(int n, String tempo) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n aparelhos',
      one: '1 aparelho',
      zero: 'Nenhum aparelho',
    );
    return '$_temp0 · uso hoje $tempo';
  }

  @override
  String alertasChip(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n alertas',
      one: '1 alerta',
    );
    return '$_temp0';
  }

  @override
  String get tudoCerto => 'Tudo certo';

  @override
  String alertasNovosBanner(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n alertas novos',
      one: '1 alerta novo',
    );
    return '$_temp0';
  }

  @override
  String get verAlertas => 'Ver alertas';

  @override
  String get voceSufixo => '(você)';

  @override
  String get aparelhosSemPessoa => 'Aparelhos sem pessoa';

  @override
  String get aparelhosSemPessoaDesc =>
      'Mova cada aparelho para a pessoa que usa ele.';

  @override
  String get moverParaPessoa => 'Mover para…';

  @override
  String get semPessoa => 'Sem pessoa';

  @override
  String get desconectado => 'Desconectado';

  @override
  String get reconectar => 'Reconectar';

  @override
  String get excluir => 'Excluir';

  @override
  String get excluirAparelho => 'Excluir aparelho';

  @override
  String excluirAparelhoConfirmar(String nome) {
    return 'Excluir $nome da lista? Para ele voltar, será preciso parear de novo.';
  }

  @override
  String get nomeDaPessoa => 'Nome da pessoa';

  @override
  String get nenhumDependenteAinda =>
      'Nenhum dependente ainda. Crie uma pessoa e mova os aparelhos dela para cá, ou convide um aparelho.';

  @override
  String get renomearPessoa => 'Renomear pessoa';

  @override
  String get excluirPessoa => 'Excluir pessoa';

  @override
  String excluirPessoaConfirmar(String nome) {
    return 'Excluir $nome? Os aparelhos voltam para “Aparelhos sem pessoa”; as regras continuam.';
  }

  @override
  String get papelDependente => 'Dependente';

  @override
  String adicionarAparelhoDe(String nome) {
    return 'Adicionar aparelho de $nome';
  }

  @override
  String novaRegraPara(String nome) {
    return 'Nova regra para $nome';
  }

  @override
  String get aparelhosDaPessoa => 'Aparelhos';

  @override
  String regrasDe(String nome) {
    return 'Regras de $nome';
  }

  @override
  String criadaPor(String nome) {
    return 'Criada por $nome';
  }

  @override
  String get nenhumAparelhoDaPessoa =>
      'Nenhum aparelho ainda. Adicione um aparelho ou mova um aparelho sem pessoa para cá.';

  @override
  String nenhumaRegraDaPessoa(String nome) {
    return 'Nenhuma regra para $nome ainda.';
  }

  @override
  String get naoFoiPossivelCarregarPessoas =>
      'Não foi possível carregar as pessoas da família.';

  @override
  String get convidarParaFamilia => 'Convidar para a família';

  @override
  String get conviteParaQuem => 'Para quem é o aparelho?';

  @override
  String get conviteOutroResponsavel => 'Outro responsável';

  @override
  String get sairDaFamilia => 'Sair da família';

  @override
  String get sairDaFamiliaConfirmar =>
      'Este aparelho deixa de ser responsável: os outros responsáveis e os aparelhos da família são avisados e ele volta ao início (sem regras da família). Os outros responsáveis continuam cuidando da família.';

  @override
  String get conviteResponsavelAviso =>
      'Quem entrar como responsável terá os mesmos poderes que você (convidar, aprovar, criar e afrouxar regras), menos tirar você da família.';

  @override
  String get conviteSenhaPropria => 'Sua senha de responsável';

  @override
  String get conviteSenhaPropriaDesc =>
      'Este convite é para entrar como responsável. Crie a sua própria senha (pelo menos 4 caracteres): ela destrava os aparelhos da família.';

  @override
  String get conviteGerar => 'Gerar convite';

  @override
  String get conviteComoUsar =>
      'No aparelho novo, abra o Chronos, toque em \"Tenho um convite\", cole o link (ou leia o QR) e digite o código.';

  @override
  String get conviteCodigoTitulo =>
      'Código: diga em voz alta, não mande junto com o link';

  @override
  String get conviteCopiarLink => 'Copiar link';

  @override
  String get conviteLinkCopiado => 'Link copiado';

  @override
  String conviteValeAte(String hora) {
    return 'Vale até $hora';
  }

  @override
  String get conviteVencido => 'Este convite venceu. Gere outro.';

  @override
  String get conviteAguardandoPedido =>
      'Aguardando o aparelho pedir para entrar…';

  @override
  String get convitePedidoTitulo => 'Pedido para entrar';

  @override
  String convitePedidoDe(String aparelho, String pessoa) {
    return '$aparelho quer entrar como aparelho de $pessoa.';
  }

  @override
  String convitePedidoResponsavel(String aparelho) {
    return '$aparelho quer entrar como responsável (mesmos poderes que você).';
  }

  @override
  String get conviteNomeDoAparelho => 'Nome do aparelho';

  @override
  String get aprovar => 'Aprovar';

  @override
  String get recusar => 'Recusar';

  @override
  String conviteAprovado(String nome) {
    return '$nome entrou na família.';
  }

  @override
  String get conviteRecusado => 'Pedido recusado.';

  @override
  String get conviteParearPelaRede => 'Parear pela mesma rede (alternativa)';

  @override
  String get conviteSemDependentes =>
      'Crie primeiro a pessoa para quem é o aparelho (Nova pessoa).';

  @override
  String pedidosParaEntrar(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n pedidos para entrar na família',
      one: '1 pedido para entrar na família',
    );
    return '$_temp0';
  }

  @override
  String get tenhoUmConvite => 'Tenho um convite';

  @override
  String get entrarComConvite => 'Entrar na família com convite';

  @override
  String get conviteLinkCampo => 'Link do convite';

  @override
  String get conviteLinkHint => 'Cole o link que o responsável mandou';

  @override
  String get conviteCodigoCampo => 'Código de 8 dígitos';

  @override
  String get conviteLerQr => 'Ler o QR do convite';

  @override
  String get enviarPedido => 'Enviar pedido';

  @override
  String conviteAguardandoAprovacao(String nome) {
    return 'Aguardando $nome aprovar este aparelho…';
  }

  @override
  String get conviteEntrou => 'Pronto! Este aparelho entrou na família.';

  @override
  String conviteEntrouDe(String pessoa) {
    return 'Pronto! Este aparelho agora é de $pessoa.';
  }

  @override
  String get conviteFoiRecusado => 'O responsável recusou o pedido.';

  @override
  String get cancelarPedido => 'Cancelar pedido';

  @override
  String get verPedido => 'Ver pedido';

  @override
  String get erroNomeRegraVazio => 'Informe um nome para a regra.';

  @override
  String get erroNomeRegraDuplicado => 'Já existe outra regra com esse nome.';

  @override
  String get acessibilidadeDesligadaFaixa =>
      'O bloqueio de apps não está funcionando: a Acessibilidade do Chronos está desligada.';

  @override
  String get acessibilidadeLigar => 'Ligar';
}
