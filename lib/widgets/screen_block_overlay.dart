// ignore_for_file: deprecated_member_use
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';
import 'package:window_manager/legacy.dart';

import '../services/app_locale.dart';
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
  final Future<void> Function(String address)? closeWindow;
  final Future<void> Function()? onCoverScreen;
  final Future<void> Function()? onDismissScreen;
  final Future<bool> Function()? isWindowVisible;
  final Duration pollInterval;

  const ScreenBlockGuard({
    super.key,
    required this.child,
    this.readAlert,
    this.getRules,
    this.closeWindow,
    this.onCoverScreen,
    this.onDismissScreen,
    this.isWindowVisible,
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
  bool _wasVisible = true;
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
      // +18: 5 s before going back; blocked app: 3 s.
      _secondsLeft = alert.kind == 'app' ? 3 : 5;
    });
    _startCountdown();
    _loadRuleReason(alert);
    if (!alreadyShown) {
      if (widget.isWindowVisible != null) {
        try {
          _wasVisible = await widget.isWindowVisible!();
        } catch (_) {}
      } else {
        try {
          _wasVisible = await windowManager.isVisible();
        } catch (_) {}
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
      await windowManager.show();
      await windowManager.setAlwaysOnTop(true);
      await windowManager.setFullScreen(true);
      await windowManager.focus();
      // Hyprland: jump to the app's workspace so the offending window is out of view.
      await Process.run('hyprctl', ['dispatch', 'focuswindow', 'pid:$pid']);
    } catch (_) {}
  }

  Future<void> _dismiss() async {
    _countdown?.cancel();
    setState(() {
      _alert = null;
      _ruleReason = null;
      _ruleIcon = null;
    });
    if (widget.onDismissScreen != null) {
      await widget.onDismissScreen!();
      return;
    }
    try {
      await windowManager.setFullScreen(false);
      await windowManager.setAlwaysOnTop(false);
      if (!_wasVisible) await windowManager.hide();
    } catch (_) {}
  }

  Future<void> _loadRuleReason(ScreenAlertDto alert) async {
    try {
      final rules = widget.getRules != null ? await widget.getRules!() : await getAllRules();
      final reason = _findRuleReason(rules, alert);
      final icon = _findRuleIcon(rules, alert);
      if (mounted && _alert?.seq == alert.seq) {
        setState(() {
          if (reason != null && reason.isNotEmpty) _ruleReason = reason;
          if (icon != null && icon.isNotEmpty) _ruleIcon = icon;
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
        try {
          await Process.run('hyprctl', ['dispatch', 'closewindow', 'address:$address']);
        } catch (_) {}
      }
    }
    await _dismiss();
  }


  @override
  Widget build(BuildContext context) {
    final alert = _alert;
    final isApp = alert?.kind == 'app';
    final name = (alert == null || alert.name.isEmpty) ? '?' : alert.name;
    final title = isApp ? tr.appBloqueadoTitulo(name) : tr.conteudoAdultoDetectadoNaTela;
    final body = isApp ? '${_reasonText(alert!.reason)} ${tr.appFechadoPeloChronos}' : tr.coberturaTelaTexto(name);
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
                        PhosphorIcon(
                          isApp
                              ? (getRuleIconData(_ruleIcon, context.tokens.iconWeight) ??
                                  styledPhosphorIcon(PhosphorIcons.prohibit, context.tokens.iconWeight))
                              : styledPhosphorIcon(PhosphorIcons.eyeSlash, context.tokens.iconWeight),
                          size: 72,
                          color: context.tokens.danger,
                        ),
                        const SizedBox(height: 20),
                        Text(
                          title,
                          textAlign: TextAlign.center,
                          style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: context.tokens.danger),
                        ),
                        const SizedBox(height: 12),
                        Text(
                          body,
                          textAlign: TextAlign.center,
                          style: context.text.titleMedium?.copyWith(color: context.tokens.mutedText),
                        ),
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
                          children: [
                            if (!isApp && alert.address.isNotEmpty)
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
                                _secondsLeft > 0 ? '${tr.entendiVoltar} ($_secondsLeft)' : tr.entendiVoltar,
                              ),
                              onPressed: _secondsLeft > 0 ? null : _dismiss,
                            ),
                          ],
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

  static String _reasonText(String reason) => switch (reason) {
        'window' => tr.motivoJanela,
        'forced' => tr.motivoForcado,
        'penalty' => tr.motivoPenalidade,
        'leisure' => tr.motivoLazer,
        'pomodoro' => tr.motivoPomodoro,
        _ => tr.motivoQuota,
      };
}
