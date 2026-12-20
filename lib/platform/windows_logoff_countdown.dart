import 'dart:async';

import 'package:flutter/material.dart';

import '../services/app_locale.dart';
import 'windows_platform_services.dart';

/// Displays the visible 60-second countdown warning after the Windows Admin Contract
/// is activated, informing affected users that restrictions take effect on the next
/// login and that `chronos-guard` will force session logoff (`WTSLogoffSession`) when
/// the countdown reaches zero.
class WindowsContractLogoffDialog extends StatefulWidget {
  final int initialSeconds;
  final VoidCallback? onCountdownFinished;

  const WindowsContractLogoffDialog({
    super.key,
    this.initialSeconds = WindowsPlatformServices.contractLogoffDelaySeconds,
    this.onCountdownFinished,
  });

  static Future<void> show(
    BuildContext context, {
    int initialSeconds = WindowsPlatformServices.contractLogoffDelaySeconds,
    VoidCallback? onCountdownFinished,
  }) {
    return showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => WindowsContractLogoffDialog(
        initialSeconds: initialSeconds,
        onCountdownFinished: onCountdownFinished,
      ),
    );
  }

  @override
  State<WindowsContractLogoffDialog> createState() => _WindowsContractLogoffDialogState();
}

class _WindowsContractLogoffDialogState extends State<WindowsContractLogoffDialog> {
  late int _remainingSeconds;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _remainingSeconds = widget.initialSeconds.clamp(0, 3600);
    if (_remainingSeconds > 0) {
      _timer = Timer.periodic(const Duration(seconds: 1), (timer) {
        if (!mounted) {
          timer.cancel();
          return;
        }
        if (_remainingSeconds <= 1) {
          setState(() => _remainingSeconds = 0);
          timer.cancel();
          widget.onCountdownFinished?.call();
        } else {
          setState(() => _remainingSeconds--);
        }
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final l10n = Localizations.of<AppLocalizations>(context, AppLocalizations) ?? tr;
    final total = widget.initialSeconds <= 0 ? 1 : widget.initialSeconds;
    final progress = (_remainingSeconds / total).clamp(0.0, 1.0);

    return AlertDialog(
      icon: const Icon(Icons.logout_rounded, size: 32),
      title: Text(l10n.winLogoffDialogTitulo),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(l10n.winLogoffDialogDesc),
            const SizedBox(height: 16),
            Text(
              l10n.winLogoffCountdown(_remainingSeconds),
              textAlign: TextAlign.center,
              style: theme.textTheme.headlineSmall?.copyWith(
                fontWeight: FontWeight.bold,
                fontFeatures: const [FontFeature.tabularFigures()],
              ),
            ),
            const SizedBox(height: 10),
            LinearProgressIndicator(value: progress),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: Text(l10n.entendi),
        ),
      ],
    );
  }
}
