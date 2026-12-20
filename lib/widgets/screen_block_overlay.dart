// ignore_for_file: deprecated_member_use
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';
import 'package:window_manager/legacy.dart';

import '../platform/platform_services.dart';
import '../services/app_locale.dart';
import '../services/focused_browser_policy.dart';
import '../src/rust/api/adult.dart';
import '../src/rust/api/simple.dart';
import 'rule_icons.dart';

/// Full-screen cover shown when the daemon's whole-screen detector finds +18 content
/// in any app, or when a blocked app was opened and closed by the engine
/// (see rust/src/screen_guard.rs). The app window is brought to the front,
/// made full screen and kept on top; "go back" unlocks after a few seconds and restores
/// the window as it was (hidden in the tray or normal).
class ScreenBlockGuard extends StatefulWidget {
  final Widget child;
  final ScreenAlertDto? Function()? readAlert;
  final Future<List<RuleItemDto>> Function()? getRules;
  final Future<int> Function(String ruleIdOrEntity)? getTodayAttempts;
  final Future<void> Function(ScreenAlertDto alert)? onCompleteBreath;
  final Future<void> Function(ScreenAlertDto alert)? onGiveUpBreath;
  final Future<void> Function(String address)? closeWindow;
  final Future<void> Function()? onCoverScreen;
  final Future<void> Function()? onDismissScreen;
  final Future<bool> Function()? isWindowVisible;
  final Future<bool> Function(String url)? openUrlFn;
  final Duration pollInterval;

  const ScreenBlockGuard({
    super.key,
    required this.child,
    this.readAlert,
    this.getRules,
    this.getTodayAttempts,
    this.onCompleteBreath,
    this.onGiveUpBreath,
    this.closeWindow,
    this.onCoverScreen,
    this.onDismissScreen,
    this.isWindowVisible,
    this.openUrlFn,
    this.pollInterval = const Duration(seconds: 1),
  });

  @override
  State<ScreenBlockGuard> createState() => _ScreenBlockGuardState();
}

class _ScreenBlockGuardState extends State<ScreenBlockGuard> {

  Timer? _poll;
  Timer? _countdown;
  int _lastSeq = -1;
  ScreenAlertDto? _alert;
  String? _ruleReason;
  String? _ruleIcon;
  int _attemptsToday = 0;
  bool _wasVisible = true;
  bool _wasMinimized = false;
  int _secondsLeft = 0;

  @override
  void initState() {
    super.initState();
    _lastSeq = _read()?.seq.toInt() ?? 0; // never react to an old alert
    _poll = Timer.periodic(widget.pollInterval, (_) => _check());
  }

  @override
  void dispose() {
    _poll?.cancel();
    _countdown?.cancel();
    super.dispose();
  }

  ScreenAlertDto? _read() {
    try {
      return widget.readAlert != null ? widget.readAlert!() : getScreenAlert();
    } catch (_) {
      return null;
    }
  }

  static bool _sameWindow(ScreenAlertDto a, ScreenAlertDto b) {
    if (a.kind != b.kind) return false;
    if (a.kind == 'breath') {
      return a.entityId == b.entityId && a.name == b.name;
    }
    if (a.kind != 'adult') return a.name == b.name;
    if (a.address.isNotEmpty && b.address.isNotEmpty) {
      return a.address == b.address;
    }
    return a.name == b.name;
  }

  Future<void> _check() async {
    final alert = _read();
    if (alert == null || alert.seq.toInt() <= _lastSeq) return;
    _lastSeq = alert.seq.toInt();
    final age = DateTime.now().millisecondsSinceEpoch - alert.atMs.toInt();
    if (age > 15000) return;
    final alreadyShown = _alert != null;
    if (alreadyShown && _sameWindow(_alert!, alert)) {
      // Repeated alert for the same window must never restart the unlock countdown.
      setState(() => _alert = alert);
      return;
    }
    setState(() {
      _alert = alert;
      _ruleReason = null;
      _ruleIcon = null;
      _attemptsToday = 0;
      if (alert.kind == 'breath') {
        _secondsLeft = alert.breathSeconds.toInt().clamp(1, 60);
      } else if (alert.kind == 'filter_guard' || alert.kind == 'filter_guard_site') {
        _secondsLeft = 0;
      } else {
        // +18: 5 s before going back; blocked app/site: 3 s.
        _secondsLeft = (alert.kind == 'app' || alert.kind == 'site') ? 3 : 5;
      }
    });
    _startCountdown();
    _loadRuleReason(alert);
    if (!alreadyShown) {
      if (widget.isWindowVisible != null) {
        try {
          _wasVisible = await widget.isWindowVisible!();
        } catch (_) {}
        _wasMinimized = false;
      } else {
        try {
          _wasVisible = await windowManager.isVisible();
        } catch (_) {}
        try {
          _wasMinimized = await windowManager.isMinimized();
        } catch (_) {
          _wasMinimized = false;
        }
      }
    }
    await _coverScreen();
  }

  void _startCountdown() {
    _countdown?.cancel();
    _countdown = Timer.periodic(const Duration(seconds: 1), (t) {
      if (!mounted) return;
      setState(() => _secondsLeft = (_secondsLeft - 1).clamp(0, 99));
      if (_secondsLeft == 0) t.cancel();
    });
  }

  Future<void> _coverScreen() async {
    if (widget.onCoverScreen != null) {
      await widget.onCoverScreen!();
      return;
    }
    try {
      if (await windowManager.isMinimized()) {
        await windowManager.restore();
      }
      await windowManager.show();
      await windowManager.setAlwaysOnTop(true);
      await windowManager.setFullScreen(true);
      await windowManager.focus();
      // Hyprland: jump to the app's workspace so the offending window is out of view.
      if (Platform.isLinux) {
        await Process.run('hyprctl', ['dispatch', 'focuswindow', 'pid:$pid']);
      }
    } catch (_) {}
  }

  Future<void> _dismiss() async {
    _countdown?.cancel();
    setState(() {
      _alert = null;
      _ruleReason = null;
      _ruleIcon = null;
      _attemptsToday = 0;
    });
    if (widget.onDismissScreen != null) {
      await widget.onDismissScreen!();
      return;
    }
    try {
      await windowManager.setFullScreen(false);
      await windowManager.setAlwaysOnTop(false);
      if (!_wasVisible) {
        await windowManager.hide();
      } else if (_wasMinimized) {
        await windowManager.minimize();
      }
    } catch (_) {}
  }

  Future<void> _giveUpBreath(ScreenAlertDto alert) async {
    try {
      if (widget.onGiveUpBreath != null) {
        await widget.onGiveUpBreath!(alert);
      } else {
        final targetId = alert.entityId.isNotEmpty ? alert.entityId : alert.name;
        await giveUpBreathPrompt(
          entityId: targetId,
          entity: alert.name,
          address: alert.address,
        );
      }
    } catch (_) {}
    await _dismiss();
  }

  Future<void> _completeBreath(ScreenAlertDto alert) async {
    try {
      if (widget.onCompleteBreath != null) {
        await widget.onCompleteBreath!(alert);
      } else {
        final targetId = alert.entityId.isNotEmpty ? alert.entityId : alert.name;
        await completeBreathPrompt(
          entityId: targetId,
          entity: alert.name,
        );
      }
    } catch (_) {}
    await _dismiss();
  }

  Future<void> _loadRuleReason(ScreenAlertDto alert) async {
    if (alert.kind == 'filter_guard' || alert.kind == 'filter_guard_site') {
      return;
    }
    try {
      final rules = widget.getRules != null ? await widget.getRules!() : await getAllRules();
      final reason = _findRuleReason(rules, alert);
      final icon = _findRuleIcon(rules, alert);
      int attempts = 0;
      if (alert.kind == 'app' || alert.kind == 'site') {
        final lookup = alert.entityId.isNotEmpty ? alert.entityId : alert.name;
        if (lookup.isNotEmpty) {
          try {
            attempts = widget.getTodayAttempts != null
                ? await widget.getTodayAttempts!(lookup)
                : (await getTodayAttemptsCount(ruleIdOrEntity: lookup)).toInt();
          } catch (_) {}
        }
      }
      if (mounted && _alert?.seq == alert.seq) {
        setState(() {
          if (reason != null && reason.isNotEmpty) _ruleReason = reason;
          if (icon != null && icon.isNotEmpty) _ruleIcon = icon;
          _attemptsToday = attempts;
        });
      }
    } catch (_) {}
  }

  static String? _findRuleIcon(List<RuleItemDto> rules, ScreenAlertDto alert) {
    final alertName = alert.name.trim();
    if (alertName.isEmpty) return null;
    final lower = alertName.toLowerCase();

    for (final rule in rules) {
      final icon = rule.icon?.trim();
      if (icon == null || icon.isEmpty) continue;

      if (rule.entityId.toLowerCase() == lower ||
          rule.displayName.toLowerCase() == lower ||
          rule.pattern.trim().toLowerCase() == lower) {
        return icon;
      }

      final pattern = rule.pattern.trim();
      if (pattern.startsWith('{')) {
        try {
          final decoded = jsonDecode(pattern);
          if (decoded is Map) {
            final apps = (decoded['apps'] as List?) ?? [];
            for (final a in apps) {
              final appStr = (a is Map ? (a['exec'] ?? a['name'] ?? '') : a.toString()).toString().trim().toLowerCase();
              if (appStr == lower) return icon;
            }
            final sites = (decoded['sites'] as List?) ?? [];
            for (final s in sites) {
              if (s.toString().trim().toLowerCase() == lower) return icon;
            }
          }
        } catch (_) {}
      } else {
        final items = pattern.split(RegExp(r'[\n\r,]+')).map((s) => s.trim().toLowerCase());
        if (items.contains(lower)) {
          return icon;
        }
      }
    }
    return null;
  }

  static String? _findRuleReason(List<RuleItemDto> rules, ScreenAlertDto alert) {
    final alertName = alert.name.trim();
    if (alertName.isEmpty) return null;
    final lower = alertName.toLowerCase();

    for (final rule in rules) {
      final reason = rule.reason?.trim();
      if (reason == null || reason.isEmpty) continue;

      if (rule.entityId.toLowerCase() == lower ||
          rule.displayName.toLowerCase() == lower ||
          rule.pattern.trim().toLowerCase() == lower) {
        return reason;
      }

      final pattern = rule.pattern.trim();
      if (pattern.startsWith('{')) {
        try {
          final decoded = jsonDecode(pattern);
          if (decoded is Map) {
            final apps = (decoded['apps'] as List?) ?? [];
            for (final a in apps) {
              final appStr = (a is Map ? (a['exec'] ?? a['name'] ?? '') : a.toString()).toString().trim().toLowerCase();
              if (appStr == lower) return reason;
            }
            final sites = (decoded['sites'] as List?) ?? [];
            for (final s in sites) {
              if (s.toString().trim().toLowerCase() == lower) return reason;
            }
          }
        } catch (_) {}
      } else {
        final items = pattern.split(RegExp(r'[\n\r,]+')).map((s) => s.trim().toLowerCase());
        if (items.contains(lower)) {
          return reason;
        }
      }
    }
    return null;
  }

  static String _formatReason(String reason) {
    final trimmed = reason.trim();
    if ((trimmed.startsWith('“') && trimmed.endsWith('”')) ||
        (trimmed.startsWith('"') && trimmed.endsWith('"'))) {
      return trimmed;
    }
    return '“$trimmed”';
  }

  Future<void> _closeSourceWindow(String address) async {
    if (address.isNotEmpty) {
      if (widget.closeWindow != null) {
        await widget.closeWindow!(address);
      } else {
        if (Platform.isLinux) {
          try {
            await Process.run('hyprctl', ['dispatch', 'closewindow', 'address:$address']);
          } catch (_) {}
        }
      }
    }
    await _dismiss();
  }


  Future<void> _openInSupportedBrowser(ScreenAlertDto alert) async {
    final spec = FocusedBrowserPolicy.serviceById(alert.entityId);
    final url = spec?.startUrl ?? '';
    if (url.isNotEmpty) {
      try {
        if (widget.openUrlFn != null) {
          await widget.openUrlFn!(url);
        } else {
          await PlatformServices.current.openUrl(url);
        }
      } catch (_) {}
    }
    await _dismiss();
  }

  @override
  Widget build(BuildContext context) {
    final alert = _alert;
    final isApp = alert?.kind == 'app';
    final isSite = alert?.kind == 'site';
    final isAppOrSite = isApp || isSite;
    final isBreath = alert?.kind == 'breath';
    final isFilterGuardApp = alert?.kind == 'filter_guard';
    final isFilterGuardSite = alert?.kind == 'filter_guard_site';
    final isFilterGuard = isFilterGuardApp || isFilterGuardSite;
    final name = (alert == null || alert.name.isEmpty) ? '?' : alert.name;
    final title = isBreath
        ? tr.respiroPergunta(name)
        : (isFilterGuard
              ? tr.filtroSemSuporteTitulo(name)
              : (isAppOrSite ? tr.appBloqueadoTitulo(name) : tr.conteudoAdultoDetectadoNaTela));
    final body = isBreath
        ? tr.respiroJanelaGracaInfo
        : (isFilterGuardSite
              ? tr.filtroSemSuporteNavegadorMotivo
              : (isFilterGuardApp
                    ? tr.filtroSemSuporteDesktop(name)
                    : (isSite
                          ? '${_reasonText(alert!.reason, isSite: true)} ${tr.siteAbaFechadaPeloChronos}'
                          : (isApp
                                ? '${_reasonText(alert!.reason)} ${tr.appFechadoPeloChronos}'
                                : tr.coberturaTelaTexto(name)))));
    final accentColor = isFilterGuard
        ? context.tokens.primary
        : (isBreath ? context.tokens.warning : context.tokens.danger);
    return Stack(
      children: [
        widget.child,
        if (alert != null)
          Positioned.fill(
            child: Material(
              color: context.tokens.background,
              child: Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 520),
                  child: Padding(
                    padding: const EdgeInsets.all(24),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        if (isBreath || isFilterGuard) ...[
                          Container(
                            key: ValueKey(isBreath ? 'screen_breath_badge' : 'screen_filter_guard_badge'),
                            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
                            decoration: BoxDecoration(
                              color: accentColor.withValues(alpha: 0.16),
                              borderRadius: BorderRadius.circular(context.tokens.radiusLg),
                              border: Border.all(color: accentColor.withValues(alpha: 0.5)),
                            ),
                            child: Text(
                              isBreath ? tr.respiroBadge : tr.filtroSemSuporteBadge,
                              style: context.text.labelSmall?.copyWith(
                                fontWeight: FontWeight.bold,
                                color: accentColor,
                              ),
                            ),
                          ),
                          const SizedBox(height: 14),
                        ],
                        PhosphorIcon(
                          isBreath
                              ? (getRuleIconData(_ruleIcon, context.tokens.iconWeight) ??
                                  styledPhosphorIcon(PhosphorIcons.hourglass, context.tokens.iconWeight))
                              : (isFilterGuard
                                    ? styledPhosphorIcon(PhosphorIcons.funnel, context.tokens.iconWeight)
                                    : (isAppOrSite
                                          ? (getRuleIconData(_ruleIcon, context.tokens.iconWeight) ??
                                              styledPhosphorIcon(PhosphorIcons.prohibit, context.tokens.iconWeight))
                                          : styledPhosphorIcon(PhosphorIcons.eyeSlash, context.tokens.iconWeight))),
                          size: 72,
                          color: accentColor,
                        ),
                        const SizedBox(height: 20),
                        Text(
                          title,
                          textAlign: TextAlign.center,
                          style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: accentColor),
                        ),
                        const SizedBox(height: 12),
                        Text(
                          body,
                          textAlign: TextAlign.center,
                          style: context.text.titleMedium?.copyWith(color: context.tokens.mutedText),
                        ),
                        if (isAppOrSite && _attemptsToday > 0) ...[
                          const SizedBox(height: 12),
                          Container(
                            key: const ValueKey('screen_block_attempts_today'),
                            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
                            decoration: BoxDecoration(
                              color: context.tokens.danger.withValues(alpha: 0.12),
                              borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                              border: Border.all(color: context.tokens.danger.withValues(alpha: 0.35)),
                            ),
                            child: Text(
                              tr.tentativasAbrirHoje(name, _attemptsToday),
                              textAlign: TextAlign.center,
                              style: context.text.bodyMedium?.copyWith(
                                fontWeight: FontWeight.w600,
                                color: context.tokens.danger,
                              ),
                            ),
                          ),
                        ],
                        if (_ruleReason != null && _ruleReason!.trim().isNotEmpty) ...[
                          const SizedBox(height: 16),
                          Container(
                            key: const ValueKey('screen_block_rule_reason'),
                            padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
                            decoration: BoxDecoration(
                              color: context.tokens.mutedBg,
                              borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                              border: Border.all(color: context.tokens.border, width: context.tokens.borderWidth),
                            ),
                            child: Text(
                              _formatReason(_ruleReason!),
                              textAlign: TextAlign.center,
                              style: context.text.bodyMedium?.copyWith(
                                fontStyle: FontStyle.italic,
                                fontWeight: FontWeight.bold,
                                color: context.tokens.text,
                              ),
                            ),
                          ),
                        ],
                        const SizedBox(height: 24),
                        Wrap(
                          spacing: 12,
                          runSpacing: 12,
                          alignment: WrapAlignment.center,
                          children: isBreath
                              ? [
                                  FilledButton.icon(
                                    key: const ValueKey('screen_breath_give_up'),
                                    style: FilledButton.styleFrom(
                                      backgroundColor: context.tokens.primary,
                                      foregroundColor: context.onColor(context.tokens.primary),
                                    ),
                                    icon: const Icon(Icons.close_rounded),
                                    label: Text(tr.respiroDesistir),
                                    onPressed: () => _giveUpBreath(alert),
                                  ),
                                  OutlinedButton.icon(
                                    key: const ValueKey('screen_breath_open'),
                                    icon: const Icon(Icons.open_in_new_rounded),
                                    label: Text(
                                      _secondsLeft > 0
                                          ? '${tr.respiroAbrir} ($_secondsLeft)'
                                          : tr.respiroAbrir,
                                    ),
                                    onPressed: _secondsLeft > 0 ? null : () => _completeBreath(alert),
                                  ),
                                ]
                              : (isFilterGuard
                                    ? [
                                        if (FocusedBrowserPolicy.serviceById(alert.entityId) != null)
                                          FilledButton.icon(
                                            key: const ValueKey('screen_filter_guard_open_browser'),
                                            icon: const Icon(Icons.open_in_browser_rounded),
                                            label: Text(tr.abrirNavegadorRecomendado),
                                            onPressed: () => _openInSupportedBrowser(alert),
                                          ),
                                        OutlinedButton.icon(
                                          icon: const Icon(Icons.arrow_back),
                                          label: Text(tr.entendiVoltar),
                                          onPressed: _dismiss,
                                        ),
                                      ]
                                    : [
                                        if (!isAppOrSite && alert.address.isNotEmpty)
                                          FilledButton.icon(
                                            style: FilledButton.styleFrom(
                                              backgroundColor: context.tokens.danger,
                                              foregroundColor: context.onColor(context.tokens.danger),
                                            ),
                                            icon: const Icon(Icons.close_rounded),
                                            label: Text(tr.fecharJanela),
                                            onPressed: () => _closeSourceWindow(alert.address),
                                          ),
                                        FilledButton.icon(
                                          icon: const Icon(Icons.arrow_back),
                                          label: Text(
                                            _secondsLeft > 0
                                                ? '${tr.entendiVoltar} ($_secondsLeft)'
                                                : tr.entendiVoltar,
                                          ),
                                          onPressed: _secondsLeft > 0 ? null : _dismiss,
                                        ),
                                      ]),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }

  static String _reasonText(String reason, {bool isSite = false}) => switch (reason) {
        'window' => tr.motivoJanela,
        'forced' => isSite ? tr.motivoSiteForcado : tr.motivoForcado,
        'penalty' => tr.motivoPenalidade,
        'leisure' => tr.motivoLazer,
        'pomodoro' => tr.motivoPomodoro,
        'adult' => tr.motivoAdulto,
        _ => tr.motivoQuota,
      };
}
