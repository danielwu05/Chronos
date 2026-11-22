import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';

import '../src/rust/api/backup.dart';
import '../theme/theme_context.dart';
import 'collapsible_section.dart';

/// Card for exporting and importing Chronos settings backups
/// (`~/Documents/chronos-backup-*.json`).
class BackupCard extends StatefulWidget {
  final bool antiCheatActive;
  final VoidCallback? onImported;
  final Future<BackupResult> Function()? exportFn;
  final Future<List<BackupFileDto>> Function()? listBackupsFn;
  final Future<BackupResult> Function(String path)? importFn;
  final bool forceExpanded;
  final bool initiallyExpanded;

  const BackupCard({
    super.key,
    this.antiCheatActive = false,
    this.onImported,
    this.exportFn,
    this.listBackupsFn,
    this.importFn,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
  });

  @override
  State<BackupCard> createState() => _BackupCardState();
}

class _BackupCardState extends State<BackupCard> {
  final TextEditingController _pathCtrl = TextEditingController();
  List<BackupFileDto> _backups = const [];
  bool _loadingList = false;
  bool _busy = false;
  String? _lastExportPath;

  @override
  void initState() {
    super.initState();
    _refreshBackups();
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
        setState(() => _lastExportPath = res.path);
        _snack(tr.backupExportadoPara(res.path), true);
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
        _snack(
          tr.backupResumoImportado(
            res.rulesCount.toInt(),
            res.whitelistGroupsCount.toInt(),
            res.configCount.toInt(),
          ),
          true,
        );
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

  String _formatDateAndSize(BackupFileDto f) {
    final dt = DateTime.fromMillisecondsSinceEpoch(f.modifiedUtc.toInt() * 1000);
    String two(int n) => n.toString().padLeft(2, '0');
    final dateStr = '${two(dt.day)}/${two(dt.month)}/${dt.year} ${two(dt.hour)}:${two(dt.minute)}';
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
            tr.backupDescricao,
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
            tr.backupsEncontrados,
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
              tr.nenhumBackupEncontrado,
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
                      child: Row(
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
                          SizedBox(width: context.space(2)),
                          OutlinedButton(
                            onPressed: (_busy || antiCheat)
                                ? null
                                : () => _confirmAndImport(item.path, item.fileName),
                            child: Text(tr.importarConfiguracoes),
                          ),
                        ],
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
                  hintText: tr.caminhoManualPlaceholder,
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
