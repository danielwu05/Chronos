import 'dart:async' show StreamSubscription, Timer, unawaited;
import 'dart:io' show Platform;

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:chronos_app/widgets/chronos_card.dart';
import 'package:flutter/material.dart';

/// Recovery screen displayed when the database file cannot be opened safely.
class DbCorruptScreen extends StatefulWidget {
  final String reason;
  final String dbPath;
  final Future<bool> Function() onRetrySetup;
  final Future<void> Function() onStartedFresh;
  final bool? isAndroidOverride;
  final AndroidPlatformServices? androidPlatformServices;

  const DbCorruptScreen({
    super.key,
    required this.reason,
    required this.dbPath,
    required this.onRetrySetup,
    required this.onStartedFresh,
    this.isAndroidOverride,
    this.androidPlatformServices,
  });

  @override
  State<DbCorruptScreen> createState() => _DbCorruptScreenState();
}

class _DbCorruptScreenState extends State<DbCorruptScreen> {
  String? _backupInfo;
  bool _loadingBackupInfo = true;
  bool _loadingProtection = true;
  String _protectionState = 'unknown';
  bool _hasLoadedSnapshot = false;
  bool _busy = false;
  String? _errorMessage;
  StreamSubscription<LiveEngineTick>? _degradedTrackingSub;
  Timer? _degradedReconnectTimer;
  int _degradedStreamGen = 0;

  @override
  void initState() {
    super.initState();
    _loadBackupInfo();
    _loadProtectionState();
  }

  @override
  void dispose() {
    _stopDegradedTrackingStream();
    super.dispose();
  }

  void _stopDegradedTrackingStream() {
    _degradedStreamGen++;
    _degradedReconnectTimer?.cancel();
    _degradedReconnectTimer = null;
    final sub = _degradedTrackingSub;
    _degradedTrackingSub = null;
    if (sub != null) {
      unawaited(sub.cancel());
    }
  }

  void _startDegradedTrackingStream() {
    if (!mounted || !_hasLoadedSnapshot) return;
    _degradedReconnectTimer?.cancel();
    _degradedReconnectTimer = null;
    final gen = ++_degradedStreamGen;
    final prev = _degradedTrackingSub;
    _degradedTrackingSub = null;
    if (prev != null) {
      unawaited(prev.cancel());
    }
    try {
      _degradedTrackingSub = startTrackingStream(entityId: 'auto').listen(
        (_) {},
        onError: (_) {
          if (!mounted || gen != _degradedStreamGen) return;
          _scheduleDegradedReconnect();
        },
        onDone: () {
          if (!mounted || gen != _degradedStreamGen) return;
          _scheduleDegradedReconnect();
        },
        cancelOnError: false,
      );
    } catch (_) {
      _scheduleDegradedReconnect();
    }
  }

  void _scheduleDegradedReconnect() {
    if (!mounted ||
        !_hasLoadedSnapshot ||
        Platform.environment.containsKey('FLUTTER_TEST') ||
        _degradedReconnectTimer != null) {
      return;
    }
    _degradedReconnectTimer = Timer(const Duration(seconds: 2), () {
      _degradedReconnectTimer = null;
      if (mounted && _hasLoadedSnapshot) {
        _startDegradedTrackingStream();
      }
    });
  }

  String _normalizeProtectionState(String raw) {
    final trimmed = raw.trim();
    if (trimmed == 'none' || trimmed == 'parental' || trimmed == 'unknown') {
      return trimmed;
    }
    if (trimmed.startsWith('ab:')) {
      return trimmed;
    }
    return 'unknown';
  }

  Future<void> _loadProtectionState() async {
    String state = 'unknown';
    final isAndroid = widget.isAndroidOverride ?? Platform.isAndroid;
    try {
      if (isAndroid) {
        final android = widget.androidPlatformServices ?? AndroidPlatformServices();
        state = await android.getProtectionStateOutsideDb();
        try {
          await setAndroidProtectionStateOutsideDb(state: state);
        } catch (_) {}
      } else {
        state = await protectionStateOutsideDb();
      }
    } catch (_) {
      state = 'unknown';
    }
    final normalized = _normalizeProtectionState(state);
    if (normalized != 'none') {
      try {
        await reportDbCorruptTamper(reason: widget.reason);
      } catch (_) {}
    }
    bool snapshotLoaded = false;
    try {
      snapshotLoaded = await hasLoadedRulesSnapshot();
    } catch (_) {
      snapshotLoaded = false;
    }
    if (!mounted) return;
    setState(() {
      _protectionState = normalized;
      _hasLoadedSnapshot = snapshotLoaded;
      _loadingProtection = false;
    });
    if (!isAndroid && snapshotLoaded) {
      _startDegradedTrackingStream();
    } else {
      _stopDegradedTrackingStream();
    }
  }

  String _protectionReasonText(AppLocalizations l10n) {
    if (_protectionState.startsWith('ab:')) {
      final rawTs = _protectionState.substring(3).trim();
      final untilUtc = int.tryParse(rawTs);
      if (untilUtc != null && untilUtc > 0) {
        final dt =
            DateTime.fromMillisecondsSinceEpoch(untilUtc * 1000, isUtc: true).toLocal();
        String two(int n) => n.toString().padLeft(2, '0');
        final formatted =
            '${two(dt.day)}/${two(dt.month)}/${dt.year} ${two(dt.hour)}:${two(dt.minute)}';
        return l10n.dadosDanificadosProtecaoAbComData(formatted);
      }
      return l10n.dadosDanificadosProtecaoAb;
    }
    if (_protectionState == 'parental') {
      return l10n.dadosDanificadosProtecaoParental;
    }
    return l10n.dadosDanificadosProtecaoDesconhecida;
  }

  Future<void> _loadBackupInfo() async {
    String? info;
    try {
      info = await databaseBackupInfo();
    } catch (_) {
      info = null;
    }
    if (!mounted) return;
    setState(() {
      _backupInfo = (info != null && info.trim().isNotEmpty) ? info.trim() : null;
      _loadingBackupInfo = false;
    });
  }

  String _formatError(Object error) {
    final raw = error.toString().trim();
    if (raw.startsWith('Exception: ')) {
      return raw.substring('Exception: '.length).trim();
    }
    return raw;
  }

  String _archivePreviewPath() {
    final base = widget.dbPath.isNotEmpty ? widget.dbPath : ChronosProfile.dbFileName;
    final now = DateTime.now();
    String two(int n) => n.toString().padLeft(2, '0');
    final stamp =
        '${now.year}${two(now.month)}${two(now.day)}-${two(now.hour)}${two(now.minute)}';
    return '$base.corrupt-$stamp';
  }

  Future<void> _handleRestore() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _errorMessage = null;
    });
    try {
      await restoreDatabaseFromBackup();
      _stopDegradedTrackingStream();
      final ok = await widget.onRetrySetup();
      if (!mounted) return;
      if (!ok) {
        final l10n = AppLocalizations.of(context);
        setState(() {
          _busy = false;
          _errorMessage = l10n.dadosDanificadosAindaInacessivel(widget.reason);
        });
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _errorMessage = _formatError(e);
      });
    }
  }

  Future<void> _handleRetry() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _errorMessage = null;
    });
    try {
      final ok = await widget.onRetrySetup();
      if (!mounted) return;
      if (!ok) {
        final l10n = AppLocalizations.of(context);
        setState(() {
          _busy = false;
          _errorMessage = l10n.dadosDanificadosAindaInacessivel(widget.reason);
        });
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _errorMessage = _formatError(e);
      });
    }
  }

  Future<void> _handleStartFresh() async {
    if (_busy) return;
    final l10n = AppLocalizations.of(context);
    final tokens = context.tokens;
    final previewPath = _archivePreviewPath();

    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogCtx) => AlertDialog(
        title: Text(l10n.dadosDanificadosConfirmarTitulo),
        content: Text(l10n.dadosDanificadosConfirmarMensagem(previewPath)),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(dialogCtx).pop(false),
            child: Text(l10n.dadosDanificadosCancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.of(dialogCtx).pop(true),
            child: Text(l10n.dadosDanificadosComecarDoZero),
          ),
        ],
      ),
    );

    if (confirmed != true || !mounted) return;

    setState(() {
      _busy = true;
      _errorMessage = null;
    });
    try {
      await startFreshDatabase();
      _stopDegradedTrackingStream();
      await widget.onStartedFresh();
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _errorMessage = _formatError(e);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l10n = AppLocalizations.of(context);
    final tokens = context.tokens;
    final displayPath = widget.dbPath.isNotEmpty ? widget.dbPath : ChronosProfile.dbFileName;

    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: EdgeInsets.all(context.space(5)),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 640),
              child: ChronosCard(
                padding: EdgeInsets.all(context.space(5)),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Icon(
                          Icons.warning_amber_rounded,
                          size: 32,
                          color: tokens.danger,
                        ),
                        SizedBox(width: context.space(3)),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                l10n.dadosDanificadosTitulo,
                                style: context.text.headlineSmall,
                              ),
                              SizedBox(height: context.space(1)),
                              Text(
                                l10n.dadosDanificadosSubtitulo,
                                style: context.text.bodyMedium?.copyWith(
                                  color: tokens.mutedText,
                                ),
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
                        color: tokens.mutedBg,
                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                        border: Border.all(color: tokens.border),
                      ),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            l10n.dadosDanificadosMotivo(widget.reason),
                            style: context.text.bodyMedium,
                          ),
                          SizedBox(height: context.space(1)),
                          Text(
                            l10n.dadosDanificadosArquivo(displayPath),
                            style: context.text.bodySmall?.copyWith(
                              color: tokens.mutedText,
                            ),
                          ),
                          if (!_loadingBackupInfo && _backupInfo != null) ...[
                            SizedBox(height: context.space(1)),
                            Text(
                              l10n.dadosDanificadosBackupDisponivel(_backupInfo!),
                              style: context.text.bodySmall?.copyWith(
                                color: tokens.primary,
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                    if (_errorMessage != null) ...[
                      SizedBox(height: context.space(3)),
                      Container(
                        padding: EdgeInsets.all(context.space(3)),
                        decoration: BoxDecoration(
                          color: tokens.danger.withValues(alpha: 0.12),
                          borderRadius: BorderRadius.circular(tokens.radiusSm),
                          border: Border.all(color: tokens.danger),
                        ),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Icon(
                              Icons.error_outline,
                              size: 20,
                              color: tokens.danger,
                            ),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                _errorMessage!,
                                style: context.text.bodyMedium?.copyWith(
                                  color: tokens.danger,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                    if (_busy) ...[
                      SizedBox(height: context.space(3)),
                      const LinearProgressIndicator(),
                    ],
                    SizedBox(height: context.space(4)),
                    if (!_loadingBackupInfo && _backupInfo != null) ...[
                      FilledButton.icon(
                        onPressed: _busy ? null : _handleRestore,
                        icon: const Icon(Icons.restore),
                        label: Text(l10n.dadosDanificadosRestaurar),
                      ),
                      SizedBox(height: context.space(2)),
                    ],
                    OutlinedButton.icon(
                      onPressed: _busy ? null : _handleRetry,
                      icon: const Icon(Icons.refresh),
                      label: Text(l10n.dadosDanificadosTentarDeNovo),
                    ),
                    if (!_loadingProtection && _protectionState == 'none') ...[
                      SizedBox(height: context.space(2)),
                      OutlinedButton.icon(
                        onPressed: _busy ? null : _handleStartFresh,
                        style: OutlinedButton.styleFrom(
                          foregroundColor: tokens.danger,
                          side: BorderSide(color: tokens.danger),
                        ),
                        icon: const Icon(Icons.delete_sweep_outlined),
                        label: Text(l10n.dadosDanificadosComecarDoZero),
                      ),
                    ] else if (!_loadingProtection) ...[
                      SizedBox(height: context.space(2)),
                      Container(
                        padding: EdgeInsets.all(context.space(3)),
                        decoration: BoxDecoration(
                          color: tokens.mutedBg,
                          borderRadius: BorderRadius.circular(tokens.radiusSm),
                          border: Border.all(color: tokens.border),
                        ),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Icon(
                              Icons.lock_outline,
                              size: 18,
                              color: tokens.mutedText,
                            ),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                _protectionReasonText(l10n),
                                style: context.text.bodySmall?.copyWith(
                                  color: tokens.mutedText,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                    if (!_loadingProtection && _hasLoadedSnapshot) ...[
                      SizedBox(height: context.space(2)),
                      Container(
                        padding: EdgeInsets.all(context.space(3)),
                        decoration: BoxDecoration(
                          color: tokens.mutedBg,
                          borderRadius: BorderRadius.circular(tokens.radiusSm),
                          border: Border.all(color: tokens.border),
                        ),
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Icon(
                              Icons.shield_outlined,
                              size: 18,
                              color: tokens.primary,
                            ),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                l10n.dadosDanificadosRegrasAtivas,
                                style: context.text.bodySmall?.copyWith(
                                  color: tokens.text,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
