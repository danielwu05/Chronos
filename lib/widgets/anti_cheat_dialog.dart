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

  const AntiCheatDialog({
    super.key,
    required this.onStateChanged,
    this.getAntiCheatStateOverride,
    this.getOnboardingStateOverride,
    this.enableAntiCheatOverride,
    this.disableAntiCheatOverride,
    this.installExtensionsOverride,
    this.applyAdminContractOverride,
    this.releaseAdminContractOverride,
    this.contractGuardAvailableOverride,
    this.applyGuestModeBlockOverride,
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
  int _challengeProgress = 0;
  int _challengeResets = 0;
  final FocusNode _challengeFocus = FocusNode();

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
    super.dispose();
  }

  Future<void> _loadState() async {
    setState(() => _loading = true);
    try {
      final s = await (widget.getAntiCheatStateOverride ?? getAntiCheatState)();
      setState(() {
        _state = s;
        _loading = false;
      });
    } catch (e) {
      setState(() => _loading = false);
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

  void _onChallengeTextChanged(String text) {
    if (_state == null) return;
    final expected = _state!.challengeText;

    if (text.isEmpty) {
      setState(() {
        _challengeError = '';
        _challengeProgress = 0;
      });
      return;
    }

    // Any other paste (middle-click / primary selection, drag and drop) shows up as
    // several characters at once: treat it like a typo and reset.
    if (text.length - _challengeProgress > 3) {
      _challengeController.clear();
      _challengeResets++;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _challengeFocus.requestFocus();
      });
      setState(() {
        _challengeError = tr.colarNaoEPermitidoDigiteO;
        _challengeProgress = 0;
      });
      return;
    }

    // Se estiver no meio da composição de um acento (dead key em teclados ABNT2/US-Intl),
    // não acusa erro nem reseta prematuramente.
    if (_isComposingDeadKey(text, expected)) {
      return;
    }

    // Validação estrita caractere por caractere
    if (!expected.startsWith(text)) {
      // Errou! Reseta imediatamente como no StayFocusd
      HapticFeedback.heavyImpact();
      _challengeController.clear();
      _challengeResets++;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _challengeFocus.requestFocus();
      });
      setState(() {
        _challengeError = tr.erroDetectadoNoModoStayfocusdQualquer;
        _challengeProgress = 0;
      });
      return;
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
          (Platform.isLinux &&
              !ChronosProfile.isDev &&
              File(ChronosGuardService.guardBinary).existsSync());
      var applyContract = guardAvailable;

      // Clear explanation + confirmation BEFORE asking for the admin password (pkexec).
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
                      tr.enquantoOAntiBurlaEstiverAtivo(
                        _selectedMode == 'NUKE'
                            ? tr.noModoNukeIssoSoAcaba
                            : tr.paraDesativarSeraPrecisoCompletarO,
                      ),
                    ),
                    if (Platform.isLinux || widget.contractGuardAvailableOverride == true) ...[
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
                                  ? tr.contratoAdminDescricaoParental
                                  : tr.contratoAdminDescricaoSelfControl,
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
                                  tr.contratoAdminAvisoSenha,
                                  style: context.text.labelSmall?.copyWith(
                                    color: context.tokens.warning,
                                  ),
                                ),
                            ] else
                              Text(
                                tr.contratoAdminGuardAusente,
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
                onPressed: () => Navigator.pop(ctx, true),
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

      // Protege extensões nos navegadores detectados
      if (widget.installExtensionsOverride != null) {
        await widget.installExtensionsOverride!(isAntiCheatActive: true);
      } else {
        await BrowserExtensionInstaller.installAll(isAntiCheatActive: true);
      }

      // Bloqueio de modo convidado é ligado automaticamente com o Anti-Burla
      if (widget.applyGuestModeBlockOverride != null) {
        await widget.applyGuestModeBlockOverride!(true);
      } else {
        try {
          await ChronosGuardService.applyGuestModeBlock(true);
        } catch (_) {}
      }

      String? contractNote;
      if (applyContract && guardAvailable) {
        final contractMode = isParental ? 'PARENTAL' : 'SELF_CONTROL';
        final untilUtc = (!isParental && _selectedMode == 'NUKE' && totalNukeSeconds != null)
            ? (DateTime.now().millisecondsSinceEpoch ~/ 1000) + totalNukeSeconds
            : null;
        final contractRes = widget.applyAdminContractOverride != null
            ? await widget.applyAdminContractOverride!(
                mode: contractMode,
                untilUtc: untilUtc,
              )
            : await ChronosGuardService.applyAdminContract(
                mode: contractMode,
                untilUtc: untilUtc,
              );
        contractNote = contractRes.success
            ? tr.contratoAdminAplicado
            : (contractRes.message == tr.autorizacaoCancelada
                  ? tr.contratoAdminCancelado
                  : 'Não foi possível aplicar o contrato de administrador: ${contractRes.message}');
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

  Future<void> _disableWithChallenge() async {
    try {
      final text = _challengeController.text;
      await (widget.disableAntiCheatOverride ?? disableAntiCheat)(
        verificationToken: text,
      );
      if (Platform.isLinux && !ChronosProfile.isDev) {
        String appMode = 'SELF_CONTROL';
        try {
          final ob = await (widget.getOnboardingStateOverride ?? getOnboardingState)();
          appMode = ob.appMode;
        } catch (_) {}
        if (appMode.toUpperCase() != 'PARENTAL') {
          if (widget.releaseAdminContractOverride != null) {
            await widget.releaseAdminContractOverride!(authorization: 'anti-cheat');
          } else if (File(ChronosGuardService.guardBinary).existsSync()) {
            await ChronosGuardService.releaseAdminContract(authorization: 'anti-cheat');
          }
        }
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
                icon: ChronosIcon(ChronosGlyph.close, color: context.tokens.mutedText),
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
                        // No right-click menu (it offered "Paste").
                        contextMenuBuilder: null,
                        focusNode: _challengeFocus,
                        controller: _challengeController,
                        onChanged: _onChallengeTextChanged,
                        maxLines: 3,
                        style: context.text.bodyMedium?.copyWith(
                          color: context.tokens.text,
                        ),
                        decoration: InputDecoration(
                          hintText: tr.comeceADigitarOTextoAqui,
                          hintStyle: TextStyle(color: context.tokens.mutedText),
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
                  await debugDisableAntiCheat();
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
              final res = await BrowserExtensionInstaller.installAll(
                isAntiCheatActive: _state?.isActive ?? false,
              );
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
