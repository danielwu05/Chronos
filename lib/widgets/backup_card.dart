import 'dart:io';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:flutter/material.dart';

import '../src/rust/api/backup.dart';
import '../theme/theme_context.dart';
import 'collapsible_section.dart';

/// Card for exporting and importing Chronos settings backups.
class BackupCard extends StatefulWidget {
  final bool antiCheatActive;
  final VoidCallback? onImported;
  final Future<BackupResult> Function()? exportFn;
  final Future<List<BackupFileDto>> Function()? listBackupsFn;
  final Future<BackupResult> Function(String path)? importFn;
  final Future<BackupPathsDto> Function()? getBackupPathsFn;
  final Future<String?> Function()? pickBackupFileFn;
  final bool forceExpanded;
  final bool initiallyExpanded;

  const BackupCard({
    super.key,
    this.antiCheatActive = false,
    this.onImported,
    this.exportFn,
    this.listBackupsFn,
    this.importFn,
    this.getBackupPathsFn,
    this.pickBackupFileFn,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
  });

  @override
  State<BackupCard> createState() => _BackupCardState();
}

class _BackupCardState extends State<BackupCard> {
  final TextEditingController _pathCtrl = TextEditingController();
  List<BackupFileDto> _backups = const [];
  BackupPathsDto? _paths;
  bool _loadingList = false;
  bool _busy = false;
  String? _lastExportPath;

  @override
  void initState() {
    super.initState();
    _loadPaths();
    _refreshBackups();
  }

  void _loadPaths() {
    try {
      if (widget.getBackupPathsFn != null) {
        widget.getBackupPathsFn!().then((p) {
          if (mounted) setState(() => _paths = p);
        }).catchError((_) {});
      } else {
        final p = getBackupPaths();
        _paths = p;
      }
    } catch (_) {}
  }

  @override
  void dispose() {
    _pathCtrl.dispose();
    super.dispose();
  }

  void _snack(String msg, bool ok) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      context.feedbackSnackBar(msg, ok: ok),
    );
  }

  Future<void> _refreshBackups() async {
    if (_loadingList) return;
    setState(() => _loadingList = true);
    try {
      final fn = widget.listBackupsFn ?? listBackupFiles;
      final files = await fn();
      if (mounted) {
        setState(() {
          _backups = files;
          _loadingList = false;
        });
      }
    } catch (_) {
      if (mounted) {
        setState(() => _loadingList = false);
      }
    }
  }

  Future<void> _handleExport() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final fn = widget.exportFn ?? exportSettingsToFile;
      final res = await fn();
      if (!mounted) return;
      if (res.success) {
        var exportPath = res.path;
        if (Platform.isAndroid && res.path.isNotEmpty) {
          final savedTo = await AndroidPlatformServices().shareOrSaveExport(
            filePath: res.path,
            mimeType: 'application/json',
            title: tr.backupDasConfiguracoes,
          );
          if (savedTo != null && savedTo.isNotEmpty) {
            exportPath = savedTo;
          }
        }
        setState(() => _lastExportPath = exportPath);
        _snack(tr.backupExportadoPara(exportPath), true);
        await _refreshBackups();
      } else {
        _snack(res.message, false);
      }
    } catch (e) {
      _snack(e.toString(), false);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _confirmAndImport(String path, String displayName) async {
    if (_busy || widget.antiCheatActive) return;
    final cleanPath = path.trim();
    if (cleanPath.isEmpty) return;

    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.confirmarImportacaoBackup),
        content: Text(
          tr.confirmarImportacaoBackupMensagem(displayName),
          style: context.text.bodyMedium?.copyWith(color: context.tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.importarConfiguracoes),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;

    setState(() => _busy = true);
    try {
      final fn = widget.importFn ?? ((p) => importSettingsFromFile(path: p));
      final res = await fn(cleanPath);
      if (!mounted) return;
      if (res.success) {
        final summary = tr.backupResumoImportado(
          res.rulesCount.toInt(),
          res.whitelistGroupsCount.toInt(),
          res.configCount.toInt(),
        );
        final msgLower = res.message.toLowerCase();
        final hasSelfWarn = msgLower.contains('não pode bloquear a si mesmo') ||
            msgLower.contains('cannot block itself') ||
            res.message.contains('Chronos');
        final snackText = hasSelfWarn
            ? '$summary ${tr.chronosNaoPodeBloquearASiMesmo}'
            : summary;
        _snack(snackText, true);
        widget.onImported?.call();
      } else {
        _snack(res.message, false);
      }
    } catch (e) {
      _snack(e.toString(), false);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _handlePickFile() async {
    if (_busy || widget.antiCheatActive) return;
    final picker = widget.pickBackupFileFn ?? (() => AndroidPlatformServices().pickBackupFile());
    final picked = await picker();
    if (picked == null || picked.trim().isEmpty || !mounted) return;
    final name = picked.split(RegExp(r'[/\\]')).where((s) => s.isNotEmpty).lastOrNull ?? picked;
    _pathCtrl.text = picked.trim();
    if (name.isEmpty) return;
    await _confirmAndImport(picked.trim(), name);
  }

  String _formatDateAndSize(BackupFileDto f) {
    final dateStr = formatLockedTs(f.modifiedUtc.toInt(), '%d/%m/%Y %H:%M');
    final bytes = f.sizeBytes.toInt();
    final sizeStr = bytes >= 1024 ? '${(bytes / 1024).toStringAsFixed(1)} KB' : '$bytes B';
    return '$dateStr · $sizeStr';
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final antiCheat = widget.antiCheatActive;

    final summaryStr = _backups.isNotEmpty
        ? '${_backups.length} ${_backups.length == 1 ? 'backup' : 'backups'}'
        : null;
    final exportDirText = Platform.isAndroid ? 'Download/Chronos' : _paths?.exportDir;
    final searchDirsText = Platform.isAndroid
        ? 'Download/Chronos'
        : ((_paths != null && _paths!.searchDirs.isNotEmpty)
            ? _paths!.searchDirs.join(' · ')
            : exportDirText);
    final descriptionText = (exportDirText != null && exportDirText.isNotEmpty)
        ? tr.backupDescricaoEm(exportDirText)
        : tr.backupDescricao;
    final foundHeaderText = (searchDirsText != null && searchDirsText.isNotEmpty)
        ? tr.backupsEncontradosEm(searchDirsText)
        : tr.backupsEncontrados;
    final emptyListText = (searchDirsText != null && searchDirsText.isNotEmpty)
        ? tr.nenhumBackupEncontradoEm(searchDirsText)
        : tr.nenhumBackupEncontrado;
    final placeholderText = (_paths != null && _paths!.examplePath.isNotEmpty)
        ? _paths!.examplePath
        : tr.caminhoManualPlaceholder;
    final showSystemPicker = Platform.isAndroid || widget.pickBackupFileFn != null;

    return CollapsibleSection(
      id: 'backup',
      title: tr.backupDasConfiguracoes,
      icon: Icons.backup_outlined,
      iconColor: tokens.primary,
      summary: summaryStr,
      forceExpanded: widget.forceExpanded,
      initiallyExpanded: widget.initiallyExpanded,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            descriptionText,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(3)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              FilledButton.icon(
                icon: const Icon(Icons.upload_file, size: 16),
                label: Text(_busy ? tr.exportandoBackup : tr.exportarConfiguracoes),
                onPressed: _busy ? null : _handleExport,
              ),
              OutlinedButton.icon(
                icon: const Icon(Icons.refresh, size: 16),
                label: Text(tr.atualizarLista),
                onPressed: (_busy || _loadingList) ? null : _refreshBackups,
              ),
              if (showSystemPicker)
                OutlinedButton.icon(
                  icon: const Icon(Icons.folder_open_outlined, size: 16),
                  label: Text(tr.escolherArquivoBackup),
                  onPressed: (_busy || antiCheat) ? null : _handlePickFile,
                ),
            ],
          ),
          if (_lastExportPath != null) ...[
            SizedBox(height: context.space(2)),
            Container(
              width: double.infinity,
              padding: EdgeInsets.all(context.space(2)),
              decoration: BoxDecoration(
                color: tokens.success.withValues(alpha: 0.10),
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                border: Border.all(
                  color: tokens.success.withValues(alpha: 0.35),
                  width: tokens.borderWidth,
                ),
              ),
              child: Text(
                tr.backupExportadoPara(_lastExportPath!),
                style: context.text.bodySmall?.copyWith(
                  fontFamily: tokens.fontMono,
                  color: tokens.text,
                ),
              ),
            ),
          ],
          if (antiCheat) ...[
            SizedBox(height: context.space(3)),
            Container(
              width: double.infinity,
              padding: EdgeInsets.all(context.space(2)),
              decoration: BoxDecoration(
                color: tokens.warning.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                border: Border.all(
                  color: tokens.warning.withValues(alpha: 0.4),
                  width: tokens.borderWidth,
                ),
              ),
              child: Row(
                children: [
                  Icon(Icons.lock_outline, color: tokens.warning, size: context.space(4)),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Text(
                      tr.antiBurlaAtivoImportacaoBloqueada,
                      style: context.text.bodySmall?.copyWith(color: tokens.warning),
                    ),
                  ),
                ],
              ),
            ),
          ],
          Divider(height: context.space(6), color: tokens.border),
          Text(
            foundHeaderText,
            style: context.text.bodyMedium?.copyWith(
              fontWeight: FontWeight.w600,
              color: tokens.text,
            ),
          ),
          SizedBox(height: context.space(2)),
          if (_loadingList)
            const LinearProgressIndicator()
          else if (_backups.isEmpty)
            Text(
              emptyListText,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            )
          else
            Column(
              children: [
                for (final item in _backups)
                  Padding(
                    padding: EdgeInsets.only(bottom: context.space(2)),
                    child: Container(
                      padding: EdgeInsets.symmetric(
                        horizontal: context.space(3),
                        vertical: context.space(2),
                      ),
                      decoration: BoxDecoration(
                        color: tokens.mutedBg,
                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                        border: Border.all(color: tokens.border, width: tokens.borderWidth),
                      ),
                      child: LayoutBuilder(
                        builder: (context, constraints) {
                          final info = Row(
                            children: [
                              Icon(Icons.description_outlined, color: tokens.info, size: context.space(4)),
                              SizedBox(width: context.space(2)),
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      item.fileName,
                                      style: context.text.bodySmall?.copyWith(
                                        fontWeight: FontWeight.w600,
                                        color: tokens.text,
                                      ),
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    Text(
                                      _formatDateAndSize(item),
                                      style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          );
                          final importButton = OutlinedButton(
                            onPressed: (_busy || antiCheat)
                                ? null
                                : () => _confirmAndImport(item.path, item.fileName),
                            child: Text(tr.importarConfiguracoes),
                          );
                          // Narrow screen or large text: the button goes below the file name.
                          if (constraints.maxWidth < MediaQuery.textScalerOf(context).scale(280)) {
                            return Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [info, SizedBox(height: context.space(1)), importButton],
                            );
                          }
                          return Row(
                            children: [
                              Expanded(child: info),
                              SizedBox(width: context.space(2)),
                              importButton,
                            ],
                          );
                        },
                      ),
                    ),
                  ),
              ],
            ),
          SizedBox(height: context.space(3)),
          Text(
            tr.caminhoManualDoBackup,
            style: context.text.bodyMedium?.copyWith(
              fontWeight: FontWeight.w600,
              color: tokens.text,
            ),
          ),
          SizedBox(height: context.space(2)),
          LayoutBuilder(
            builder: (context, constraints) {
              final field = TextField(
                controller: _pathCtrl,
                enabled: !_busy && !antiCheat,
                decoration: InputDecoration(
                  hintText: placeholderText,
                  isDense: true,
                ),
                onSubmitted: (val) => _confirmAndImport(val, val.trim()),
              );
              final importBtn = OutlinedButton.icon(
                icon: const Icon(Icons.download_outlined, size: 16),
                label: Text(_busy ? tr.importandoBackup : tr.importarDoCaminho),
                onPressed: (_busy || antiCheat)
                    ? null
                    : () {
                        final raw = _pathCtrl.text.trim();
                        if (raw.isEmpty) {
                          _snack(tr.caminhoManualDoBackup, false);
                          return;
                        }
                        _confirmAndImport(raw, raw);
                      },
              );
              if (constraints.maxWidth < 460) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    field,
                    SizedBox(height: context.space(2)),
                    importBtn,
                  ],
                );
              }
              return Row(
                children: [
                  Expanded(child: field),
                  SizedBox(width: context.space(2)),
                  importBtn,
                ],
              );
            },
          ),
        ],
      ),
    );
  }
}
