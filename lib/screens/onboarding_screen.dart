import 'dart:async';
import 'dart:io';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:qr_flutter/qr_flutter.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/chronos_card.dart';
import 'package:chronos_app/widgets/family_invite.dart';
import 'package:chronos_app/widgets/qr_scanner_dialog.dart';

class OnboardingScreen extends StatefulWidget {
  final VoidCallback onOnboardingCompleted;

  @visibleForTesting
  final bool? isAndroidOverride;

  @visibleForTesting
  final AndroidPlatformServices? androidPlatformOverride;

  const OnboardingScreen({
    super.key,
    required this.onOnboardingCompleted,
    this.isAndroidOverride,
    this.androidPlatformOverride,
  });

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

class _OnboardingScreenState extends State<OnboardingScreen>
    with WidgetsBindingObserver, SingleTickerProviderStateMixin {
  static const String _deviceOwnerAdbCommand =
      'adb shell dpm set-device-owner io.github.danielwu05.chronos/.ChronosDeviceAdminReceiver';

  // Steps: 0: Modo, 1: Papel Parental, 2: Pareamento, 3: Personalização de Bloqueio (Pessoal),
  //        4: Proteção Parental Android (Device Admin vs Device Owner), 5: Permissões Android
  int _currentStep = 0;
  String _deviceRole = 'NONE'; // 'NONE', 'PARENT' ou 'CHILD'
  bool _loading = true;

  // Android onboarding state
  Map<String, bool> _androidPermissions = const {};
  bool _isDeviceOwner = false;
  String _parentalProtectionType = 'DEVICE_ADMIN'; // 'DEVICE_ADMIN' ou 'DEVICE_OWNER'
  String _pendingAndroidMode = 'SELF_CONTROL'; // 'SELF_CONTROL' ou 'PARENTAL'
  int _androidPermIndex = 0;
  bool _loadingAndroidPerms = false;

  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;
  AndroidPlatformServices get _androidPlatform =>
      widget.androidPlatformOverride ?? AndroidPlatformServices();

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
  final TextEditingController _confirmPasswordController = TextEditingController();
  final TextEditingController _qrCodeController = TextEditingController();
  final TextEditingController _qrManualAddrController = TextEditingController();
  final TextEditingController _pinCodeController = TextEditingController();
  final TextEditingController _pinManualAddrController = TextEditingController();
  late final TabController _pairingTabController;
  PairingSessionDto? _childPairingSession;
  SyncStatusDto? _syncStatus;
  Timer? _pairingPollTimer;
  bool _pairingBusy = false;
  bool _isPairedSuccess = false;
  String _pairingMessage = '';

  @override
  void initState() {
    super.initState();
    _pairingTabController = TabController(length: 2, vsync: this);
    WidgetsBinding.instance.addObserver(this);
    _loadState();
    if (_isAndroid) {
      _refreshAndroidState();
    } else {
      _checkBrowsers();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && _isAndroid) {
      _refreshAndroidState();
    }
  }

  Future<void> _refreshAndroidState() async {
    if (!_isAndroid) return;
    if (mounted) setState(() => _loadingAndroidPerms = true);
    try {
      final results = await Future.wait<dynamic>([
        _androidPlatform.getPermissionsStatus(),
        _androidPlatform.isDeviceOwnerApp(),
      ]);
      final perms = results[0] as Map<String, bool>;
      final isOwner = (results[1] as bool) || (perms['deviceOwner'] ?? false);
      if (!mounted) return;
      setState(() {
        _androidPermissions = perms;
        _isDeviceOwner = isOwner;
        if (isOwner) {
          _parentalProtectionType = 'DEVICE_OWNER';
        }
        _loadingAndroidPerms = false;
      });
    } catch (_) {
      if (mounted) setState(() => _loadingAndroidPerms = false);
    }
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
    _pairingPollTimer?.cancel();
    _pairingTabController.dispose();
    WidgetsBinding.instance.removeObserver(this);
    _passwordController.dispose();
    _confirmPasswordController.dispose();
    _qrCodeController.dispose();
    _qrManualAddrController.dispose();
    _pinCodeController.dispose();
    _pinManualAddrController.dispose();
    super.dispose();
  }

  Future<void> _loadState() async {
    try {
      await getOnboardingState();
      if (mounted) {
        setState(() {
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _finishSelfControlWithCustomization() async {
    // 0. Instalação obrigatória da extensão e políticas em todos os navegadores do dispositivo (desktop)
    if (!_isAndroid) {
      await BrowserExtensionInstaller.installAll(forceMandatory: true);
    }

    // 1. Salva cada regra personalizada no SQLite
    final usedNamesLower = <String>{};
    for (final draft in _personalRules) {
      if (!draft.isEnabled) continue;
      final baseName = draft.displayName.trim().isEmpty
          ? draft.entityId
          : draft.displayName.trim();
      var uniqueName = baseName;
      var suffix = 2;
      while (usedNamesLower.contains(uniqueName.toLowerCase())) {
        uniqueName = '$baseName $suffix';
        suffix++;
      }
      usedNamesLower.add(uniqueName.toLowerCase());
      final quotaSec = draft.isCompletelyBlocked ? 0 : draft.quotaMinutes * 60;
      await saveRule(
        entityId: draft.entityId,
        displayName: uniqueName,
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
    if (res.success && _isAndroid) {
      await _androidPlatform.syncParentalDeviceOwnerPolicies(false);
    }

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
    if (!_isPairedSuccess) {
      setState(() {
        _pairingMessage = tr.pareamentoObrigatorioAviso;
      });
      return;
    }
    if (!_isAndroid && _deviceRole == 'CHILD') {
      await BrowserExtensionInstaller.installAll(forceMandatory: true);
    }
    // Keep the language shown during the setup.
    await setPrimaryLanguage(lang: kAppLanguages.firstWhere((l) => localeForCode(l.$1) == appLocale.value, orElse: () => kAppLanguages.first).$1);
    final res = await saveOnboardingChoice(
      appMode: 'PARENTAL',
      deviceRole: _deviceRole,
      pairingSecret: null,
    );
    if (res.success && _isAndroid) {
      try {
        await _androidPlatform.syncParentalDeviceOwnerPolicies(_deviceRole == 'CHILD');
      } catch (_) {}
    }
    if (res.success && Platform.isWindows) {
      try {
        await ensureWindowsSyncFirewall();
      } catch (_) {}
    }
    if (!mounted) return;
    if (res.success) {
      widget.onOnboardingCompleted();
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        context.feedbackSnackBar(res.message, ok: false),
      );
    }
  }

  void _enterPairingStep(String role) {
    _pairingPollTimer?.cancel();
    _pairingTabController.index = 0;
    setState(() {
      _deviceRole = role;
      _currentStep = 2;
      _isPairedSuccess = false;
      _pairingMessage = '';
      _pairingBusy = false;
      _childPairingSession = null;
    });
    _initPairingRole(role);
  }

  Future<void> _initPairingRole(String role) async {
    try {
      final status = await getSyncStatus();
      if (!mounted || _deviceRole != role || _currentStep != 2) return;
      final alreadyPairedForRole = status.pairedDevices.any(
        (d) => role == 'CHILD' ? d.role == 'PARENT' : d.role == 'CHILD',
      );
      setState(() {
        _syncStatus = status;
        if (alreadyPairedForRole) {
          final peer = status.pairedDevices.firstWhere(
            (d) => role == 'CHILD' ? d.role == 'PARENT' : d.role == 'CHILD',
          );
          _isPairedSuccess = true;
          _pairingMessage = tr.pareamentoConcluidoCom(
            peer.displayName.isNotEmpty ? peer.displayName : peer.deviceId,
          );
        }
      });

      if (role == 'CHILD') {
        if (_isAndroid) {
          unawaited(_publishAndroidInstalledAppsForSync());
        }
        final session = await startChildPairing();
        if (!mounted || _deviceRole != 'CHILD' || _currentStep != 2) return;
        setState(() {
          _childPairingSession = session;
          if (!session.active && (session.error?.isNotEmpty ?? false)) {
            _pairingMessage = session.error!;
          }
        });
      } else {
        await stopChildPairing();
      }
    } catch (_) {}

    if (!mounted || _currentStep != 2) return;
    _pairingPollTimer?.cancel();
    _pairingPollTimer = Timer.periodic(const Duration(milliseconds: 1200), (_) {
      _pollSyncStatus();
    });
  }

  Future<void> _pollSyncStatus() async {
    if (!mounted || _currentStep != 2) return;
    try {
      final status = await getSyncStatus();
      if (!mounted || _currentStep != 2) return;
      final matched = status.pairedDevices.where(
        (d) => _deviceRole == 'CHILD' ? d.role == 'PARENT' : d.role == 'CHILD',
      );
      setState(() {
        _syncStatus = status;
        if (matched.isNotEmpty && !_isPairedSuccess) {
          final peer = matched.first;
          _isPairedSuccess = true;
          _pairingMessage = tr.pareamentoConcluidoCom(
            peer.displayName.isNotEmpty ? peer.displayName : peer.deviceId,
          );
        }
      });
    } catch (_) {}
  }

  Future<void> _regenerateChildCode() async {
    setState(() => _pairingBusy = true);
    try {
      final session = await regenerateChildPairing();
      if (!mounted) return;
      setState(() {
        _childPairingSession = session;
        _pairingBusy = false;
        if (session.error != null && session.error!.isNotEmpty) {
          _pairingMessage = session.error!;
        }
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _pairingBusy = false;
        _pairingMessage = e.toString();
      });
    }
  }

  Future<void> _publishAndroidInstalledAppsForSync() async {
    try {
      final apps = await _androidPlatform.getInstalledApps(includeIcons: false);
      if (apps.isEmpty) return;
      await publishLocalInstalledApps(
        apps: [
          for (final a in apps)
            SyncInstalledAppInput(
              id: a.packageName,
              name: a.name,
              exec: a.packageName,
            ),
        ],
      );
    } catch (_) {}
  }

  Future<void> _openQrScanner() async {
    final scanned = await QrScannerDialog.show(context);
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    _qrCodeController.text = scanned.trim();
    await _tryPairParent(
      scanned.trim(),
      manualAddress: _qrManualAddrController.text,
    );
  }

  Future<void> _tryPairParent(String qrOrCode, {String manualAddress = ''}) async {
    final cleanCode = qrOrCode.trim();
    if (cleanCode.isEmpty) return;

    final pass = _passwordController.text.trim();
    final confirm = _confirmPasswordController.text.trim();
    if (pass.length < 4) {
      setState(() {
        _isPairedSuccess = false;
        _pairingMessage = tr.senhaResponsavelCurta;
      });
      return;
    }
    if (pass != confirm) {
      setState(() {
        _isPairedSuccess = false;
        _pairingMessage = tr.senhasNaoConferem;
      });
      return;
    }

    setState(() {
      _pairingBusy = true;
      _pairingMessage = '';
    });
    try {
      final manual = manualAddress.trim();
      final res = await pairWithChild(
        qrOrCode: cleanCode,
        manualAddress: manual.isNotEmpty ? manual : null,
        guardianPassword: pass,
      );
      if (!mounted) return;
      setState(() {
        _pairingBusy = false;
        _isPairedSuccess = res.success;
        _pairingMessage = res.message;
      });
      if (res.success) {
        await _pollSyncStatus();
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _pairingBusy = false;
        _isPairedSuccess = false;
        _pairingMessage = e.toString();
      });
    }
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
      case 4:
        return _buildStepAndroidParentalProtection();
      case 5:
        return _buildStepAndroidPermission();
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

        // Card Obrigatório: Varredura e Instalação em Todos os Navegadores do Dispositivo (apenas desktop)
        if (!_isAndroid) ...[
          _buildMandatoryBrowserCard(),
          SizedBox(height: context.space(5)),
        ],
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
          onPressed: _isAndroid
              ? () {
                  setState(() {
                    _pendingAndroidMode = 'SELF_CONTROL';
                    _androidPermIndex = 0;
                    _currentStep = 5;
                  });
                  _refreshAndroidState();
                }
              : _finishSelfControlWithCustomization,
          child: Text(
            _isAndroid
                ? tr.androidContinuarParaPermissoes
                : tr.salvarBloqueiosEIniciarChronos,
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
          onPressed: () => _enterPairingStep('PARENT'),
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
          onPressed: () => _enterPairingStep('CHILD'),
        ),
      ],
    );
  }

  // STEP 3: Pareamento (QR Code ou Código + Endereço)
  Widget _buildStep3Pairing() {
    final tokens = context.tokens;
    final isChild = _deviceRole == 'CHILD';
    final session = _childPairingSession;
    final pairCode = session?.formattedPin ?? '';
    final qrData = session?.qrPayload ?? '';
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
              onPressed: () {
                _pairingPollTimer?.cancel();
                setState(() {
                  _currentStep = 1;
                  _isPairedSuccess = false;
                  _pairingMessage = '';
                });
              },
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
        SizedBox(height: context.space(5)),

        if (!isChild) ...[
          ChronosCard(
            padding: EdgeInsets.all(context.space(4)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  tr.definirSenhaResponsavelTitulo,
                  style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                ),
                SizedBox(height: context.space(3)),
                TextField(
                  key: const Key('parent_guardian_password_field'),
                  controller: _passwordController,
                  obscureText: true,
                  decoration: InputDecoration(
                    labelText: tr.definirSenhaResponsavelTitulo,
                    hintText: tr.definirSenhaResponsavelHint,
                  ),
                ),
                SizedBox(height: context.space(3)),
                TextField(
                  key: const Key('parent_guardian_confirm_field'),
                  controller: _confirmPasswordController,
                  obscureText: true,
                  decoration: InputDecoration(
                    labelText: tr.confirmarSenhaResponsavelHint,
                  ),
                ),
              ],
            ),
          ),
          SizedBox(height: context.space(4)),
        ],

        ChronosCard(
          padding: EdgeInsets.all(context.space(5)),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TabBar(
                controller: _pairingTabController,
                tabs: [
                  Tab(icon: const Icon(Icons.qr_code_2), text: tr.viaQrCode),
                  Tab(icon: const Icon(Icons.password), text: tr.viaSenhaPin),
                ],
              ),
              SizedBox(height: context.space(5)),
              AnimatedBuilder(
                animation: _pairingTabController,
                builder: (context, _) {
                  if (_pairingTabController.index == 0) {
                    return isChild
                        ? _buildChildQrTab(qrData, pairCode, session)
                        : _buildParentQrTab();
                  }
                  return isChild
                      ? _buildChildPasswordTab(pairCode, session)
                      : _buildParentPasswordTab();
                },
              ),
            ],
          ),
        ),

        SizedBox(height: context.space(3)),
        // MULTI M3-4: entrar pela nuvem do responsável, sem estar na mesma rede.
        if (isChild && !_isPairedSuccess) ...[
          OutlinedButton.icon(
            key: const Key('onboarding_accept_invite_btn'),
            icon: const Icon(Icons.link),
            label: Text(tr.tenhoUmConvite),
            onPressed: () async {
              final joined = await FamilyAcceptInviteDialog.show(context, isAndroid: _isAndroid);
              if (joined == true) await _pollSyncStatus();
            },
          ),
          SizedBox(height: context.space(3)),
        ],
        SizedBox(height: context.space(2)),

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
          )
        else if (!_isPairedSuccess)
          Container(
            padding: EdgeInsets.all(context.space(3)),
            margin: EdgeInsets.only(bottom: context.space(4)),
            decoration: BoxDecoration(
              color: tokens.warning.withValues(alpha: 0.12),
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: tokens.warning, width: tokens.borderWidth),
            ),
            child: Row(
              children: [
                Icon(Icons.info_outline, color: tokens.warning),
                SizedBox(width: context.space(3)),
                Expanded(
                  child: Text(
                    isChild ? tr.aguardandoConexaoDoResponsavel : tr.pareamentoObrigatorioAviso,
                    style: context.text.bodySmall,
                  ),
                ),
              ],
            ),
          ),

        if (!_isAndroid && isChild) ...[
          _buildMandatoryBrowserCard(),
          SizedBox(height: context.space(5)),
        ],

        FilledButton(
          key: const Key('parental_pairing_finish_btn'),
          style: FilledButton.styleFrom(
            backgroundColor: tokens.accent,
            foregroundColor: context.onColor(tokens.accent),
            padding: EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
          ),
          onPressed: !_isPairedSuccess
              ? null
              : ((_isAndroid && isChild)
                  ? () {
                      _pairingPollTimer?.cancel();
                      setState(() {
                        _pendingAndroidMode = 'PARENTAL';
                        _currentStep = 4;
                      });
                      _refreshAndroidState();
                    }
                  : _finishParentalSetup),
          child: Text(
            (_isAndroid && isChild)
                ? tr.androidContinuar
                : (isChild ? tr.concluirEIniciarProtecao : tr.concluirEAbrirPainelDoResponsavel),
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
              guardStatus: _guardStatus,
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
            guardStatus: _guardStatus,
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

  Widget _buildChildQrTab(String qrData, String pairCode, PairingSessionDto? session) {
    final tokens = context.tokens;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final qrBg = isDark ? tokens.text : tokens.cardBg;
    final qrFg = isDark ? tokens.background : tokens.text;
    final addrs = session?.addresses ?? _syncStatus?.localAddresses ?? const <String>[];
    final expSecs = session == null
        ? 0
        : (session.expiresAtUtc.toInt() - (DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000)).clamp(0, 600);
    final expMins = ((expSecs + 59) ~/ 60).clamp(1, 10);

    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        if (qrData.isEmpty)
          const Padding(
            padding: EdgeInsets.all(24),
            child: CircularProgressIndicator(),
          )
        else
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
              size: 180,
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
        if (session != null && session.active) ...[
          SizedBox(height: context.space(2)),
          Text(
            tr.codigoExpiraEm(expMins),
            style: context.text.labelMedium?.copyWith(color: tokens.mutedText),
          ),
        ],
        if (addrs.isNotEmpty) ...[
          SizedBox(height: context.space(3)),
          Text(
            '${tr.enderecosLocaisDisponiveis}: ${addrs.join(', ')}',
            style: context.text.labelSmall?.copyWith(
              color: tokens.mutedText,
              fontFamily: tokens.fontMono,
            ),
            textAlign: TextAlign.center,
          ),
        ],
        if (qrData.isNotEmpty) ...[
          SizedBox(height: context.space(3)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            alignment: WrapAlignment.center,
            children: [
              OutlinedButton.icon(
                key: const Key('child_copy_qr_uri_btn'),
                icon: const Icon(Icons.copy, size: 16),
                label: Text(tr.copiarComando),
                onPressed: () async {
                  await Clipboard.setData(ClipboardData(text: qrData));
                },
              ),
              OutlinedButton.icon(
                key: const Key('child_regenerate_pairing_btn'),
                icon: const Icon(Icons.refresh, size: 16),
                label: Text(tr.gerarNovoCodigoPareamento),
                onPressed: _pairingBusy ? null : _regenerateChildCode,
              ),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildParentQrTab() {
    final tokens = context.tokens;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Center(child: Icon(Icons.qr_code_scanner, size: 56, color: tokens.accent)),
        SizedBox(height: context.space(3)),
        if (_isAndroid) ...[
          FilledButton.icon(
            key: const Key('parent_scan_qr_camera_btn'),
            icon: const Icon(Icons.camera_alt_outlined),
            label: Text(tr.escanearQrComCamera),
            onPressed: _pairingBusy ? null : _openQrScanner,
          ),
          SizedBox(height: context.space(3)),
        ] else ...[
          Text(
            tr.seEstiverUsandoAVersaoMobile,
            style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
            textAlign: TextAlign.center,
          ),
          SizedBox(height: context.space(3)),
        ],
        TextField(
          key: const Key('parent_qr_uri_field'),
          controller: _qrCodeController,
          decoration: InputDecoration(
            labelText: tr.ouColeAChaveUriDo,
            hintText: tr.chronosPairId,
          ),
        ),
        SizedBox(height: context.space(3)),
        TextField(
          key: const Key('parent_qr_manual_addr_field'),
          controller: _qrManualAddrController,
          decoration: InputDecoration(
            labelText: tr.enderecoManualLabel,
            hintText: tr.enderecoManualHint,
          ),
        ),
        SizedBox(height: context.space(4)),
        FilledButton.icon(
          key: const Key('parent_pair_qr_submit_btn'),
          icon: _pairingBusy
              ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
              : const Icon(Icons.link),
          label: Text(tr.validarEParear),
          onPressed: _pairingBusy
              ? null
              : () => _tryPairParent(
                    _qrCodeController.text,
                    manualAddress: _qrManualAddrController.text,
                  ),
        ),
      ],
    );
  }

  Widget _buildChildPasswordTab(String pairCode, PairingSessionDto? session) {
    final tokens = context.tokens;
    final words = session?.wordCode ?? '';
    final addrs = session?.addresses ?? _syncStatus?.localAddresses ?? const <String>[];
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
          child: SelectableText(
            pairCode.isNotEmpty ? pairCode : '...',
            style: context.text.headlineLarge?.copyWith(
              fontWeight: FontWeight.bold,
              letterSpacing: 4,
              color: tokens.accent,
              fontFamily: tokens.fontMono,
            ),
          ),
        ),
        if (words.isNotEmpty) ...[
          SizedBox(height: context.space(3)),
          Text(
            tr.codigoSeisPalavrasLabel,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(1)),
          SelectableText(
            words,
            style: context.text.titleSmall?.copyWith(
              fontFamily: tokens.fontMono,
              fontWeight: FontWeight.w600,
            ),
            textAlign: TextAlign.center,
          ),
        ],
        if (addrs.isNotEmpty) ...[
          SizedBox(height: context.space(3)),
          Text(
            tr.enderecosLocaisDisponiveis,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(1)),
          SelectableText(
            addrs.join('\n'),
            style: context.text.bodySmall?.copyWith(fontFamily: tokens.fontMono),
            textAlign: TextAlign.center,
          ),
        ],
        SizedBox(height: context.space(4)),
        OutlinedButton.icon(
          icon: const Icon(Icons.refresh, size: 16),
          label: Text(tr.gerarNovoCodigoPareamento),
          onPressed: _pairingBusy ? null : _regenerateChildCode,
        ),
      ],
    );
  }

  Widget _buildParentPasswordTab() {
    final tokens = context.tokens;
    final discovered = (_syncStatus?.discoveredPeers ?? const <DiscoveredPeerDto>[])
        .where((p) => p.addresses.isNotEmpty)
        .toList();
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          tr.digiteOCodigoPinOuSenha,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          textAlign: TextAlign.center,
        ),
        SizedBox(height: context.space(4)),
        TextField(
          key: const Key('parent_pin_input_field'),
          controller: _pinCodeController,
          textAlign: TextAlign.center,
          style: context.text.titleLarge?.copyWith(
            letterSpacing: 2,
            fontFamily: tokens.fontMono,
          ),
          decoration: InputDecoration(
            hintText: '1234-5678 / 6 palavras',
          ),
        ),
        SizedBox(height: context.space(3)),
        TextField(
          key: const Key('parent_pin_manual_addr_field'),
          controller: _pinManualAddrController,
          decoration: InputDecoration(
            labelText: tr.enderecoManualLabel,
            hintText: tr.enderecoManualHint,
          ),
        ),
        if (discovered.isNotEmpty) ...[
          SizedBox(height: context.space(3)),
          Text(
            tr.dispositivosNaRedeLocal,
            style: context.text.labelMedium?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(1)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              for (final peer in discovered)
                ActionChip(
                  avatar: const Icon(Icons.devices, size: 16),
                  label: Text('${peer.displayName} (${peer.addresses.first})'),
                  onPressed: () {
                    setState(() {
                      _pinManualAddrController.text = peer.addresses.first;
                    });
                  },
                ),
            ],
          ),
        ],
        SizedBox(height: context.space(4)),
        FilledButton.icon(
          key: const Key('parent_pair_pin_submit_btn'),
          icon: _pairingBusy
              ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
              : const Icon(Icons.link),
          label: Text(
            tr.validarEParear,
            style: TextStyle(
              fontSize: context.text.labelLarge?.fontSize,
              fontWeight: FontWeight.w600,
            ),
          ),
          onPressed: _pairingBusy
              ? null
              : () => _tryPairParent(
                    _pinCodeController.text,
                    manualAddress: _pinManualAddrController.text,
                  ),
        ),
      ],
    );
  }

  Widget _buildStepAndroidParentalProtection() {
    final tokens = context.tokens;
    final isOwnerSelected = _parentalProtectionType == 'DEVICE_OWNER';

    return Column(
      key: const ValueKey('step_4_android_parental_protection'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            IconButton(
              icon: const Icon(Icons.arrow_back),
              onPressed: () => setState(() => _currentStep = 2),
            ),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    tr.androidParentalProtecaoTitulo,
                    style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold),
                  ),
                  Text(
                    tr.androidParentalProtecaoDesc,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                ],
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(4)),
        Container(
          padding: EdgeInsets.all(context.space(3)),
          decoration: BoxDecoration(
            color: (_isDeviceOwner ? tokens.success : tokens.info).withValues(alpha: 0.14),
            borderRadius: BorderRadius.circular(tokens.radiusSm),
            border: Border.all(
              color: _isDeviceOwner ? tokens.success : tokens.info,
              width: tokens.borderWidth,
            ),
          ),
          child: Row(
            children: [
              Icon(
                _isDeviceOwner ? Icons.verified_user : Icons.shield_outlined,
                color: _isDeviceOwner ? tokens.success : tokens.info,
              ),
              SizedBox(width: context.space(3)),
              Expanded(
                child: Text(
                  _isDeviceOwner
                      ? tr.androidDeviceOwnerAtivoBadge
                      : tr.androidDeviceOwnerInativoBadge,
                  style: context.text.bodyMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                    color: tokens.text,
                  ),
                ),
              ),
            ],
          ),
        ),
        SizedBox(height: context.space(4)),
        _buildParentalProtectionOption(
          key: const Key('parental_option_device_admin'),
          selected: !isOwnerSelected,
          icon: Icons.admin_panel_settings_outlined,
          accentColor: tokens.primary,
          title: tr.androidDeviceAdminOpcaoTitulo,
          description: tr.androidDeviceAdminOpcaoDesc,
          onTap: () => setState(() => _parentalProtectionType = 'DEVICE_ADMIN'),
        ),
        SizedBox(height: context.space(3)),
        _buildParentalProtectionOption(
          key: const Key('parental_option_device_owner'),
          selected: isOwnerSelected,
          icon: Icons.security,
          accentColor: tokens.accent,
          title: tr.androidDeviceOwnerOpcaoTitulo,
          description: tr.androidDeviceOwnerOpcaoDesc,
          onTap: () => setState(() => _parentalProtectionType = 'DEVICE_OWNER'),
        ),
        if (isOwnerSelected && !_isDeviceOwner) ...[
          SizedBox(height: context.space(4)),
          ChronosCard(
            color: tokens.mutedBg,
            padding: EdgeInsets.all(context.space(4)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  tr.androidDeviceOwnerGuiaTitulo,
                  style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                ),
                SizedBox(height: context.space(2)),
                Text(tr.androidDeviceOwnerPasso1, style: context.text.bodySmall),
                SizedBox(height: context.space(1)),
                Text(tr.androidDeviceOwnerPasso2, style: context.text.bodySmall),
                SizedBox(height: context.space(1)),
                Text(tr.androidDeviceOwnerPasso3, style: context.text.bodySmall),
                SizedBox(height: context.space(2)),
                Container(
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(3),
                    vertical: context.space(2),
                  ),
                  decoration: BoxDecoration(
                    color: tokens.cardBg,
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.border, width: tokens.borderWidth),
                  ),
                  child: Row(
                    children: [
                      Expanded(
                        child: SelectableText(
                          _deviceOwnerAdbCommand,
                          style: context.text.labelSmall?.copyWith(
                            fontFamily: tokens.fontMono,
                            color: tokens.text,
                          ),
                        ),
                      ),
                      A11ySafeTooltip(
                        message: tr.copiarComando,
                        child: IconButton(
                          key: const Key('copy_device_owner_adb_btn'),
                          icon: Icon(Icons.copy, size: 18, color: tokens.primary),
                          onPressed: () async {
                          await _androidPlatform.copyToClipboard(_deviceOwnerAdbCommand);
                          await Clipboard.setData(const ClipboardData(text: _deviceOwnerAdbCommand));
                          if (!mounted) return;
                          ScaffoldMessenger.of(context).showSnackBar(
                            context.feedbackSnackBar(tr.androidComandoAdbCopiado, ok: true),
                          );
                        },
                      ),
                      ),
                    ],
                  ),
                ),
                SizedBox(height: context.space(2)),
                Text(tr.androidDeviceOwnerPasso4, style: context.text.bodySmall),
                SizedBox(height: context.space(3)),
                OutlinedButton.icon(
                  key: const Key('verify_device_owner_btn'),
                  icon: _loadingAndroidPerms
                      ? const SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.refresh, size: 18),
                  label: Text(tr.androidPermVerificarNovamente),
                  onPressed: _loadingAndroidPerms ? null : _refreshAndroidState,
                ),
              ],
            ),
          ),
        ],
        SizedBox(height: context.space(6)),
        FilledButton(
          key: const Key('parental_protection_continue_btn'),
          style: FilledButton.styleFrom(
            backgroundColor: tokens.accent,
            foregroundColor: context.onColor(tokens.accent),
            padding: EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
          ),
          onPressed: () {
            setState(() {
              _pendingAndroidMode = 'PARENTAL';
              _androidPermIndex = 0;
              _currentStep = 5;
            });
            _refreshAndroidState();
          },
          child: Text(
            tr.androidContinuarParaPermissoes,
            textAlign: TextAlign.center,
            style: context.text.titleMedium?.copyWith(
              fontWeight: FontWeight.bold,
              color: context.onColor(tokens.accent),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildParentalProtectionOption({
    required Key key,
    required bool selected,
    required IconData icon,
    required Color accentColor,
    required String title,
    required String description,
    required VoidCallback onTap,
  }) {
    final tokens = context.tokens;
    return InkWell(
      key: key,
      borderRadius: BorderRadius.circular(tokens.radiusMd),
      onTap: onTap,
      child: ChronosCard(
        color: selected ? accentColor.withValues(alpha: 0.12) : tokens.cardBg,
        padding: EdgeInsets.all(context.space(4)),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Icon(
              selected ? Icons.radio_button_checked : Icons.radio_button_unchecked,
              color: selected ? accentColor : tokens.mutedText,
            ),
            SizedBox(width: context.space(3)),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Icon(icon, size: 18, color: accentColor),
                      SizedBox(width: context.space(2)),
                      Expanded(
                        child: Text(
                          title,
                          style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                        ),
                      ),
                    ],
                  ),
                  SizedBox(height: context.space(1)),
                  Text(
                    description,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildStepAndroidPermission() {
    final tokens = context.tokens;
    final steps = [
      (
        statusKey: 'accessibility',
        openKey: 'accessibility',
        icon: Icons.accessibility_new,
        title: tr.androidPermAcessibilidadeTitulo,
        description: tr.androidPermAcessibilidadeDesc,
        isAccessibility: true,
      ),
      (
        statusKey: 'usageStats',
        openKey: 'usageStats',
        icon: Icons.query_stats,
        title: tr.androidPermUsoTitulo,
        description: tr.androidPermUsoDesc,
        isAccessibility: false,
      ),
      (
        statusKey: 'notifications',
        openKey: 'notifications',
        icon: Icons.notifications_active_outlined,
        title: tr.androidPermNotifTitulo,
        description: tr.androidPermNotifDesc,
        isAccessibility: false,
      ),
      (
        statusKey: 'batteryOptimizationIgnored',
        openKey: 'batteryOptimization',
        icon: Icons.battery_saver_outlined,
        title: tr.androidPermBateriaTitulo,
        description: tr.androidPermBateriaDesc,
        isAccessibility: false,
      ),
      (
        statusKey: 'vpn',
        openKey: 'vpn',
        icon: Icons.vpn_lock_outlined,
        title: tr.androidPermVpnTitulo,
        description: tr.androidPermVpnDesc,
        isAccessibility: false,
      ),
      (
        statusKey: 'deviceAdmin',
        openKey: 'deviceAdmin',
        icon: Icons.admin_panel_settings_outlined,
        title: tr.androidPermDeviceAdminTitulo,
        description: tr.androidPermDeviceAdminDesc,
        isAccessibility: false,
      ),
    ];

    final idx = _androidPermIndex.clamp(0, steps.length - 1);
    final step = steps[idx];
    final accessibilityGranted = _androidPermissions['accessibility'] ?? false;
    final granted = step.statusKey == 'deviceAdmin'
        ? ((_androidPermissions['deviceAdmin'] ?? false) ||
            _isDeviceOwner ||
            (_androidPermissions['deviceOwner'] ?? false))
        : (_androidPermissions[step.statusKey] ?? false);
    final statusColor = granted ? tokens.success : tokens.warning;
    final isLast = idx == steps.length - 1;

    return Column(
      key: ValueKey('step_5_android_perm_${step.statusKey}'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            IconButton(
              key: const Key('android_perm_back_btn'),
              icon: const Icon(Icons.arrow_back),
              onPressed: () {
                if (idx > 0) {
                  setState(() => _androidPermIndex = idx - 1);
                } else {
                  setState(() => _currentStep = _pendingAndroidMode == 'PARENTAL' ? 4 : 3);
                }
              },
            ),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    tr.androidPermissoesTitulo,
                    style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold),
                  ),
                  Text(
                    tr.androidPermissoesProgresso(idx + 1, steps.length),
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                ],
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(3)),
        LinearProgressIndicator(value: (idx + 1) / steps.length),
        SizedBox(height: context.space(5)),
        ChronosCard(
          padding: EdgeInsets.all(context.space(5)),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  CircleAvatar(
                    backgroundColor: statusColor.withValues(alpha: 0.16),
                    child: Icon(step.icon, color: statusColor),
                  ),
                  SizedBox(width: context.space(3)),
                  Expanded(
                    child: Text(
                      step.title,
                      style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                    ),
                  ),
                  Container(
                    key: Key('perm_status_${step.statusKey}'),
                    padding: EdgeInsets.symmetric(
                      horizontal: context.space(3),
                      vertical: context.space(1),
                    ),
                    decoration: BoxDecoration(
                      color: statusColor.withValues(alpha: 0.16),
                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                      border: Border.all(color: statusColor, width: tokens.borderWidth),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(
                          granted ? Icons.check_circle : Icons.error_outline,
                          size: 16,
                          color: statusColor,
                        ),
                        SizedBox(width: context.space(1)),
                        Text(
                          granted ? tr.androidPermStatusFeito : tr.androidPermStatusFalta,
                          style: context.text.labelMedium?.copyWith(
                            fontWeight: FontWeight.bold,
                            color: statusColor,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              SizedBox(height: context.space(4)),
              Text(
                step.description,
                style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
              ),
              if (step.isAccessibility && !granted) ...[
                SizedBox(height: context.space(4)),
                Container(
                  key: const Key('accessibility_only_usage_warning'),
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.warning.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.warning, width: tokens.borderWidth),
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Icon(Icons.warning_amber_rounded, color: tokens.warning, size: 20),
                      SizedBox(width: context.space(2)),
                      Expanded(
                        child: Text(
                          tr.androidPermSemAcessibilidadeAviso,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.text,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
              SizedBox(height: context.space(5)),
              Wrap(
                spacing: context.space(3),
                runSpacing: context.space(2),
                children: [
                  FilledButton.icon(
                    key: Key('open_perm_${step.openKey}_btn'),
                    icon: const Icon(Icons.open_in_new, size: 18),
                    label: Text(tr.androidPermAbrirConfig),
                    onPressed: () async {
                      await _androidPlatform.openPermissionScreen(step.openKey);
                      await _refreshAndroidState();
                    },
                  ),
                  OutlinedButton.icon(
                    key: Key('refresh_perm_${step.statusKey}_btn'),
                    icon: _loadingAndroidPerms
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.refresh, size: 18),
                    label: Text(tr.androidPermVerificarNovamente),
                    onPressed: _loadingAndroidPerms ? null : _refreshAndroidState,
                  ),
                ],
              ),
            ],
          ),
        ),
        if (isLast && !accessibilityGranted) ...[
          SizedBox(height: context.space(4)),
          Container(
            padding: EdgeInsets.all(context.space(3)),
            decoration: BoxDecoration(
              color: tokens.warning.withValues(alpha: 0.14),
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: tokens.warning, width: tokens.borderWidth),
            ),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(Icons.info_outline, color: tokens.warning, size: 18),
                SizedBox(width: context.space(2)),
                Expanded(
                  child: Text(
                    tr.androidPermSemAcessibilidadeAviso,
                    style: context.text.bodySmall,
                  ),
                ),
              ],
            ),
          ),
        ],
        SizedBox(height: context.space(6)),
        FilledButton(
          key: const Key('android_perm_next_btn'),
          style: FilledButton.styleFrom(
            padding: EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
          ),
          onPressed: isLast
              ? (_pendingAndroidMode == 'PARENTAL'
                  ? _finishParentalSetup
                  : _finishSelfControlWithCustomization)
              : () {
                  setState(() => _androidPermIndex = idx + 1);
                  _refreshAndroidState();
                },
          child: Text(
            isLast ? tr.androidPermConcluir : tr.androidPermPularPorEnquanto,
            textAlign: TextAlign.center,
            style: context.text.titleMedium?.copyWith(
              fontWeight: FontWeight.bold,
              color: tokens.onPrimary,
            ),
          ),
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
