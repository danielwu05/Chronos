import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import '../platform/platform_services.dart';
import '../theme/theme_context.dart';

import '../services/app_version.dart';
import '../services/notification_service.dart';
import '../services/update_service.dart';

/// State of the update question in this process. Chronos stays in the background for days, so "opening the app" is
/// both the process start and the window coming back (see [ReopenDetector]).
class UpdatePrompt {
  UpdatePrompt._();

  /// GitHub allows 60 anonymous calls per hour.
  static const Duration minGap = Duration(minutes: 1);
  static DateTime? lastAutoCheck;
  static bool _dialogOpen = false;
  static String? _notifiedVersion;
  static Future<void> Function(String title, String body) _notify = _systemNotification;

  static Future<void> _systemNotification(String title, String body) =>
      NotificationService().sendNotification(title: title, body: body, tag: 'chronos-update');

  @visibleForTesting
  static void resetForTest({Future<void> Function(String title, String body)? notify}) {
    lastAutoCheck = null;
    _dialogOpen = false;
    _notifiedVersion = null;
    _notify = notify ?? _systemNotification;
  }

  static bool _takeAutoCheck() {
    final now = DateTime.now();
    final last = lastAutoCheck;
    // abs(): a clock moved back must not stop the checks.
    if (last != null && now.difference(last).abs() < minGap) return false;
    lastAutoCheck = now;
    return true;
  }

  /// The window may be hidden (start with the system): the notification tells once per version.
  static Future<void> _notifyOnce(UpdateInfo info, String body) async {
    if (_notifiedVersion == info.version) return;
    _notifiedVersion = info.version;
    try {
      await _notify(tr.novaVersaoDoChronosP0(info.version), body);
    } catch (_) {}
  }
}

/// Tells when the app window was opened again: `resumed` after having been `hidden` (closed to the tray, minimized or,
/// on Android, in the background). Only losing and getting the focus does not count.
class ReopenDetector {
  bool _wasHidden = false;

  bool onState(AppLifecycleState state) {
    if (state == AppLifecycleState.hidden) _wasHidden = true;
    if (state != AppLifecycleState.resumed) return false;
    final reopened = _wasHidden;
    _wasHidden = false;
    return reopened;
  }
}

String _currentVersionText(UpdateInfo info) =>
    info.canInstall ? tr.voceEstaNaVersaoP0Deseja(appVersion) : tr.voceEstaNaVersaoP0BaixeNaPagina(appVersion);

/// Checks GitHub Releases and, when a newer signed version exists, tells the user and offers to install it.
/// "Depois" stores nothing, so the question comes back the next time the app is opened. [service] is given by tests.
Future<void> checkAndPromptForUpdate(BuildContext context, {bool manual = false, UpdateService? service}) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  final enabled = service != null || isReleaseBuild;
  if (!enabled) {
    if (manual) {
      messenger?.showSnackBar(SnackBar(
        content: Text(tr.atualizacaoAutomaticaSoFuncionaNaVersao),
      ));
    }
    return;
  }
  if (UpdatePrompt._dialogOpen) return;
  if (!manual && !UpdatePrompt._takeAutoCheck()) return;

  final updates = service ?? UpdateService();
  final (:info, :upToDate) = await updates.check();
  if (!context.mounted || UpdatePrompt._dialogOpen) return;
  if (info == null) {
    if (manual) {
      messenger?.showSnackBar(SnackBar(
        content: Text(upToDate ? tr.oChronosJaEstaNaVersao(appVersion) : tr.naoDeuParaConfirmarVersaoNovaP0(appVersion)),
      ));
    }
    return;
  }

  if (!manual) unawaited(UpdatePrompt._notifyOnce(info, _currentVersionText(info)));
  UpdatePrompt._dialogOpen = true;
  try {
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => UpdateDialog(info: info, service: updates),
    );
  } finally {
    UpdatePrompt._dialogOpen = false;
  }
}

class UpdateDialog extends StatefulWidget {
  final UpdateInfo info;
  final UpdateService service;
  final Future<bool> Function(String url)? openUrl;

  const UpdateDialog({super.key, required this.info, required this.service, this.openUrl});

  @override
  State<UpdateDialog> createState() => _UpdateDialogState();
}

class _UpdateDialogState extends State<UpdateDialog> {
  bool _running = false;
  UpdateStage? _stage;
  double? _fraction;
  String? _error;
  String? _warning;
  String? _hint;

  /// The Setup closes the app well before this (30 MB, a few seconds).
  static const Duration _setupTimeout = Duration(minutes: 5);

  String _stageLabel(UpdateStage s) => switch (s) {
        UpdateStage.downloading => tr.baixando,
        UpdateStage.verifying => tr.verificandoAssinatura,
        UpdateStage.installing => tr.instalando,
        UpdateStage.guard => tr.atualizandoAProtecaoDoSistemaPode,
        UpdateStage.restarting => tr.reiniciandoOChronos,
      };

  /// Only opens the browser: downloads nothing and keeps the update on offer.
  Future<void> _openPage() async {
    var opened = false;
    try {
      opened = await (widget.openUrl ?? PlatformServices.current.openUrl)(widget.info.pageUrl);
    } catch (_) {}
    if (!mounted) return;
    setState(() => _error = opened ? null : tr.navegadorNaoAbriuUseOEnderecoP0(widget.info.pageUrl));
  }

  /// Android asks in its own window, and the user may cancel there. On Windows the Setup closes Chronos and the service
  /// opens it again, so still being here after [_setupTimeout] means that it failed.
  Future<void> _waitForInstaller() async {
    if (!mounted) return;
    if (widget.service.platformKey == UpdateService.androidPlatformKey) {
      setState(() {
        _running = false;
        _hint = tr.confirmeNoInstaladorDoAndroid;
      });
      return;
    }
    setState(() => _hint = tr.chronosVaiFecharEReabrir);
    await Future<void>.delayed(_setupTimeout);
    if (mounted) setState(() => _hint = null);
    throw StateError(tr.instalacaoNaoTerminou);
  }

  Future<void> _update() async {
    setState(() {
      _running = true;
      _error = null;
      _hint = null;
    });
    try {
      final exe = await widget.service.downloadAndInstall(widget.info, (stage, fraction) {
        if (mounted) {
          setState(() {
            _stage = stage;
            _fraction = fraction;
          });
        }
      });
      if (exe == null) {
        await _waitForInstaller();
        return;
      }
      if (await widget.service.guardNeedsUpdate(widget.info)) {
        setState(() {
          _stage = UpdateStage.guard;
          _fraction = null;
        });
        final ok = await widget.service.updateGuardFrom(widget.info);
        if (!ok && mounted) {
          setState(() => _warning =
              tr.aProtecaoDoSistemaGuardNao);
          await Future<void>.delayed(const Duration(seconds: 3));
        }
      }
      if (mounted) setState(() => _stage = UpdateStage.restarting);
      await UpdateService.relaunch(exe);
    } catch (e) {
      if (mounted) {
        setState(() {
          _running = false;
          _error = tr.falhaNaAtualizacaoP0(e is StateError ? e.message : e.toString());
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final info = widget.info;
    return AlertDialog(
      title: Text(tr.novaVersaoDoChronosP0(info.version)),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(_currentVersionText(info)),
            if (info.notes.trim().isNotEmpty) ...[
              const SizedBox(height: 12),
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 220),
                child: SingleChildScrollView(
                  child: Text(info.notes.trim(), style: context.text.bodyMedium?.copyWith(height: 1.4)),
                ),
              ),
            ],
            if (_running && _stage != null) ...[
              const SizedBox(height: 16),
              Text(_stageLabel(_stage!)),
              const SizedBox(height: 8),
              LinearProgressIndicator(value: _fraction),
            ],
            if (_hint != null) ...[
              const SizedBox(height: 12),
              Text(_hint!),
            ],
            if (_warning != null) ...[
              const SizedBox(height: 12),
              Text(_warning!, style: TextStyle(color: context.tokens.warning)),
            ],
            if (_error != null) ...[
              const SizedBox(height: 12),
              SelectableText(_error!, style: TextStyle(color: context.tokens.danger)),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: _running ? null : () => Navigator.of(context).pop(),
          child: Text(tr.depois),
        ),
        if (info.canInstall) ...[
          TextButton(onPressed: _running ? null : _openPage, child: Text(tr.verNoGithub)),
          FilledButton(
            onPressed: _running ? null : _update,
            child: Text(_error != null ? tr.tentarNovamente : tr.atualizarAgora),
          ),
        ] else
          FilledButton(onPressed: _openPage, child: Text(tr.verNoGithub)),
      ],
    );
  }
}

/// Exposed for tests/diagnostics.
bool get updaterSupportedOnThisPlatform => Platform.isLinux;
