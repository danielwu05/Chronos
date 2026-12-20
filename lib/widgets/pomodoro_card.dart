import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';

import '../services/app_locale.dart';
import '../services/chronos_daemon_service.dart';
import '../services/notification_service.dart';
import '../src/rust/api/pomodoro.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';
import 'home_card_parts.dart';

/// Início: Pomodoro focus mode. FOCUS blocks every rule (engine side); BREAK releases them.
class PomodoroCard extends StatefulWidget {
  const PomodoroCard({super.key});

  @override
  State<PomodoroCard> createState() => _PomodoroCardState();
}

class _PomodoroCardState extends State<PomodoroCard> {
  static const _focusOptions = [15, 25, 45, 50];
  static const _breakOptions = [5, 10, 15];
  static const _cycleOptions = [1, 2, 4, 6];

  PomodoroStateDto? _state;
  int _focus = 25;
  int _break = 5;
  int _cycles = 4;
  bool _busy = false;
  Timer? _timer;
  String? _lastPhase;

  @override
  void initState() {
    super.initState();
    _refresh();
    ChronosDaemonEvents.instance.revision.addListener(_refresh);
    _syncTimer();
  }

  void _syncTimer() {
    final running = _state != null && _state!.phase != 'OFF';
    if (running && !Platform.environment.containsKey('FLUTTER_TEST')) {
      if (_timer == null || !_timer!.isActive) {
        _timer = Timer.periodic(const Duration(seconds: 1), (_) => _refresh());
      }
    } else {
      _timer?.cancel();
      _timer = null;
    }
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_refresh);
    _timer?.cancel();
    _timer = null;
    super.dispose();
  }

  Future<void> _refresh() async {
    try {
      final s = await getPomodoroState();
      if (!mounted) return;
      final previous = _lastPhase;
      _lastPhase = s.phase;
      if (previous != null && previous != s.phase) _notifyPhase(s);
      setState(() {
        _state = s;
        if (s.phase == 'OFF' && previous == null) {
          _focus = s.focusMinutes;
          _break = s.breakMinutes;
        }
      });
      _syncTimer();
    } catch (_) {}
  }

  void _notifyPhase(PomodoroStateDto s) {
    final body = switch (s.phase) {
      'FOCUS' => tr.pomodoroNotifFoco(s.cycle, s.totalCycles),
      'BREAK' => tr.pomodoroNotifPausa(_break),
      _ => tr.pomodoroNotifFim,
    };
    NotificationService().sendNotification(title: tr.pomodoroTitulo, body: body);
  }

  String _errorText(String code) => switch (code) {
        'anti_cheat' => tr.pomodoroErroAntiBurla,
        _ => tr.pomodoroErroGenerico,
      };

  Future<void> _start() async {
    setState(() => _busy = true);
    final r = await startPomodoro(focusMinutes: _focus, breakMinutes: _break, cycles: _cycles);
    if (!mounted) return;
    setState(() {
      _busy = false;
      _state = r.state;
      _lastPhase = r.state.phase;
    });
    _syncTimer();
    if (!r.success) {
      ScaffoldMessenger.of(context).showSnackBar(context.feedbackSnackBar(_errorText(r.error), ok: false));
    }
  }

  Future<void> _stop() async {
    setState(() => _busy = true);
    final r = await stopPomodoro();
    if (!mounted) return;
    setState(() {
      _busy = false;
      _state = r.state;
      _lastPhase = r.state.phase;
    });
    _syncTimer();
    ScaffoldMessenger.of(context).showSnackBar(
      context.feedbackSnackBar(r.success ? tr.pomodoroParado : _errorText(r.error), ok: r.success),
    );
  }

  static String _mmss(int secs) {
    final s = secs < 0 ? 0 : secs;
    return '${(s ~/ 60).toString().padLeft(2, '0')}:${(s % 60).toString().padLeft(2, '0')}';
  }

  Widget _picker(String label, List<int> options, int value, ValueChanged<int> onChanged, String Function(int) fmt) {
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(label, style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText)),
        SizedBox(height: context.space(1)),
        Wrap(
          alignment: WrapAlignment.center,
          spacing: context.space(1),
          runSpacing: context.space(1),
          children: [
            for (final o in options)
              ChoiceChip(
                label: Text(fmt(o)),
                selected: o == value,
                onSelected: _busy ? null : (_) => setState(() => onChanged(o)),
              ),
          ],
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final s = _state;
    final running = s != null && s.phase != 'OFF';
    final isFocus = s?.phase == 'FOCUS';
    final phaseColor = !running ? tokens.primary : (isFocus ? tokens.danger : tokens.success);

    // Same structure as the detected-group card: header, big centered time, progress, details.
    final remaining = running ? s.remainingSeconds.toInt() : _focus * 60;
    final phaseTotal = running ? (isFocus ? s.focusMinutes : s.breakMinutes) * 60 : _focus * 60;
    final progress = running && phaseTotal > 0 ? 1 - remaining / phaseTotal : 0.0;

    return ChronosCard(
      padding: EdgeInsets.all(homeCardPadding(context)),
      child: Column(
        children: [
          Row(
            children: [
              ChronosIcon(ChronosGlyph.timer, color: phaseColor, size: 26),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(
                  tr.pomodoroTitulo,
                  maxLines: 2,
                  softWrap: true,
                  overflow: TextOverflow.ellipsis,
                  style: context.text.titleMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
              ),
              SizedBox(width: context.space(2)),
              Flexible(
                child: Container(
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(2),
                    vertical: context.space(1),
                  ),
                  decoration: BoxDecoration(
                    color: !running ? tokens.mutedBg : phaseColor,
                    borderRadius: BorderRadius.circular(tokens.radiusLg),
                  ),
                  child: Text(
                    !running
                        ? tr.pomodoroMinutos(_focus)
                        : (isFocus ? tr.pomodoroFoco : tr.pomodoroPausa).toUpperCase(),
                    overflow: TextOverflow.ellipsis,
                    maxLines: 1,
                    style: context.text.labelSmall?.copyWith(
                      fontWeight: FontWeight.bold,
                      color: context.onColor(!running ? tokens.mutedBg : phaseColor),
                    ),
                  ),
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(3)),
          HomeHeroTime(text: _mmss(remaining), color: running ? phaseColor : tokens.text),
          SizedBox(height: context.space(2)),
          HomeProgressBar(value: progress, color: phaseColor),
          SizedBox(height: context.space(2)),
          if (!running) ...[
            Text(
              tr.pomodoroDescricao,
              textAlign: TextAlign.center,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
            SizedBox(height: context.space(3)),
            Wrap(
              alignment: WrapAlignment.center,
              spacing: context.space(4),
              runSpacing: context.space(3),
              children: [
                _picker(tr.pomodoroFoco, _focusOptions, _focus, (v) => _focus = v, tr.pomodoroMinutos),
                _picker(tr.pomodoroPausa, _breakOptions, _break, (v) => _break = v, tr.pomodoroMinutos),
                _picker(tr.pomodoroCiclos, _cycleOptions, _cycles, (v) => _cycles = v, (v) => '$v'),
              ],
            ),
            SizedBox(height: context.space(4)),
            Center(
              child: FilledButton.icon(
                style: FilledButton.styleFrom(
                  minimumSize: const Size(220, 52),
                  padding: EdgeInsets.symmetric(horizontal: context.space(6), vertical: context.space(3)),
                  // No color: the button foreground must win.
                  textStyle: TextStyle(fontSize: context.text.titleMedium?.fontSize, fontWeight: FontWeight.bold),
                ),
                onPressed: _busy ? null : _start,
                icon: const ChronosIcon(ChronosGlyph.play, size: 26),
                label: Text(tr.pomodoroIniciar),
              ),
            ),
          ] else ...[
            Text(
              isFocus ? tr.pomodoroFaseFoco : tr.pomodoroFasePausa,
              textAlign: TextAlign.center,
              style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
            ),
            SizedBox(height: context.space(1)),
            Text(
              tr.pomodoroCicloXdeY(s.cycle, s.totalCycles),
              textAlign: TextAlign.center,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
            SizedBox(height: context.space(4)),
            Center(
              child: OutlinedButton.icon(
                style: OutlinedButton.styleFrom(minimumSize: const Size(160, 44)),
                onPressed: _busy ? null : _stop,
                icon: const ChronosIcon(ChronosGlyph.stop),
                label: Text(tr.pomodoroParar),
              ),
            ),
          ],
        ],
      ),
    );
  }
}
