import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/chronos_card.dart';

class OnboardingScreen extends StatefulWidget {
  final VoidCallback onOnboardingCompleted;

  const OnboardingScreen({super.key, required this.onOnboardingCompleted});

  @override
  State<OnboardingScreen> createState() => _OnboardingScreenState();
}

class _AppRuleDraft {
  final String entityId;
  final String displayName;
  final IconData icon;
  bool isEnabled = true;
  int quotaMinutes; // em minutos
  bool isCompletelyBlocked = false;
  String targetType; // 'APP', 'SITE', 'KEYWORD', 'GROUP'
  String pattern;
  int? weekendQuotaMinutes;
  String? scheduleJson;

  _AppRuleDraft({
    required this.entityId,
    required this.displayName,
    required this.icon,
    required this.quotaMinutes,
    this.targetType = 'GROUP',
    this.pattern = '',
    this.weekendQuotaMinutes,
    this.scheduleJson,
  });
}

class _OnboardingScreenState extends State<OnboardingScreen> {
  // Steps: 0: Modo, 1: Papel Parental, 2: Pareamento, 3: Personalização de Bloqueio (Pessoal)
  int _currentStep = 0;
  String _deviceRole = 'NONE'; // 'NONE', 'PARENT' ou 'CHILD'
  OnboardingStateDto? _initialState;
  bool _loading = true;

  // Personalização de Bloqueio (Modo Pessoal)
  bool _enableRatchet24h = true;
  bool _enableOverlay = true;
  bool _enableMediaPause = true;
  BrowserInstallResult? _browserInstallResult;
  ChronosGuardStatus? _guardStatus;
  bool _scanningBrowsers = false;

  // Sem presets de sites ou apps pré-configurados
  final List<_AppRuleDraft> _personalRules = [];

  // Controllers para pareamento parental
  final TextEditingController _passwordController = TextEditingController();
  final TextEditingController _codeInputController = TextEditingController();
  bool _isPairedSuccess = false;
  String _pairingMessage = '';

  @override
  void initState() {
    super.initState();
    _loadState();
    _checkBrowsers();
  }

  Future<void> _checkBrowsers() async {
    if (mounted) setState(() => _scanningBrowsers = true);
    try {
      final res = await BrowserExtensionInstaller.installAll(forceMandatory: true);
      final guard = await ChronosGuardService.checkStatus();
      if (mounted) {
        setState(() {
          _browserInstallResult = res;
          _guardStatus = guard;
          _scanningBrowsers = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _scanningBrowsers = false);
    }
  }

  @override
  void dispose() {
    _passwordController.dispose();
    _codeInputController.dispose();
    super.dispose();
  }

  Future<void> _loadState() async {
    try {
      final s = await getOnboardingState();
      if (mounted) {
        setState(() {
          _initialState = s;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _finishSelfControlWithCustomization() async {
    // 0. Instalação obrigatória da extensão e políticas em todos os navegadores do dispositivo
    await BrowserExtensionInstaller.installAll(forceMandatory: true);

    // 1. Salva cada regra personalizada no SQLite
    for (final draft in _personalRules) {
      if (!draft.isEnabled) continue;
      final quotaSec = draft.isCompletelyBlocked ? 0 : draft.quotaMinutes * 60;
      await saveRule(
        entityId: draft.entityId,
        displayName: draft.displayName,
        dailyQuotaSeconds: quotaSec,
        mode: 'SELF_CONTROL',
        targetType: draft.targetType,
        pattern: draft.pattern.isNotEmpty ? draft.pattern : draft.entityId,
        weekendQuotaSeconds: draft.weekendQuotaMinutes != null ? draft.weekendQuotaMinutes! * 60 : null,
        scheduleJson: draft.scheduleJson,
      );

      if (draft.isCompletelyBlocked) {
        await toggleEntityBlock(entityId: draft.entityId, blocked: true);
      }

      // Se a trava da catraca de 24h foi ativada
      if (_enableRatchet24h) {
        await lockRatchet(entityId: draft.entityId, hours: 24);
      }
    }

    // 2. Conclui o onboarding
    // Keep the language shown during the setup.
    await setPrimaryLanguage(lang: kAppLanguages.firstWhere((l) => localeForCode(l.$1) == appLocale.value, orElse: () => kAppLanguages.first).$1);
    final res = await saveOnboardingChoice(
      appMode: 'SELF_CONTROL',
      deviceRole: 'NONE',
      pairingSecret: null,
    );

    if (!mounted) return;
    if (res.success) {
      widget.onOnboardingCompleted();
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        context.feedbackSnackBar(res.message, ok: false),
      );
    }
  }

  Future<void> _addNewBlockDraft() async {
    final result = await AddBlockDialog.show(context);
    if (result == null) return;

    final existingIdx = _personalRules.indexWhere((r) => r.entityId == result.entityId);
    if (existingIdx != -1) {
      setState(() {
        _personalRules[existingIdx].isEnabled = true;
        _personalRules[existingIdx].quotaMinutes = (result.dailyQuotaSeconds ~/ 60);
        _personalRules[existingIdx].isCompletelyBlocked = result.isCompletelyBlocked;
        _personalRules[existingIdx].pattern = result.pattern;
        _personalRules[existingIdx].scheduleJson = result.scheduleJson;
      });
      return;
    }

    IconData icon = Icons.apps;
    if (result.targetType == 'SITE') icon = Icons.public;
    if (result.targetType == 'KEYWORD') icon = Icons.key;
    if (result.targetType == 'GROUP') icon = Icons.sports_esports;

    setState(() {
      _personalRules.add(
        _AppRuleDraft(
          entityId: result.entityId,
          displayName: result.displayName,
          icon: icon,
          quotaMinutes: result.isCompletelyBlocked ? 0 : (result.dailyQuotaSeconds ~/ 60),
          targetType: result.targetType,
          pattern: result.pattern,
          weekendQuotaMinutes: result.weekendQuotaSeconds != null ? result.weekendQuotaSeconds! ~/ 60 : null,
          scheduleJson: result.scheduleJson,
        )..isCompletelyBlocked = result.isCompletelyBlocked,
      );
    });
  }

  Future<void> _finishParentalSetup() async {
    await BrowserExtensionInstaller.installAll(forceMandatory: true);
    // Keep the language shown during the setup.
    await setPrimaryLanguage(lang: kAppLanguages.firstWhere((l) => localeForCode(l.$1) == appLocale.value, orElse: () => kAppLanguages.first).$1);
    final res = await saveOnboardingChoice(
      appMode: 'PARENTAL',
      deviceRole: _deviceRole,
      pairingSecret: _passwordController.text.trim().isNotEmpty
          ? _passwordController.text.trim()
          : null,
    );
    if (!mounted) return;
    if (res.success) {
      widget.onOnboardingCompleted();
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        context.feedbackSnackBar(res.message, ok: false),
      );
    }
  }

  Future<void> _tryPairCode(String codeOrPassword) async {
    if (codeOrPassword.trim().isEmpty) return;
    final res = await verifyAndPairDevice(codeOrPassword: codeOrPassword.trim());
    if (!mounted) return;
    setState(() {
      _isPairedSuccess = res.success;
      _pairingMessage = res.message;
    });
  }

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return const Scaffold(
        body: Center(child: CircularProgressIndicator()),
      );
    }

    final disableAnimations = MediaQuery.disableAnimationsOf(context);
    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: EdgeInsets.symmetric(
              horizontal: context.space(6),
              vertical: context.space(7),
            ),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 720),
              child: AnimatedSwitcher(
                duration: disableAnimations ? Duration.zero : const Duration(milliseconds: 300),
                child: _buildCurrentStepWidget(),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildCurrentStepWidget() {
    switch (_currentStep) {
      case 0:
        return _buildStep1ModeSelection();
      case 1:
        return _buildStep2ParentalRoleSelection();
      case 2:
        return _buildStep3Pairing();
      case 3:
        return _buildStepPersonalBlockCustomization();
      default:
        return _buildStep1ModeSelection();
    }
  }

  // STEP 0: Seleção de Modo (Pessoal vs Parental)
  /// First choice of the setup: app language (pre-selected from the system language).
  Widget _buildLanguagePicker() {
    final current = kAppLanguages.firstWhere(
      (l) => localeForCode(l.$1) == appLocale.value,
      orElse: () => kAppLanguages.first,
    ).$1;
    return Align(
      alignment: Alignment.centerRight,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 220),
        child: DropdownButtonFormField<String>(
          initialValue: current,
          isDense: true,
          isExpanded: true,
          decoration: const InputDecoration(
            prefixIcon: Icon(Icons.translate_outlined, size: 18),
            isDense: true,
          ),
          items: [
            for (final (code, label) in kAppLanguages)
              DropdownMenuItem(
                value: code,
                child: Text(label, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: (code) async {
            if (code == null) return;
            final res = await setPrimaryLanguage(lang: code);
            setAppLanguageCode(res.success && res.message.isNotEmpty ? res.message : code);
          },
        ),
      ),
    );
  }

  Widget _buildStep1ModeSelection() {
    final tokens = context.tokens;
    return Column(
      key: const ValueKey('step_0_mode'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _buildLanguagePicker(),
        SizedBox(height: context.space(2)),
        Row(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Container(
              padding: EdgeInsets.all(context.space(3)),
              decoration: BoxDecoration(
                color: tokens.primary.withValues(alpha: 0.15),
                shape: BoxShape.circle,
                border: Border.all(color: tokens.primary, width: tokens.borderWidth),
              ),
              child: Icon(Icons.hourglass_empty_rounded, color: tokens.primary, size: 36),
            ),
          ],
        ),
        SizedBox(height: context.space(4)),
        Text(
          tr.bemVindoAoChronos,
          style: context.text.headlineMedium?.copyWith(fontWeight: FontWeight.bold),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(2)),
        Text(
          tr.seuMotorDeFocoEstritoE,
          style: context.text.bodyLarge?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(7)),

        // Opção 1: Controle Pessoal
        _SelectionCard(
          icon: Icons.psychology_outlined,
          iconColor: tokens.primary,
          title: tr.controlePessoalAutoControle,
          subtitle: tr.paraGerenciarSeuProprioTempoE,
          features: [
            tr.onbAutoControleDesc,
            tr.modoCatracaRatchetReducoesSaoImediatas,
            tr.t2TokensMensaisDeEmergencia1h,
            tr.bloqueioAtivoComSobreposicaoDeJanela,
          ],
          buttonText: tr.configurarBloqueiosPessoais,
          buttonColor: tokens.primary,
          onPressed: () {
            setState(() {
              _currentStep = 3; // Vai para a Personalização de Bloqueio
            });
          },
        ),

        SizedBox(height: context.space(5)),

        // Opção 2: Controle Parental
        _SelectionCard(
          icon: Icons.family_restroom_outlined,
          iconColor: tokens.accent,
          title: tr.controleParentalSupervisao,
          subtitle: tr.paraPaisEResponsaveisGerenciaremDispositivos,
          features: [
            tr.onbParentalDesc,
            tr.dispositivoDoDependenteProtegidoContraAlteracoes,
            tr.pareamentoSeguroViaQrCodeOu,
            tr.gestaoDeAprovacaoDeBinariosE,
          ],
          buttonText: tr.configurarControleParental,
          buttonColor: tokens.accent,
          onPressed: () {
            setState(() {
              _currentStep = 1;
            });
          },
        ),
      ],
    );
  }

  // STEP 3: Personalização de Bloqueio no Modo Pessoal
  Widget _buildStepPersonalBlockCustomization() {
    final tokens = context.tokens;
    return Column(
      key: const ValueKey('step_3_personal_customization'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            IconButton(
              icon: const Icon(Icons.arrow_back),
              onPressed: () => setState(() => _currentStep = 0),
            ),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    tr.personalizacaoDeBloqueioTempoDeTela,
                    style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold),
                  ),
                  Text(
                    tr.ajusteOTempoDeTelaDiario,
                    style: context.text.bodySmall,
                  ),
                ],
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(4)),

        // Card Obrigatório: Varredura e Instalação em Todos os Navegadores do Dispositivo
        _buildMandatoryBrowserCard(),

        SizedBox(height: context.space(5)),
        Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: context.space(2),
          runSpacing: context.space(2),
          children: [
            Text(
              tr.distracoesABloquear,
              style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
            ),
            FilledButton.tonalIcon(
              style: FilledButton.styleFrom(
                backgroundColor: tokens.primary.withValues(alpha: 0.15),
                foregroundColor: tokens.text,
              ),
              icon: const Icon(Icons.add, size: 18),
              label: Text(
                tr.adicionarAppOuSite,
                style: TextStyle(
                  fontSize: context.text.labelLarge?.fontSize,
                  fontWeight: FontWeight.w600,
                ),
              ),
              onPressed: _addNewBlockDraft,
            ),
          ],
        ),
        SizedBox(height: context.space(3)),

        // Lista de Aplicativos para Bloqueio / Tempo de Tela
        if (_personalRules.isEmpty)
          ChronosCard(
            color: tokens.mutedBg,
            padding: EdgeInsets.all(context.space(5)),
            child: Column(
              children: [
                Icon(Icons.shield_outlined, color: tokens.primary, size: 32),
                SizedBox(height: context.space(2)),
                Text(
                  tr.nenhumaSessaoPreConfiguradaCliqueEm,
                  textAlign: TextAlign.center,
                  style: context.text.bodySmall,
                ),
              ],
            ),
          ),
        ...List.generate(_personalRules.length, (index) {
          final draft = _personalRules[index];
          return ChronosCard(
            margin: EdgeInsets.only(bottom: context.space(3)),
            color: draft.isEnabled ? tokens.cardBg : tokens.mutedBg,
            padding: EdgeInsets.all(context.space(4)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Icon(
                      draft.icon,
                      color: draft.isEnabled ? tokens.primary : tokens.mutedText,
                      size: 24,
                    ),
                    SizedBox(width: context.space(3)),
                    Expanded(
                      child: Text(
                        draft.displayName,
                        overflow: TextOverflow.ellipsis,
                        style: context.text.titleSmall?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: draft.isEnabled ? tokens.text : tokens.mutedText,
                        ),
                      ),
                    ),
                    Switch(
                      value: draft.isEnabled,
                      onChanged: (val) {
                        setState(() => draft.isEnabled = val);
                      },
                    ),
                  ],
                ),
                if (draft.isEnabled) ...[
                  SizedBox(height: context.space(2)),
                  const Divider(),
                  SizedBox(height: context.space(2)),
                  Text(
                    tr.tempoDeTelaDiario,
                    style: context.text.bodySmall,
                  ),
                  SizedBox(height: context.space(2)),
                  Wrap(
                    spacing: context.space(2),
                    runSpacing: context.space(2),
                    children: [
                      ChoiceChip(
                        label: Text(tr.bloqueioTotal),
                        selected: draft.isCompletelyBlocked,
                        onSelected: (sel) {
                          setState(() {
                            draft.isCompletelyBlocked = true;
                            draft.quotaMinutes = 0;
                          });
                        },
                      ),
                      ChoiceChip(
                        label: Text(tr.t15Min),
                        selected: !draft.isCompletelyBlocked && draft.quotaMinutes == 15,
                        onSelected: (sel) {
                          setState(() {
                            draft.isCompletelyBlocked = false;
                            draft.quotaMinutes = 15;
                          });
                        },
                      ),
                      ChoiceChip(
                        label: Text(tr.t30Min),
                        selected: !draft.isCompletelyBlocked && draft.quotaMinutes == 30,
                        onSelected: (sel) {
                          setState(() {
                            draft.isCompletelyBlocked = false;
                            draft.quotaMinutes = 30;
                          });
                        },
                      ),
                      ChoiceChip(
                        label: Text(tr.t1Hora),
                        selected: !draft.isCompletelyBlocked && draft.quotaMinutes == 60,
                        onSelected: (sel) {
                          setState(() {
                            draft.isCompletelyBlocked = false;
                            draft.quotaMinutes = 60;
                          });
                        },
                      ),
                      ChoiceChip(
                        label: Text(tr.t2Horas),
                        selected: !draft.isCompletelyBlocked && draft.quotaMinutes == 120,
                        onSelected: (sel) {
                          setState(() {
                            draft.isCompletelyBlocked = false;
                            draft.quotaMinutes = 120;
                          });
                        },
                      ),
                    ],
                  ),
                ],
              ],
            ),
          );
        }),

        SizedBox(height: context.space(2)),

        // Card de Diretrizes de Enforcement & Catraca
        ChronosCard(
          color: tokens.primary.withValues(alpha: 0.15),
          padding: EdgeInsets.all(context.space(4)),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Icon(Icons.shield_outlined, color: tokens.primary, size: 20),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Text(
                      tr.diretrizesDeEnforcementDoChronos,
                      style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                    ),
                  ),
                ],
              ),
              SizedBox(height: context.space(3)),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(tr.ativarTravaDaCatraca24hIniciais, style: context.text.bodyLarge),
                subtitle: Text(
                  tr.impedeAumentosDeTempoDeTela,
                  style: context.text.bodySmall,
                ),
                value: _enableRatchet24h,
                onChanged: (val) => setState(() => _enableRatchet24h = val),
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(tr.sequestroVisualDeFocoAlwaysOn, style: context.text.bodyLarge),
                subtitle: Text(
                  tr.maximizaETravaAJanelaDo,
                  style: context.text.bodySmall,
                ),
                value: _enableOverlay,
                onChanged: (val) => setState(() => _enableOverlay = val),
              ),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(tr.pausaAtivaDeMidiaPlayerctlMpris2, style: context.text.bodyLarge),
                subtitle: Text(
                  tr.interrompeAutomaticamenteVideosEMusicasEm,
                  style: context.text.bodySmall,
                ),
                value: _enableMediaPause,
                onChanged: (val) => setState(() => _enableMediaPause = val),
              ),
            ],
          ),
        ),

        SizedBox(height: context.space(6)),

        FilledButton(
          style: FilledButton.styleFrom(
            padding: EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
          ),
          onPressed: _finishSelfControlWithCustomization,
          child: Text(
            tr.salvarBloqueiosEIniciarChronos,
            textAlign: TextAlign.center,
            style: TextStyle(
              fontSize: context.text.titleMedium?.fontSize,
              fontWeight: FontWeight.bold,
            ),
          ),
        ),
      ],
    );
  }

  // STEP 2: Papel no Modo Parental (Pai vs Filho)
  Widget _buildStep2ParentalRoleSelection() {
    final tokens = context.tokens;
    return Column(
      key: const ValueKey('step_1_parental_role'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            IconButton(
              icon: const Icon(Icons.arrow_back),
              onPressed: () => setState(() => _currentStep = 0),
            ),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Text(
                tr.controleParental,
                style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold),
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(3)),
        Text(
          tr.qualEOPapelDesteComputador,
          style: context.text.bodyLarge?.copyWith(color: tokens.mutedText),
        ),
        SizedBox(height: context.space(6)),

        // Dispositivo Pai
        _SelectionCard(
          icon: Icons.admin_panel_settings_outlined,
          iconColor: tokens.warning,
          title: tr.dispositivoDoResponsavelPaiMae,
          subtitle: tr.esteComputadorTeraAutoridadeParaControlar,
          features: [
            tr.onbPaiDesc,
            tr.recebeSolicitacoesDeEmergenciaEAprovacoes,
            tr.conectaAoComputadorDoFilhoUsando,
          ],
          buttonText: tr.configurarComoDispositivoPai,
          buttonColor: tokens.warning,
          onPressed: () {
            setState(() {
              _deviceRole = 'PARENT';
              _currentStep = 2;
            });
          },
        ),

        SizedBox(height: context.space(5)),

        // Dispositivo Filho
        _SelectionCard(
          icon: Icons.child_care_outlined,
          iconColor: tokens.info,
          title: tr.dispositivoDoDependenteFilho,
          subtitle: tr.esteComputadorSeraMonitoradoEProtegido,
          features: [
            tr.onbDaemonDesc,
            tr.asAlteracoesDeTempoDeTela,
            tr.exibeQrCodeECodigoPin,
          ],
          buttonText: tr.configurarComoDispositivoFilho,
          buttonColor: tokens.info,
          onPressed: () {
            setState(() {
              _deviceRole = 'CHILD';
              _currentStep = 2;
            });
          },
        ),
      ],
    );
  }

  // STEP 3: Pareamento (QR Code ou Senha)
  Widget _buildStep3Pairing() {
    final tokens = context.tokens;
    final isChild = _deviceRole == 'CHILD';
    final pairCode = _initialState?.pairingCode ?? 'CHR-8492';
    final qrData = _initialState?.pairingPayloadQr ?? 'chronos://pair?code=$pairCode';
    final pairingStatusColor = _isPairedSuccess ? tokens.success : tokens.danger;

    return Column(
      key: const ValueKey('step_2_pairing'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            IconButton(
              icon: const Icon(Icons.arrow_back),
              onPressed: () => setState(() => _currentStep = 1),
            ),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Text(
                isChild ? tr.pareamentoDispositivoFilho : tr.pareamentoDispositivoDoResponsavel,
                style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold),
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(2)),
        Text(
          isChild
              ? tr.conecteEsteComputadorAoAplicativoDo
              : tr.escaneieOQrCodeOuInsira,
          style: context.text.bodyLarge?.copyWith(color: tokens.mutedText),
        ),
        SizedBox(height: context.space(6)),

        ChronosCard(
          padding: EdgeInsets.all(context.space(6)),
          child: DefaultTabController(
            length: 2,
            child: Builder(
              builder: (tabContext) {
                final tabController = DefaultTabController.of(tabContext);
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    TabBar(
                      tabs: [
                        Tab(icon: const Icon(Icons.qr_code_2), text: tr.viaQrCode),
                        Tab(icon: const Icon(Icons.password), text: tr.viaSenhaPin),
                      ],
                    ),
                    SizedBox(height: context.space(5)),
                    AnimatedBuilder(
                      animation: tabController,
                      builder: (context, _) {
                        if (tabController.index == 0) {
                          return isChild
                              ? _buildChildQrTab(qrData, pairCode)
                              : _buildParentQrTab();
                        }
                        return isChild
                            ? _buildChildPasswordTab(pairCode)
                            : _buildParentPasswordTab();
                      },
                    ),
                  ],
                );
              },
            ),
          ),
        ),

        SizedBox(height: context.space(6)),

        if (_pairingMessage.isNotEmpty)
          Container(
            padding: EdgeInsets.all(context.space(3)),
            margin: EdgeInsets.only(bottom: context.space(4)),
            decoration: BoxDecoration(
              color: pairingStatusColor.withValues(alpha: 0.15),
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: pairingStatusColor, width: tokens.borderWidth),
            ),
            child: Row(
              children: [
                Icon(
                  _isPairedSuccess ? Icons.check_circle : Icons.error_outline,
                  color: pairingStatusColor,
                ),
                SizedBox(width: context.space(3)),
                Expanded(child: Text(_pairingMessage, style: context.text.bodyMedium)),
              ],
            ),
          ),

        _buildMandatoryBrowserCard(),

        SizedBox(height: context.space(5)),

        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: tokens.accent,
            foregroundColor: context.onColor(tokens.accent),
            padding: EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
          ),
          onPressed: _finishParentalSetup,
          child: Text(
            isChild ? tr.concluirEIniciarProtecao : tr.concluirEAbrirPainelDoResponsavel,
            textAlign: TextAlign.center,
            style: TextStyle(
              fontSize: context.text.titleMedium?.fontSize,
              fontWeight: FontWeight.bold,
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildMandatoryBrowserCard() {
    final tokens = context.tokens;
    final browsers = _browserInstallResult?.browsers ?? const <DetectedBrowser>[];

    void showSnack(String msg, bool ok) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        context.feedbackSnackBar(msg, ok: ok),
      );
    }

    return ChronosCard(
      color: tokens.info.withValues(alpha: 0.15),
      padding: EdgeInsets.all(context.space(4)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              CircleAvatar(
                backgroundColor: tokens.info,
                radius: 20,
                child: Icon(Icons.extension, color: context.onColor(tokens.info), size: 22),
              ),
              SizedBox(width: context.space(3)),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tr.protecaoObrigatoriaEmTodosOsNavegadores,
                      style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                    ),
                    SizedBox(height: context.space(1) / 2),
                    Text(
                      tr.configuraTodosOsNavegadoresDoDispositivo,
                      style: context.text.bodySmall,
                    ),
                  ],
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(3)),
          BrowserSetupFlowStepper(
            hasPackages: _browserInstallResult?.success == true,
            guardStatus: _guardStatus,
            browsers: browsers,
          ),
          SizedBox(height: context.space(3)),
          FilledButton.icon(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.info,
              foregroundColor: context.onColor(tokens.info),
            ),
            icon: _scanningBrowsers
                ? SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(
                      strokeWidth: 2,
                      color: context.onColor(tokens.info),
                    ),
                  )
                : const Icon(Icons.security_update_good, size: 17),
            label: Text(
              _scanningBrowsers
                  ? tr.instalandoConfigurando
                  : tr.instalarAtualizarEmTodosOsNavegadores,
              style: TextStyle(
                fontSize: context.text.bodySmall?.fontSize,
                fontWeight: FontWeight.w600,
              ),
            ),
            onPressed: _scanningBrowsers
                ? null
                : () async {
                    setState(() => _scanningBrowsers = true);
                    try {
                      await runUnifiedBrowserSetupFlow(
                        context,
                        isAntiCheatActive: false,
                        onRefresh: _checkBrowsers,
                        onFeedback: showSnack,
                        onPolkitFallback: () async {
                          final launched = await ChronosGuardService.launchInstallerInTerminal();
                          showSnack(
                            launched
                                ? tr.terminalAbertoDigiteSuaSenhaSudo
                                : tr.executeManualmenteP0(ChronosGuardService.getInstallCliCommand()),
                            launched,
                          );
                        },
                      );
                    } finally {
                      if (mounted) setState(() => _scanningBrowsers = false);
                    }
                  },
          ),
          if (_browserInstallResult != null) ...[
            SizedBox(height: context.space(3)),
            Text(
              _browserInstallResult!.message,
              style: context.text.bodySmall?.copyWith(
                fontWeight: FontWeight.w600,
                color: _browserInstallResult!.success ? tokens.success : tokens.warning,
              ),
            ),
          ],
          if (browsers.isNotEmpty) ...[
            SizedBox(height: context.space(3)),
            BrowserStatusChipsWrap(
              browsers: browsers,
              onFeedback: showSnack,
              onRequestRelaunch: (browser) async {
                await showConfirmRelaunchBrowsersDialog(
                  context,
                  [browser],
                  onCompleted: _checkBrowsers,
                  onFeedback: showSnack,
                );
              },
            ),
          ],
          SizedBox(height: context.space(2)),
          ManualBrowserFallbackTile(
            browsers: browsers,
            onFeedback: showSnack,
            onShowGuardTerminal: () async {
              final launched = await ChronosGuardService.launchInstallerInTerminal();
              showSnack(
                launched
                    ? tr.terminalAbertoDigiteSuaSenhaSudo2
                    : tr.executeNoTerminalP0(ChronosGuardService.getInstallCliCommand()),
                launched,
              );
            },
          ),
        ],
      ),
    );
  }

  Widget _buildChildQrTab(String qrData, String pairCode) {
    final tokens = context.tokens;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final qrBg = isDark ? tokens.text : tokens.cardBg;
    final qrFg = isDark ? tokens.background : tokens.text;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Container(
          padding: EdgeInsets.all(context.space(3)),
          decoration: BoxDecoration(
            color: qrBg,
            borderRadius: BorderRadius.circular(tokens.radiusMd),
            border: Border.all(color: tokens.border, width: tokens.borderWidth),
          ),
          child: QrImageView(
            data: qrData,
            version: QrVersions.auto,
            size: 160,
            backgroundColor: qrBg,
            eyeStyle: QrEyeStyle(eyeShape: QrEyeShape.square, color: qrFg),
            dataModuleStyle: QrDataModuleStyle(dataModuleShape: QrDataModuleShape.square, color: qrFg),
          ),
        ),
        SizedBox(height: context.space(3)),
        Text(
          tr.aponteODispositivoDoResponsavelPara,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
      ],
    );
  }

  Widget _buildParentQrTab() {
    final tokens = context.tokens;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Icon(Icons.qr_code_scanner, size: 64, color: tokens.accent),
        SizedBox(height: context.space(3)),
        Text(
          tr.seEstiverUsandoAVersaoMobile,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(4)),
        TextField(
          controller: _codeInputController,
          decoration: InputDecoration(
            labelText: tr.ouColeAChaveUriDo,
            hintText: tr.chronosPairId,
            suffixIcon: IconButton(
              icon: const Icon(Icons.arrow_forward),
              onPressed: () => _tryPairCode(_codeInputController.text),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildChildPasswordTab(String pairCode) {
    final tokens = context.tokens;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Text(
          tr.codigoPinDePareamentoDesteDispositivo,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(3)),
        Container(
          padding: EdgeInsets.symmetric(
            horizontal: context.space(6),
            vertical: context.space(3),
          ),
          decoration: BoxDecoration(
            color: tokens.mutedBg,
            borderRadius: BorderRadius.circular(tokens.radiusSm),
            border: Border.all(
              color: tokens.accent.withValues(alpha: 0.5),
              width: tokens.borderWidth,
            ),
          ),
          child: Text(
            pairCode,
            style: context.text.headlineLarge?.copyWith(
              fontWeight: FontWeight.bold,
              letterSpacing: 4,
              color: tokens.accent,
              fontFamily: tokens.fontMono,
            ),
          ),
        ),
        SizedBox(height: context.space(4)),
        TextField(
          controller: _passwordController,
          obscureText: true,
          decoration: InputDecoration(
            labelText: tr.definirSenhaMestraDeDesbloqueioLocal,
            hintText: tr.digiteUmaSenhaParaAlterarTempo,
          ),
        ),
      ],
    );
  }

  Widget _buildParentPasswordTab() {
    final tokens = context.tokens;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        Text(
          tr.digiteOCodigoPinOuSenha,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(4)),
        TextField(
          controller: _codeInputController,
          textAlign: TextAlign.center,
          style: context.text.headlineSmall?.copyWith(
            letterSpacing: 3,
            fontFamily: tokens.fontMono,
          ),
          decoration: InputDecoration(
            hintText: tr.chrXxxxOuSenha,
          ),
        ),
        SizedBox(height: context.space(4)),
        FilledButton.icon(
          icon: const Icon(Icons.link),
          label: Text(
            tr.validarEParear,
            style: TextStyle(
              fontSize: context.text.labelLarge?.fontSize,
              fontWeight: FontWeight.w600,
            ),
          ),
          onPressed: () => _tryPairCode(_codeInputController.text),
        ),
      ],
    );
  }
}

class _SelectionCard extends StatelessWidget {
  final IconData icon;
  final Color iconColor;
  final String title;
  final String subtitle;
  final List<String> features;
  final String buttonText;
  final Color buttonColor;
  final VoidCallback onPressed;

  const _SelectionCard({
    required this.icon,
    required this.iconColor,
    required this.title,
    required this.subtitle,
    required this.features,
    required this.buttonText,
    required this.buttonColor,
    required this.onPressed,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final fg = buttonColor == tokens.primary ? tokens.onPrimary : context.onColor(buttonColor);
    return ChronosCard(
      padding: EdgeInsets.all(context.space(5)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(icon, color: iconColor, size: 30),
              SizedBox(width: context.space(3)),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                    ),
                    Text(
                      subtitle,
                      style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                    ),
                  ],
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(4)),
          const Divider(),
          SizedBox(height: context.space(3)),
          ...features.map(
            (f) => Padding(
              padding: EdgeInsets.only(bottom: context.space(2)),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Icon(Icons.check, size: 16, color: iconColor),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Text(
                      f,
                      style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                    ),
                  ),
                ],
              ),
            ),
          ),
          SizedBox(height: context.space(4)),
          SizedBox(
            width: double.infinity,
            child: FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: buttonColor,
                foregroundColor: fg,
                padding: EdgeInsets.symmetric(
                  horizontal: context.space(4),
                  vertical: context.space(3),
                ),
              ),
              onPressed: onPressed,
              child: Text(
                buttonText,
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontSize: context.text.labelLarge?.fontSize,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
