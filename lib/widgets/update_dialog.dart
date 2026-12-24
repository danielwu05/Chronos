import 'package:chronos_app/services/app_locale.dart';
import 'dart:io';

import 'package:flutter/material.dart';
import '../platform/platform_services.dart';
import '../theme/theme_context.dart';

import '../services/app_version.dart';
import '../services/update_service.dart';

/// Checks GitHub Releases and, when a newer signed version exists, asks the user to update.
/// "Depois" stores nothing, so the question comes back on the next app start.
/// Where the app cannot install (Windows), it only answers when asked ([manual]). [service] is given by tests.
Future<void> checkAndPromptForUpdate(BuildContext context, {bool manual = false, UpdateService? service}) async {
  final messenger = ScaffoldMessenger.maybeOf(context);
  final enabled = service != null || isReleaseBuild;
  if (!manual && !enabled) return;
  if (manual && !enabled) {
    messenger?.showSnackBar(SnackBar(
      content: Text(tr.atualizacaoAutomaticaSoFuncionaNaVersao),
    ));
    return;
  }

  final updates = service ?? UpdateService();
  if (!manual && !updates.canInstall) return;
  final (:info, :upToDate) = await updates.check();
  if (!context.mounted) return;
  if (info == null) {
    if (manual) {
      final unsure = updates.platformKey == 'windows-x64' && !upToDate;
      messenger?.showSnackBar(SnackBar(
        content: Text(unsure ? tr.naoDeuParaConfirmarVersaoNovaP0(appVersion) : tr.oChronosJaEstaNaVersao(appVersion)),
      ));
    }
    return;
  }

  await showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (_) => UpdateDialog(info: info, service: updates),
  );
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

  String _stageLabel(UpdateStage s) => switch (s) {
        UpdateStage.downloading => tr.baixando,
        UpdateStage.verifying => tr.verificandoAssinatura,
        UpdateStage.installing => tr.instalando,
        UpdateStage.guard => tr.atualizandoAProtecaoDoSistemaPode,
        UpdateStage.restarting => tr.reiniciandoOChronos,
      };

  /// Only opens the browser: downloads nothing and keeps Chronos running.
  Future<void> _openPage() async {
    var opened = false;
    try {
      opened = await (widget.openUrl ?? PlatformServices.current.openUrl)(widget.info.pageUrl);
    } catch (_) {}
    if (!mounted) return;
    if (opened) {
      Navigator.of(context).pop();
    } else {
      setState(() => _error = tr.navegadorNaoAbriuUseOEnderecoP0(widget.info.pageUrl));
    }
  }

  Future<void> _update() async {
    setState(() {
      _running = true;
      _error = null;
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
    final canInstall = widget.service.canInstall;
    return AlertDialog(
      title: Text(tr.novaVersaoDoChronosP0(info.version)),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(canInstall ? tr.voceEstaNaVersaoP0Deseja(appVersion) : tr.voceEstaNaVersaoP0BaixeNaPagina(appVersion)),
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
        FilledButton(
          onPressed: _running ? null : (canInstall ? _update : _openPage),
          child: Text(!canInstall
              ? tr.abrirPaginaDaVersao
              : _error != null
                  ? tr.tentarNovamente
                  : tr.atualizarAgora),
        ),
      ],
    );
  }
}

/// Exposed for tests/diagnostics.
bool get updaterSupportedOnThisPlatform => Platform.isLinux;
