import 'package:chronos_app/services/app_locale.dart';

import 'dart:async';
import 'dart:io';

import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';

import 'chronos_wheel_picker.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';

import 'package:flutter/services.dart';

import '../src/rust/api/simple.dart';
import '../platform/android_platform_services.dart';
import '../platform/windows_logoff_countdown.dart';
import '../platform/windows_platform_services.dart';
import '../services/browser_extension_installer.dart';
import '../services/app_profile.dart';
import '../services/chronos_guard_service.dart';
import '../services/web_block_server.dart';

/// Notifies active UI listeners (e.g. GeneralSettingsView inside IndexedStack)
/// whenever Anti-Burla activation/deactivation changes anywhere in the app.
final ValueNotifier<int> antiCheatStateRevision = ValueNotifier<int>(0);

void notifyAntiCheatStateChanged() {
  antiCheatStateRevision.value++;
  WebBlockServer.nudgeObservers();
}

class AntiCheatDialog extends StatefulWidget {
  final VoidCallback onStateChanged;

  @visibleForTesting
  final Future<AntiCheatStateDto> Function()? getAntiCheatStateOverride;
  @visibleForTesting
  final Future<OnboardingStateDto> Function()? getOnboardingStateOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({required String mode, int? nukeSeconds})?
      enableAntiCheatOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({required String verificationToken})?
      disableAntiCheatOverride;
  @visibleForTesting
  final Future<bool> Function()? antiCheatRequiresGuardianOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({required String password})? disableAntiCheatWithGuardianOverride;
  @visibleForTesting
  final Future<void> Function({required bool isAntiCheatActive})?
      installExtensionsOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({required String mode, int? untilUtc})?
      applyAdminContractOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({required String authorization})?
      releaseAdminContractOverride;
  @visibleForTesting
  final bool? contractGuardAvailableOverride;
  @visibleForTesting
  final Future<String?> Function(bool blocked)? applyGuestModeBlockOverride;
  @visibleForTesting
  final bool? isWindowsOverride;
  @visibleForTesting
  final WindowsPlatformServices? windowsServicesOverride;
  @visibleForTesting
  final Future<({bool active, bool expired, String mode, int untilUtc, int remainingSeconds})>
      Function()? contractStatusOverride;
  @visibleForTesting
  final Future<AdminContractApplyResult> Function({
    required String mode,
    int? untilUtc,
    String? guardianToken,
  })? applyWindowsAdminContractOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function({
    required String authorization,
    String? guardianToken,
  })? releaseWindowsAdminContractOverride;
  @visibleForTesting
  final bool? isAndroidOverride;
  @visibleForTesting
  final Future<bool> Function()? isAndroidDeviceAdminActiveOverride;
  @visibleForTesting
  final Future<bool> Function()? requestAndroidDeviceAdminOverride;
  @visibleForTesting
  final Future<bool> Function()? deactivateAndroidDeviceAdminOverride;
  @visibleForTesting
  final DateTime Function()? challengeClockOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function()? debugDisableAntiCheatOverride;

  const AntiCheatDialog({
    super.key,
    required this.onStateChanged,
    this.getAntiCheatStateOverride,
    this.getOnboardingStateOverride,
    this.enableAntiCheatOverride,
    this.disableAntiCheatOverride,
    this.antiCheatRequiresGuardianOverride,
    this.disableAntiCheatWithGuardianOverride,
    this.installExtensionsOverride,
    this.applyAdminContractOverride,
    this.releaseAdminContractOverride,
    this.contractGuardAvailableOverride,
    this.applyGuestModeBlockOverride,
    this.isWindowsOverride,
    this.windowsServicesOverride,
    this.contractStatusOverride,
    this.applyWindowsAdminContractOverride,
    this.releaseWindowsAdminContractOverride,
    this.isAndroidOverride,
    this.isAndroidDeviceAdminActiveOverride,
    this.requestAndroidDeviceAdminOverride,
    this.deactivateAndroidDeviceAdminOverride,
    this.challengeClockOverride,
    this.debugDisableAntiCheatOverride,
  });

  /// Opens the Anti-Burla dialog and resolves `true` once Anti-Burla is inactive (`OFF`).
  static Future<bool> showUnlockChallenge(
    BuildContext context, {
    required VoidCallback onStateChanged,
  }) async {
    final current = await getAntiCheatState();
    if (!current.isActive) return true;
    if (!context.mounted) return false;
    final unlocked = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (_) => AntiCheatDialog(onStateChanged: onStateChanged),
    );
    if (unlocked == true) return true;
    final after = await getAntiCheatState();
    return !after.isActive;
  }

  @override
  State<AntiCheatDialog> createState() => _AntiCheatDialogState();
}

class _AntiCheatDialogState extends State<AntiCheatDialog> {
  AntiCheatStateDto? _state;
  bool _loading = true;
  String _selectedMode = 'CHALLENGE'; // 'CHALLENGE' ou 'NUKE'
  int _nukeDays = 1; // Default 1 dia (01:00:00)
  int _nukeHours = 0;
  int _nukeMinutes = 0;
  Timer? _countdownTimer;

  // Variáveis para o Desafio de Digitação StayFocusd
  final TextEditingController _challengeController = TextEditingController();
  String _challengeError = '';
  // PGJ-2: filho no controle parental — o Anti-Burla é do responsável (senha em vez do desafio).
  bool _requiresGuardian = false;
  bool _guardianBusy = false;
  String _guardianError = '';
  final TextEditingController _guardianPasswordController = TextEditingController();
  int _challengeProgress = 0;
  int _challengeResets = 0;
  DateTime? _lastChallengeCharAt;
  int _fastBurstCount = 0;
  final FocusNode _challengeFocus = FocusNode();

  // Windows Parental Contract release state
  ({bool active, bool expired, String mode, int untilUtc, int remainingSeconds})?
      _contractStatus;
  final TextEditingController _parentalReleaseTokenController = TextEditingController();
  String _parentalReleaseError = '';
  bool _parentalReleaseBusy = false;

  bool get _isWindows =>
      widget.isWindowsOverride ?? ChronosGuardService.isWindows;
  bool get _isAndroid =>
      widget.isAndroidOverride ?? (!_isWindows && Platform.isAndroid);

  @override
  void initState() {
    super.initState();
    _loadState();
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_state != null &&
          _state!.mode == 'NUKE' &&
          _state!.nukeRemainingSeconds > 0) {
        setState(() {
          final newSecs = _state!.nukeRemainingSeconds - 1;
          _state = AntiCheatStateDto(
            isActive: newSecs > 0,
            mode: newSecs > 0 ? 'NUKE' : 'OFF',
            nukeRemainingSeconds: newSecs > 0 ? newSecs : 0,
            challengeText: _state!.challengeText,
          );
        });
      }
    });
  }

  @override
  void dispose() {
    // Every time the challenge is closed, the next one uses another text from the pool.
    if (_state?.isActive == true &&
        _state?.mode == 'CHALLENGE' &&
        !_requiresGuardian &&
        widget.disableAntiCheatOverride == null) {
      try {
        redrawChallengeText().catchError(
          (_) => const ActionFeedback(success: false, message: ''),
        );
      } catch (_) {}
    }
    _countdownTimer?.cancel();
    _challengeController.dispose();
    _challengeFocus.dispose();
    _parentalReleaseTokenController.dispose();
    _guardianPasswordController.dispose();
    super.dispose();
  }

  Future<void> _loadState() async {
    setState(() => _loading = true);
    try {
      final s = await (widget.getAntiCheatStateOverride ?? getAntiCheatState)();
      ({bool active, bool expired, String mode, int untilUtc, int remainingSeconds})?
          contractSt;
      if (_isWindows) {
        try {
          contractSt = await (widget.contractStatusOverride ??
              () => ChronosGuardService.contractStatus(
                    windowsServices: widget.windowsServicesOverride,
                  ))();
        } catch (_) {}
      }
      var requiresGuardian = false;
      try {
        requiresGuardian = await (widget.antiCheatRequiresGuardianOverride ?? antiCheatRequiresGuardian)();
      } catch (_) {}
      if (!mounted) return;
      setState(() {
        _state = s;
        _requiresGuardian = requiresGuardian;
        _contractStatus = contractSt;
        _loading = false;
      });
    } catch (e) {
      if (mounted) setState(() => _loading = false);
    }
  }

  bool _isComposingDeadKey(String text, String expected) {
    if (text.isEmpty) return false;
    final lastChar = text[text.length - 1];
    const deadKeys = {'´', '`', '^', '~', '¨', '\u02DC', '\u02C6'};
    final isCombining = lastChar.codeUnits.any(
      (c) => c >= 0x0300 && c <= 0x036F,
    );
    if (deadKeys.contains(lastChar) || isCombining) {
      final prefix = text.substring(0, text.length - 1);
      if (expected.startsWith(prefix)) {
        return true;
      }
    }
    return false;
  }

  void _resetChallengeWithError(String error) {
    HapticFeedback.heavyImpact();
    _challengeController.clear();
    _challengeResets++;
    _lastChallengeCharAt = null;
    _fastBurstCount = 0;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _challengeFocus.requestFocus();
    });
    setState(() {
      _challengeError = error;
      _challengeProgress = 0;
    });
  }

  void _onChallengeTextChanged(String text) {
    if (_state == null) return;
    final expected = _state!.challengeText;

    if (text.isEmpty) {
      _lastChallengeCharAt = null;
      _fastBurstCount = 0;
      setState(() {
        _challengeError = '';
        _challengeProgress = 0;
      });
      return;
    }

    // Any paste (clipboard, primary selection, drag & drop) inserts multiple
    // characters in a single edit: block and reset immediately like StayFocusd.
    final addedChars = text.length - _challengeProgress;
    if (addedChars > 2 || (addedChars > 1 && expected.length > 3)) {
      _resetChallengeWithError(tr.colarNaoEPermitidoDigiteO);
      return;
    }

    // Se estiver no meio da composição de um acento (dead key em teclados ABNT2/US-Intl),
    // não acusa erro nem reseta prematuramente.
    if (_isComposingDeadKey(text, expected)) {
      return;
    }

    // Validação estrita caractere por caractere
    if (!expected.startsWith(text)) {
      _resetChallengeWithError(tr.erroDetectadoNoModoStayfocusdQualquer);
      return;
    }

    // Burst / macro / `adb input text` protection: 6+ consecutive characters
    // arriving faster than 25 ms each cannot be natural human typing.
    if (addedChars >= 1) {
      final now = (widget.challengeClockOverride ?? DateTime.now)();
      if (_lastChallengeCharAt != null) {
        final elapsedMs = now.difference(_lastChallengeCharAt!).inMilliseconds;
        if (elapsedMs < 25) {
          _fastBurstCount++;
        } else {
          _fastBurstCount = 0;
        }
      }
      _lastChallengeCharAt = now;
      if (_fastBurstCount >= 5 && expected.length > 6) {
        _resetChallengeWithError(tr.colarNaoEPermitidoDigiteO);
        return;
      }
    } else {
      _lastChallengeCharAt = null;
      _fastBurstCount = 0;
    }

    setState(() {
      _challengeError = '';
      _challengeProgress = text.length;
    });
  }

  Future<void> _enableAntiCheat() async {
    try {
      final totalNukeSeconds = _selectedMode == 'NUKE'
          ? ((_nukeDays * 86400) + (_nukeHours * 3600) + (_nukeMinutes * 60))
          : null;

      if (_selectedMode == 'NUKE' &&
          (totalNukeSeconds == null || totalNukeSeconds <= 0)) {
        if (mounted) {
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(
              content: Text(tr.selecioneUmaDuracaoValidaMaiorQue),
              backgroundColor: context.tokens.danger,
            ),
          );
        }
        return;
      }

      String appMode = 'SELF_CONTROL';
      try {
        final ob = await (widget.getOnboardingStateOverride ?? getOnboardingState)();
        appMode = ob.appMode;
      } catch (_) {}
      if (!mounted) return;

      final isParental = appMode.toUpperCase() == 'PARENTAL';
      final guardAvailable = widget.contractGuardAvailableOverride ??
          (_isAndroid
              ? false
              : (_isWindows
                  ? await ChronosGuardService.isContractGuardAvailable(
                      windowsServices: widget.windowsServicesOverride,
                    )
                  : (Platform.isLinux &&
                      !ChronosProfile.isDev &&
                      File(ChronosGuardService.guardBinary).existsSync())));
      if (!mounted) return;
      var applyContract = guardAvailable;
      var guardianToken = '';
      var tokenError = '';

      // Clear explanation + confirmation BEFORE applying contract or asking for elevation.
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (ctx) => StatefulBuilder(
          builder: (ctx, setDialogState) => AlertDialog(
            title: Text(tr.ativarOAntiBurla),
            content: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 460),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      _isAndroid
                          ? tr.enquantoOAntiBurlaEstiverAtivoAndroid(
                              _selectedMode == 'NUKE'
                                  ? tr.noModoNukeIssoSoAcaba
                                  : tr.paraDesativarSeraPrecisoCompletarO,
                            )
                          : tr.enquantoOAntiBurlaEstiverAtivo(
                              _selectedMode == 'NUKE'
                                  ? tr.noModoNukeIssoSoAcaba
                                  : tr.paraDesativarSeraPrecisoCompletarO,
                            ),
                    ),
                    if ((!_isAndroid && (Platform.isLinux || _isWindows)) ||
                        widget.contractGuardAvailableOverride == true) ...[
                      const SizedBox(height: 14),
                      Material(
                        color: context.tokens.mutedBg,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                          side: BorderSide(
                            color: context.tokens.warning.withValues(alpha: 0.45),
                          ),
                        ),
                        child: Padding(
                          padding: const EdgeInsets.all(12),
                          child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Icon(
                                  Icons.admin_panel_settings_outlined,
                                  size: 18,
                                  color: context.tokens.warning,
                                ),
                                const SizedBox(width: 8),
                                Expanded(
                                  child: Text(
                                    tr.contratoAdminTitulo,
                                    style: context.text.titleSmall?.copyWith(
                                      fontWeight: FontWeight.bold,
                                      color: context.tokens.text,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                            const SizedBox(height: 6),
                            Text(
                              isParental
                                  ? (_isWindows
                                      ? tr.winContratoAdminDescricaoParental
                                      : tr.contratoAdminDescricaoParental)
                                  : (_isWindows
                                      ? tr.winContratoAdminDescricaoSelfControl
                                      : tr.contratoAdminDescricaoSelfControl),
                              style: context.text.bodySmall?.copyWith(
                                color: context.tokens.mutedText,
                                height: 1.35,
                              ),
                            ),
                            const SizedBox(height: 8),
                            if (guardAvailable) ...[
                              CheckboxListTile(
                                contentPadding: EdgeInsets.zero,
                                dense: true,
                                value: applyContract,
                                onChanged: (v) => setDialogState(() => applyContract = v ?? false),
                                title: Text(
                                  tr.contratoAdminCheckbox,
                                  style: context.text.bodySmall?.copyWith(
                                    color: context.tokens.text,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                              ),
                              if (applyContract)
                                Text(
                                  _isWindows
                                      ? tr.winContratoAdminAvisoLogoff
                                      : tr.contratoAdminAvisoSenha,
                                  style: context.text.labelSmall?.copyWith(
                                    color: context.tokens.warning,
                                  ),
                                ),
                              if (_isWindows && isParental && applyContract) ...[
                                const SizedBox(height: 10),
                                TextField(
                                  key: const ValueKey('parental_apply_token_field'),
                                  obscureText: true,
                                  onChanged: (v) {
                                    guardianToken = v;
                                    if (tokenError.isNotEmpty) {
                                      setDialogState(() => tokenError = '');
                                    }
                                  },
                                  decoration: InputDecoration(
                                    labelText: tr.winTokenResponsavelLabel,
                                    hintText: tr.winTokenResponsavelHint,
                                    errorText: tokenError.isEmpty ? null : tokenError,
                                    isDense: true,
                                    border: const OutlineInputBorder(),
                                  ),
                                ),
                              ],
                            ] else
                              Text(
                                _isWindows
                                    ? tr.winContratoAdminGuardAusente
                                    : tr.contratoAdminGuardAusente,
                                style: context.text.labelSmall?.copyWith(
                                  color: context.tokens.mutedText,
                                ),
                              ),
                          ],
                        ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx, false),
                child: Text(tr.cancelar),
              ),
              FilledButton(
                style: FilledButton.styleFrom(
                  backgroundColor: context.tokens.danger,
                ),
                onPressed: () {
                  if (_isWindows &&
                      isParental &&
                      guardAvailable &&
                      applyContract &&
                      guardianToken.trim().isEmpty) {
                    setDialogState(() => tokenError = tr.winTokenResponsavelObrigatorio);
                    return;
                  }
                  Navigator.pop(ctx, true);
                },
                child: Text(tr.entendiAtivar),
              ),
            ],
          ),
        ),
      );
      if (confirmed != true || !mounted) return;

      await (widget.enableAntiCheatOverride ?? enableAntiCheat)(
        mode: _selectedMode,
        nukeSeconds: totalNukeSeconds,
      );

      if (_isAndroid) {
        final adminActive = await (widget.isAndroidDeviceAdminActiveOverride ??
            AndroidPlatformServices().isDeviceAdminActive)();
        if (!adminActive) {
          await (widget.requestAndroidDeviceAdminOverride ??
              AndroidPlatformServices().requestDeviceAdmin)();
        }
      }

      // Protege extensões nos navegadores detectados
      if (widget.installExtensionsOverride != null) {
        await widget.installExtensionsOverride!(isAntiCheatActive: true);
      } else if (_isWindows) {
        await ChronosGuardService.installAndProtectAllBrowsers(
          isAntiCheatActive: true,
          windowsServices: widget.windowsServicesOverride,
        );
      } else if (!_isAndroid) {
        await BrowserExtensionInstaller.installAll(isAntiCheatActive: true);
      }

      // Bloqueio de modo convidado é ligado automaticamente com o Anti-Burla
      if (widget.applyGuestModeBlockOverride != null) {
        await widget.applyGuestModeBlockOverride!(true);
      } else if (!_isAndroid) {
        try {
          await ChronosGuardService.applyGuestModeBlock(true);
        } catch (_) {}
      }

      if (!_isAndroid && !_isWindows) {
        try {
          await ChronosGuardService.syncPacAndPoliciesOnAntiCheatChange(
            antiCheatActive: true,
          );
        } catch (_) {}
      }

      String? contractNote;
      int? pendingLogoffSeconds;
      if (applyContract && guardAvailable) {
        final contractMode = isParental ? 'PARENTAL' : 'SELF_CONTROL';
        final untilUtc = (!isParental && _selectedMode == 'NUKE' && totalNukeSeconds != null)
            ? (DateTime.now().millisecondsSinceEpoch ~/ 1000) + totalNukeSeconds
            : null;
        final AdminContractApplyResult detailedRes;
        if (widget.applyWindowsAdminContractOverride != null) {
          detailedRes = await widget.applyWindowsAdminContractOverride!(
            mode: contractMode,
            untilUtc: untilUtc,
            guardianToken: (_isWindows && isParental) ? guardianToken.trim() : null,
          );
        } else if (widget.applyAdminContractOverride != null) {
          final fb = await widget.applyAdminContractOverride!(
            mode: contractMode,
            untilUtc: untilUtc,
          );
          detailedRes = AdminContractApplyResult(
            feedback: fb,
            pendingLogoffSeconds:
                _isWindows && fb.success ? WindowsPlatformServices.contractLogoffDelaySeconds : null,
          );
        } else {
          detailedRes = await ChronosGuardService.applyAdminContractWithDetails(
            mode: contractMode,
            untilUtc: untilUtc,
            guardianToken: (_isWindows && isParental) ? guardianToken.trim() : null,
            windowsServices: widget.windowsServicesOverride,
          );
        }
        final contractRes = detailedRes.feedback;
        pendingLogoffSeconds = detailedRes.pendingLogoffSeconds;
        contractNote = contractRes.success
            ? tr.contratoAdminAplicado
            : (contractRes.message == tr.autorizacaoCancelada
                  ? tr.contratoAdminCancelado
                  : tr.contratoAdminFalha(contractRes.message));

        if (_isWindows &&
            contractRes.success &&
            pendingLogoffSeconds != null &&
            pendingLogoffSeconds > 0 &&
            mounted) {
          await WindowsContractLogoffDialog.show(
            context,
            initialSeconds: pendingLogoffSeconds,
          );
        }
      }

      notifyAntiCheatStateChanged();
      widget.onStateChanged();

      if (mounted) {
        final messenger = ScaffoldMessenger.of(context);
        final durationLabel =
            '${_nukeDays.toString().padLeft(2, '0')}d ${_nukeHours.toString().padLeft(2, '0')}h ${_nukeMinutes.toString().padLeft(2, '0')}m';
        // Back to the main app (do not show the unlock challenge right after activating).
        Navigator.of(context).pop();
        final baseMsg = _selectedMode == 'NUKE'
            ? tr.modoNukeAtivadoPorP0Configuracoes(durationLabel)
            : tr.modoAntiCheatAtivadoComDesafio;
        messenger.showSnackBar(
          SnackBar(
            content: Text(contractNote == null ? baseMsg : '$baseMsg\n$contractNote'),
            backgroundColor: context.tokens.success,
          ),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.erroAoAtivarP0(e)),
            backgroundColor: context.tokens.danger,
          ),
        );
      }
    }
  }

  Future<void> _deactivateAndroidDeviceAdminIfAllowed() async {
    if (!_isAndroid) return;
    var appMode = 'SELF_CONTROL';
    try {
      final ob = await (widget.getOnboardingStateOverride ?? getOnboardingState)();
      appMode = ob.appMode;
    } catch (_) {}
    if (appMode.toUpperCase() == 'PARENTAL') return;
    try {
      await (widget.deactivateAndroidDeviceAdminOverride ??
          AndroidPlatformServices().deactivateDeviceAdmin)();
    } catch (_) {}
  }

  Future<void> _disableWithGuardian() async {
    final pw = _guardianPasswordController.text;
    if (pw.isEmpty || _guardianBusy) return;
    setState(() {
      _guardianBusy = true;
      _guardianError = '';
    });
    try {
      final fb = await (widget.disableAntiCheatWithGuardianOverride ?? disableAntiCheatWithGuardian)(
        password: pw,
      );
      if (!mounted) return;
      if (!fb.success) {
        setState(() {
          _guardianBusy = false;
          _guardianError = fb.message;
        });
        return;
      }
      _guardianPasswordController.clear();
      if (!_isAndroid && !_isWindows) {
        try {
          await ChronosGuardService.syncPacAndPoliciesOnAntiCheatChange(antiCheatActive: false);
        } catch (_) {}
      }
      notifyAntiCheatStateChanged();
      widget.onStateChanged();
      await _loadState();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.antiCheatDesativadoComSucessoModificacoes),
            backgroundColor: context.tokens.info,
          ),
        );
        Navigator.of(context).pop(true);
      }
    } catch (e) {
      if (mounted) {
        setState(() {
          _guardianBusy = false;
          _guardianError = tr.erroP0(e);
        });
      }
    }
  }

  Widget _buildGuardianUnlockCard(BuildContext context) {
    final tokens = context.tokens;
    return Container(
      key: const Key('ab_guardian_card'),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: tokens.info.withValues(alpha: 0.10),
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.info.withValues(alpha: 0.4)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.family_restroom, color: tokens.info, size: 20),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  tr.antiBurlaDoResponsavel,
                  style: TextStyle(color: tokens.info, fontWeight: FontWeight.bold),
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Text(
            tr.antiBurlaDoResponsavelExplicacao,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          const SizedBox(height: 12),
          TextField(
            key: const Key('ab_guardian_password'),
            controller: _guardianPasswordController,
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            onChanged: (_) => setState(() => _guardianError = ''),
            onSubmitted: (_) => _disableWithGuardian(),
            decoration: InputDecoration(
              labelText: tr.senhaDoResponsavel,
              filled: true,
              fillColor: tokens.mutedBg,
              border: OutlineInputBorder(borderRadius: BorderRadius.circular(tokens.radiusSm)),
            ),
          ),
          if (_guardianError.isNotEmpty) ...[
            const SizedBox(height: 8),
            Text(
              _guardianError,
              style: context.text.bodySmall?.copyWith(color: tokens.danger, fontWeight: FontWeight.w600),
            ),
          ],
          const SizedBox(height: 12),
          FilledButton(
            key: const Key('ab_guardian_unlock'),
            onPressed: _guardianPasswordController.text.isEmpty || _guardianBusy ? null : _disableWithGuardian,
            child: Text(tr.desligarComSenhaDoResponsavel),
          ),
        ],
      ),
    );
  }

  Future<void> _disableWithChallenge() async {
    try {
      final text = _challengeController.text;
      await (widget.disableAntiCheatOverride ?? disableAntiCheat)(
        verificationToken: text,
      );
      await _deactivateAndroidDeviceAdminIfAllowed();
      if (!_isAndroid && (Platform.isLinux || _isWindows) && !ChronosProfile.isDev) {
        String appMode = 'SELF_CONTROL';
        try {
          final ob = await (widget.getOnboardingStateOverride ?? getOnboardingState)();
          appMode = ob.appMode;
        } catch (_) {}
        if (appMode.toUpperCase() != 'PARENTAL') {
          if (widget.releaseAdminContractOverride != null) {
            await widget.releaseAdminContractOverride!(authorization: 'anti-cheat');
          } else if (_isWindows) {
            await ChronosGuardService.releaseAdminContract(
              authorization: 'anti-cheat',
              windowsServices: widget.windowsServicesOverride,
            );
          } else if (File(ChronosGuardService.guardBinary).existsSync()) {
            await ChronosGuardService.releaseAdminContract(authorization: 'anti-cheat');
          }
        }
      }
      if (!_isAndroid && !_isWindows) {
        try {
          await ChronosGuardService.syncPacAndPoliciesOnAntiCheatChange(
            antiCheatActive: false,
          );
        } catch (_) {}
      }
      notifyAntiCheatStateChanged();
      widget.onStateChanged();
      await _loadState();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.antiCheatDesativadoComSucessoModificacoes),
            backgroundColor: context.tokens.info,
          ),
        );
        Navigator.of(context).pop(true);
      }
    } catch (e) {
      setState(() {
        _challengeError = tr.erroP0(e);
      });
    }
  }

  Future<void> _releaseWindowsParentalContract() async {
    final token = _parentalReleaseTokenController.text.trim();
    if (token.isEmpty) {
      setState(() => _parentalReleaseError = tr.winTokenResponsavelObrigatorio);
      return;
    }
    setState(() {
      _parentalReleaseBusy = true;
      _parentalReleaseError = '';
    });
    final res = widget.releaseWindowsAdminContractOverride != null
        ? await widget.releaseWindowsAdminContractOverride!(
            authorization: 'guardian:$token',
            guardianToken: token,
          )
        : await ChronosGuardService.releaseAdminContract(
            authorization: 'guardian:$token',
            guardianToken: token,
            windowsServices: widget.windowsServicesOverride,
          );
    if (!mounted) return;
    if (res.success) {
      _parentalReleaseTokenController.clear();
      setState(() => _parentalReleaseBusy = false);
      notifyAntiCheatStateChanged();
      widget.onStateChanged();
      await _loadState();
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.winContratoAdminLiberado),
            backgroundColor: context.tokens.success,
          ),
        );
      }
    } else {
      setState(() {
        _parentalReleaseBusy = false;
        _parentalReleaseError = res.message;
      });
    }
  }

  Widget _buildWindowsParentalContractCard(BuildContext context) {
    return Container(
      margin: const EdgeInsets.only(top: 16),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: context.tokens.mutedBg,
        borderRadius: BorderRadius.circular(context.tokens.radiusMd),
        border: Border.all(
          color: context.tokens.warning.withValues(alpha: 0.45),
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Icon(Icons.admin_panel_settings, color: context.tokens.warning, size: 20),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  tr.winContratoParentalAtivoTitulo,
                  style: context.text.titleSmall?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: context.tokens.text,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(
            tr.winContratoParentalAtivoDesc,
            style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
          ),
          const SizedBox(height: 10),
          TextField(
            key: const ValueKey('parental_release_token_field'),
            controller: _parentalReleaseTokenController,
            obscureText: true,
            enabled: !_parentalReleaseBusy,
            decoration: InputDecoration(
              labelText: tr.winTokenResponsavelLabel,
              hintText: tr.winTokenResponsavelHint,
              errorText: _parentalReleaseError.isEmpty ? null : _parentalReleaseError,
              isDense: true,
              border: const OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 10),
          ElevatedButton.icon(
            key: const ValueKey('parental_release_button'),
            onPressed: _parentalReleaseBusy ? null : _releaseWindowsParentalContract,
            icon: const Icon(Icons.lock_open, size: 18),
            label: Text(tr.winLiberarContratoAdmin),
          ),
        ],
      ),
    );
  }

  String _formatDuration(int totalSeconds) {
    final days = totalSeconds ~/ 86400;
    final hours = (totalSeconds % 86400) ~/ 3600;
    final minutes = (totalSeconds % 3600) ~/ 60;
    final seconds = totalSeconds % 60;
    if (days > 0) {
      return '${days}d ${hours.toString().padLeft(2, '0')}h ${minutes.toString().padLeft(2, '0')}m ${seconds.toString().padLeft(2, '0')}s';
    }
    return '${hours.toString().padLeft(2, '0')}:${minutes.toString().padLeft(2, '0')}:${seconds.toString().padLeft(2, '0')}';
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Dialog(
      backgroundColor: context.tokens.cardBg,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(context.tokens.radiusLg),
      ),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 580, maxHeight: 680),
        child: Padding(
          padding: const EdgeInsets.all(24.0),
          child: _loading
              ? const Center(child: CircularProgressIndicator())
              : _buildContent(theme),
        ),
      ),
    );
  }

  Widget _buildContent(ThemeData theme) {
    final isActive = _state?.isActive ?? false;

    return SingleChildScrollView(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              ChronosIcon(
                isActive
                    ? (_state?.mode == 'NUKE'
                          ? ChronosGlyph.warning
                          : ChronosGlyph.shieldCheck)
                    : ChronosGlyph.shield,
                color: isActive
                    ? (_state?.mode == 'NUKE'
                          ? context.tokens.danger
                          : context.tokens.warning)
                    : context.tokens.info,
                size: 28,
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  isActive
                      ? tr.protecaoAntiCheatAtiva
                      : tr.configurarModoAntiCheat,
                  style: context.text.titleLarge?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: context.tokens.text,
                  ),
                ),
              ),
              IconButton(
                icon: Semantics(
                  label: tr.fechar,
                  child: ChronosIcon(ChronosGlyph.close, color: context.tokens.mutedText),
                ),
                onPressed: () => Navigator.of(context).pop(),
              ),
            ],
          ),
          Divider(color: context.tokens.border, height: 24),

          if (!isActive) ...[
            Text(
              tr.oAntiCheatImpedeVoceDe,
              style: context.text.bodyMedium?.copyWith(
                color: context.tokens.mutedText,
                height: 1.4,
              ),
            ),
            const SizedBox(height: 16),
            Text(
              tr.escolhaOMetodoDeTravamento,
              style: context.text.bodyLarge?.copyWith(
                color: context.tokens.text,
                fontWeight: FontWeight.bold,
              ),
            ),
            const SizedBox(height: 12),

            // Opção 1: StayFocusd Challenge
            _buildModeCard(
              modeKey: 'CHALLENGE',
              title: tr.desafioDeDigitacaoEstritoEstiloStayfocusd,
              desc: tr.qualquerTentativaDeDesativarOuAumentar,
              icon: Icons.keyboard_rounded,
              color: context.tokens.warning,
            ),
            const SizedBox(height: 10),

            // Opção 2: Modo Nuke (Nuclear Option)
            _buildModeCard(
              modeKey: 'NUKE',
              title: tr.modoNukeBloqueioTotalPorTempo,
              desc: tr.trava100OChronosPorUm,
              icon: Icons.timer_rounded,
              color: context.tokens.danger,
            ),

            if (_selectedMode == 'NUKE') ...[
              const SizedBox(height: 16),
              Text(
                tr.duracaoDoTravamentoNukeScrollPara,
                style: context.text.bodyMedium?.copyWith(
                  color: context.tokens.mutedText,
                  fontWeight: FontWeight.bold,
                ),
              ),
              const SizedBox(height: 10),
              Container(
                padding: const EdgeInsets.symmetric(
                  vertical: 12,
                  horizontal: 16,
                ),
                decoration: BoxDecoration(
                  color: context.tokens.mutedBg,
                  borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                  border: Border.all(
                    color: context.tokens.danger.withValues(alpha: 0.5),
                  ),
                ),
                child: Column(
                  children: [
                    Row(
                      mainAxisAlignment: MainAxisAlignment.spaceAround,
                      children: [
                        Text(
                          'DIAS',
                          style: context.text.labelSmall?.copyWith(
                            color: context.tokens.danger,
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        Text(
                          'HORAS',
                          style: context.text.labelSmall?.copyWith(
                            color: context.tokens.danger,
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        Text(
                          'MINUTOS',
                          style: context.text.labelSmall?.copyWith(
                            color: context.tokens.danger,
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    SizedBox(
                      height: 120,
                      child: CupertinoTheme(
                        data: CupertinoThemeData(
                          brightness: Theme.of(context).brightness,
                          textTheme: CupertinoTextThemeData(
                            pickerTextStyle: context.text.titleLarge?.copyWith(
                              color: context.tokens.text,
                              fontWeight: FontWeight.bold,
                              fontFamily: 'monospace',
                            ),
                          ),
                        ),
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: [
                            // Tambor de Dias (0 a 30 dias, default 1)
                            Expanded(
                              child: ChronosWheelPicker(
                                width: double.infinity,
                                itemCount: 31,
                                initialIndex: _nukeDays,
                                label: (i) =>
                                    '${i.toString().padLeft(2, '0')} d',
                                onChanged: (d) => setState(() => _nukeDays = d),
                              ),
                            ),
                            Text(
                              ':',
                              style: context.text.titleLarge?.copyWith(
                                fontWeight: FontWeight.bold,
                                color: context.tokens.danger,
                              ),
                            ),
                            // Tambor de Horas (0 a 23 horas, default 0)
                            Expanded(
                              child: ChronosWheelPicker(
                                width: double.infinity,
                                itemCount: 24,
                                initialIndex: _nukeHours,
                                label: (i) =>
                                    '${i.toString().padLeft(2, '0')} h',
                                onChanged: (h) =>
                                    setState(() => _nukeHours = h),
                              ),
                            ),
                            Text(
                              ':',
                              style: context.text.titleLarge?.copyWith(
                                fontWeight: FontWeight.bold,
                                color: context.tokens.danger,
                              ),
                            ),
                            // Tambor de Minutos (0 a 59 min, default 0)
                            Expanded(
                              child: ChronosWheelPicker(
                                width: double.infinity,
                                itemCount: 60,
                                initialIndex: _nukeMinutes,
                                label: (i) =>
                                    '${i.toString().padLeft(2, '0')} m',
                                onChanged: (m) =>
                                    setState(() => _nukeMinutes = m),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                    Divider(color: context.tokens.border, height: 16),
                    Row(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Icon(
                          Icons.timer,
                          color: context.tokens.danger,
                          size: 18,
                        ),
                        const SizedBox(width: 8),
                        Text(
                          '${_nukeDays.toString().padLeft(2, '0')}d : ${_nukeHours.toString().padLeft(2, '0')}h : ${_nukeMinutes.toString().padLeft(2, '0')}m',
                          style: context.text.titleMedium?.copyWith(
                            fontFamily: 'monospace',
                            fontWeight: FontWeight.w900,
                            letterSpacing: 2,
                            color: context.tokens.danger,
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ],

            const SizedBox(height: 24),
            ElevatedButton.icon(
              style: ElevatedButton.styleFrom(
                backgroundColor: _selectedMode == 'NUKE'
                    ? context.tokens.danger
                    : context.tokens.warning,
                foregroundColor: context.onColor(
                  _selectedMode == 'NUKE'
                      ? context.tokens.danger
                      : context.tokens.warning,
                ),
                padding: const EdgeInsets.symmetric(vertical: 14),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                ),
              ),
              icon: const Icon(Icons.lock_clock),
              label: Text(
                _selectedMode == 'NUKE'
                    ? tr.ativarModoNukeP0(
                        '${_nukeDays.toString().padLeft(2, '0')}d ${_nukeHours.toString().padLeft(2, '0')}h ${_nukeMinutes.toString().padLeft(2, '0')}m',
                      )
                    : tr.ativarAntiCheatRestrito,
                style: const TextStyle(fontWeight: FontWeight.bold),
              ),
              onPressed: _enableAntiCheat,
            ),
          ] else ...[
            // Anti-Burla está ATIVO
            if (_state?.mode == 'NUKE') ...[
              Container(
                padding: const EdgeInsets.all(16),
                decoration: BoxDecoration(
                  color: context.tokens.danger.withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                  border: Border.all(
                    color: context.tokens.danger.withValues(alpha: 0.5),
                  ),
                ),
                child: Column(
                  children: [
                    Icon(Icons.lock, color: context.tokens.danger, size: 48),
                    const SizedBox(height: 8),
                    Text(
                      tr.modoNukeEmAndamento,
                      style: context.text.titleMedium?.copyWith(
                        color: context.tokens.danger,
                        fontWeight: FontWeight.bold,
                      ),
                    ),
                    const SizedBox(height: 12),
                    Text(
                      _formatDuration(_state!.nukeRemainingSeconds),
                      style: context.text.displaySmall?.copyWith(
                        fontFamily: 'monospace',
                        fontWeight: FontWeight.bold,
                        color: context.tokens.text,
                        letterSpacing: 2,
                      ),
                    ),
                    const SizedBox(height: 12),
                    Text(
                      tr.nenhumaAlteracaoDeTempoDeTela,
                      textAlign: TextAlign.center,
                      style: context.text.bodySmall?.copyWith(
                        color: context.tokens.mutedText,
                      ),
                    ),
                  ],
                ),
              ),
            ] else if (_requiresGuardian) ...[
              _buildGuardianUnlockCard(context),
            ] else ...[
              // Modo Desafio StayFocusd Ativo
              Container(
                padding: const EdgeInsets.all(14),
                decoration: BoxDecoration(
                  color: context.tokens.warning.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                  border: Border.all(
                    color: context.tokens.warning.withValues(alpha: 0.4),
                  ),
                ),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Icon(
                          Icons.shield,
                          color: context.tokens.warning,
                          size: 20,
                        ),
                        SizedBox(width: 8),
                        Text(
                          tr.desafioDeDigitacaoStayfocusd,
                          style: TextStyle(
                            color: context.tokens.warning,
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Text(
                      tr.paraDestravarOAplicativoELiberar,
                      style: context.text.bodySmall?.copyWith(
                        color: context.tokens.mutedText,
                      ),
                    ),
                    const SizedBox(height: 10),
                    Container(
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: context.tokens.mutedBg,
                        borderRadius: BorderRadius.circular(
                          context.tokens.radiusSm,
                        ),
                      ),
                      child: Text(
                        _state!.challengeText,
                        style: context.text.bodySmall?.copyWith(
                          color: context.tokens.text,
                          height: 1.4,
                          fontStyle: FontStyle.italic,
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),

                    // Barra de Progresso
                    LinearProgressIndicator(
                      value: _state!.challengeText.isNotEmpty
                          ? (_challengeProgress / _state!.challengeText.length)
                                .clamp(0.0, 1.0)
                          : 0.0,
                      backgroundColor: context.tokens.border,
                      valueColor: AlwaysStoppedAnimation<Color>(
                        context.tokens.success,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      tr.progressoP0P1Caracteres(
                        _challengeProgress,
                        _state!.challengeText.length,
                      ),
                      style: context.text.labelSmall?.copyWith(
                        color: context.tokens.mutedText,
                      ),
                    ),

                    if (_challengeError.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      Text(
                        _challengeError,
                        style: context.text.bodySmall?.copyWith(
                          color: context.tokens.danger,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],

                    const SizedBox(height: 12),
                    // Undo/redo would bring back the text wiped by a typo: disabled, and the
                    // field is recreated on each reset so no undo history survives.
                    Actions(
                      actions: <Type, Action<Intent>>{
                        UndoTextIntent: DoNothingAction(consumesKey: true),
                        RedoTextIntent: DoNothingAction(consumesKey: true),
                        // No pasting: Ctrl+V / Shift+Insert.
                        PasteTextIntent: DoNothingAction(consumesKey: true),
                      },
                      child: TextField(
                        key: ValueKey('challenge_$_challengeResets'),
                        // No right-click menu (it offered "Paste") or selection toolbar.
                        contextMenuBuilder: null,
                        enableInteractiveSelection: false,
                        autocorrect: false,
                        enableSuggestions: false,
                        focusNode: _challengeFocus,
                        controller: _challengeController,
                        onChanged: _onChallengeTextChanged,
                        maxLines: 3,
                        style: context.text.bodyMedium?.copyWith(
                          color: context.tokens.text,
                        ),
                        decoration: InputDecoration(
                          labelText: tr.comeceADigitarOTextoAqui,
                          filled: true,
                          fillColor: context.tokens.mutedBg,
                          border: OutlineInputBorder(
                            borderRadius: BorderRadius.circular(
                              context.tokens.radiusSm,
                            ),
                          ),
                          focusedBorder: OutlineInputBorder(
                            borderRadius: BorderRadius.circular(
                              context.tokens.radiusSm,
                            ),
                            borderSide: BorderSide(color: context.tokens.info),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 12),

                    ElevatedButton(
                      style: ElevatedButton.styleFrom(
                        backgroundColor:
                            _challengeProgress == _state!.challengeText.length
                            ? context.tokens.success
                            : context.tokens.border,
                        foregroundColor: context.tokens.text,
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(
                            context.tokens.radiusSm,
                          ),
                        ),
                      ),
                      onPressed:
                          _challengeProgress == _state!.challengeText.length
                          ? _disableWithChallenge
                          : null,
                      child: Text(tr.destravarAntiCheat),
                    ),
                  ],
                ),
              ),
            ],
            if (ChronosProfile.isDev) const SizedBox(height: 16),
            if (ChronosProfile.isDev)
              ElevatedButton.icon(
                style: ElevatedButton.styleFrom(
                  backgroundColor: context.tokens.accent,
                  foregroundColor: context.onColor(context.tokens.accent),
                  padding: const EdgeInsets.symmetric(vertical: 12),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(
                      context.tokens.radiusSm,
                    ),
                  ),
                ),
                icon: const Icon(Icons.bug_report, size: 20),
                label: Text(tr.debugDesativarAntiCheatImediatamente),
                onPressed: () async {
                  await (widget.debugDisableAntiCheatOverride ?? debugDisableAntiCheat)();
                  await _deactivateAndroidDeviceAdminIfAllowed();
                  notifyAntiCheatStateChanged();
                  widget.onStateChanged();
                  await _loadState();
                  if (mounted) {
                    ScaffoldMessenger.of(context).showSnackBar(
                      SnackBar(
                        content: Text(tr.debugAntiCheatENukeDesativados),
                        backgroundColor: context.tokens.accent,
                      ),
                    );
                    Navigator.of(context).pop(true);
                  }
                },
              ),
          ],

          const SizedBox(height: 16),
          if (_isWindows &&
              _contractStatus != null &&
              _contractStatus!.active &&
              _contractStatus!.mode.toUpperCase() == 'PARENTAL')
            _buildWindowsParentalContractCard(context),
          if (_isWindows &&
              _contractStatus != null &&
              _contractStatus!.active &&
              _contractStatus!.mode.toUpperCase() == 'PARENTAL')
            const SizedBox(height: 16),
          OutlinedButton.icon(
            style: OutlinedButton.styleFrom(
              foregroundColor: context.tokens.info,
              side: BorderSide(color: context.tokens.info),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(context.tokens.radiusSm),
              ),
            ),
            icon: const Icon(Icons.extension_rounded),
            label: Text(tr.instalarAtualizarExtensaoEmTodosNavegadores),
            onPressed: () async {
              final ({bool success, String message}) res;
              if (_isWindows) {
                final r = await ChronosGuardService.installAndProtectAllBrowsers(
                  isAntiCheatActive: _state?.isActive ?? false,
                  windowsServices: widget.windowsServicesOverride,
                );
                res = (success: r.success, message: r.message);
              } else {
                final r = await BrowserExtensionInstaller.installAll(
                  isAntiCheatActive: _state?.isActive ?? false,
                );
                res = (success: r.success, message: r.message);
              }
              if (mounted) {
                ScaffoldMessenger.of(context).showSnackBar(
                  SnackBar(
                    content: Text(res.message),
                    backgroundColor: res.success
                        ? context.tokens.success
                        : context.tokens.danger,
                  ),
                );
              }
            },
          ),
        ],
      ),
    );
  }

  Widget _buildModeCard({
    required String modeKey,
    required String title,
    required String desc,
    required IconData icon,
    required Color color,
  }) {
    final isSelected = _selectedMode == modeKey;

    return InkWell(
      onTap: () => setState(() => _selectedMode = modeKey),
      borderRadius: BorderRadius.circular(context.tokens.radiusSm),
      child: Container(
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: isSelected
              ? color.withValues(alpha: 0.15)
              : context.tokens.mutedBg,
          borderRadius: BorderRadius.circular(context.tokens.radiusSm),
          border: Border.all(
            color: isSelected ? color : Colors.transparent,
            width: 1.5,
          ),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Icon(
              icon,
              color: isSelected ? color : context.tokens.mutedText,
              size: 24,
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    style: context.text.bodyLarge?.copyWith(
                      color: isSelected
                          ? context.tokens.text
                          : context.tokens.mutedText,
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    desc,
                    style: context.text.bodySmall?.copyWith(
                      color: context.tokens.mutedText,
                      height: 1.3,
                    ),
                  ),
                ],
              ),
            ),
            Icon(
              isSelected
                  ? Icons.radio_button_checked
                  : Icons.radio_button_unchecked,
              color: isSelected ? color : context.tokens.mutedText,
            ),
          ],
        ),
      ),
    );
  }
}
