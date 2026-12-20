import 'dart:async';

import 'package:flutter/material.dart';

import '../services/app_locale.dart';
import '../services/chronos_daemon_service.dart';
import '../services/locked_time_format.dart';
import '../src/rust/api/sync.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';

String _two(int v) => v.toString().padLeft(2, '0');

String _formatWhen(int utcSecs) => formatLockedTs(utcSecs, '%d/%m %H:%M');

String _formatSecs(int secs) {
  final h = secs ~/ 3600;
  final m = (secs % 3600) ~/ 60;
  if (h == 0) return '${m}min';
  return '${h}h ${_two(m)}min';
}

IconData _alertIcon(String kind) {
  switch (kind) {
    case 'service_stopped':
      return Icons.power_settings_new;
    case 'no_signal':
      return Icons.signal_wifi_off;
    case 'guardian_password_failed':
    case 'pairing_lockout':
      return Icons.password;
    default:
      if (kind.startsWith('cloud_')) return Icons.cloud_off;
      return Icons.warning_amber_rounded;
  }
}

/// S4: alertas imediatos dos aparelhos dos filhos (tentativas de burlar, Chronos parado, sem sinal).
class FamilyAlertsSection extends StatefulWidget {
  @visibleForTesting
  final Future<List<ParentalAlertDto>> Function()? loadOverride;
  @visibleForTesting
  final Future<void> Function()? markSeenOverride;

  const FamilyAlertsSection({super.key, this.loadOverride, this.markSeenOverride});

  @override
  State<FamilyAlertsSection> createState() => _FamilyAlertsSectionState();
}

class _FamilyAlertsSectionState extends State<FamilyAlertsSection> {
  List<ParentalAlertDto> _alerts = const [];
  bool _showAll = false;

  @override
  void initState() {
    super.initState();
    ChronosDaemonEvents.instance.revision.addListener(_load);
    _load();
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_load);
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final list = await (widget.loadOverride ?? () => getParentalAlerts(limit: 50))();
      if (mounted) setState(() => _alerts = list);
    } catch (_) {}
  }

  Future<void> _markSeen() async {
    await (widget.markSeenOverride ?? markParentalAlertsSeen)();
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final unread = _alerts.where((a) => a.unread).length;
    final visible = _showAll ? _alerts : _alerts.take(5).toList();
    return ChronosCard(
      key: const Key('family_alerts_card'),
      padding: EdgeInsets.all(context.space(4)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.notifications_active_outlined,
                  color: unread > 0 ? tokens.danger : tokens.mutedText),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(
                  unread > 0
                      ? '${tr.familiaAlertasTitulo} · ${tr.familiaAlertasNovos(unread)}'
                      : tr.familiaAlertasTitulo,
                  style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                ),
              ),
              if (unread > 0)
                TextButton(
                  key: const Key('family_alerts_mark_seen'),
                  onPressed: _markSeen,
                  child: Text(tr.familiaAlertasMarcarVistos),
                ),
            ],
          ),
          SizedBox(height: context.space(2)),
          if (_alerts.isEmpty)
            Text(
              tr.familiaAlertasVazio,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            )
          else ...[
            for (final a in visible)
              Padding(
                padding: EdgeInsets.only(bottom: context.space(2)),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(
                      _alertIcon(a.kind),
                      size: 20,
                      color: a.unread ? tokens.danger : tokens.mutedText,
                    ),
                    SizedBox(width: context.space(2)),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            '${a.deviceName.isNotEmpty ? a.deviceName : a.deviceId} · ${a.title}',
                            style: context.text.bodyMedium?.copyWith(
                              fontWeight: a.unread ? FontWeight.bold : FontWeight.normal,
                            ),
                          ),
                          if (a.detail.isNotEmpty)
                            Text(
                              a.detail,
                              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                            ),
                        ],
                      ),
                    ),
                    Text(
                      _formatWhen(a.atUtc.toInt()),
                      style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                    ),
                  ],
                ),
              ),
            if (_alerts.length > 5)
              TextButton(
                onPressed: () => setState(() => _showAll = !_showAll),
                child: Text(_showAll ? tr.familiaAlertasMostrarMenos : tr.familiaAlertasMostrarTodos),
              ),
          ],
        ],
      ),
    );
  }
}

/// S4: relatório dos últimos 7 dias de um filho (carregado ao abrir).
class ChildWeeklyReportTile extends StatefulWidget {
  final String deviceId;
  @visibleForTesting
  final Future<ChildWeeklyReportDto> Function(String deviceId)? loadOverride;

  const ChildWeeklyReportTile({super.key, required this.deviceId, this.loadOverride});

  @override
  State<ChildWeeklyReportTile> createState() => _ChildWeeklyReportTileState();
}

class _ChildWeeklyReportTileState extends State<ChildWeeklyReportTile> {
  ChildWeeklyReportDto? _report;
  bool _loading = false;

  Future<void> _load() async {
    if (_loading) return;
    setState(() => _loading = true);
    try {
      final r = await (widget.loadOverride ?? (id) => getChildWeeklyReport(deviceId: id))(
        widget.deviceId,
      );
      if (mounted) setState(() => _report = r);
    } catch (_) {
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final r = _report;
    return Theme(
      data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
      child: ExpansionTile(
        key: Key('family_weekly_report_${widget.deviceId}'),
        tilePadding: EdgeInsets.zero,
        childrenPadding: EdgeInsets.only(bottom: context.space(2)),
        leading: const Icon(Icons.insights_outlined),
        title: Text(tr.relatorioSemanaTitulo, style: context.text.titleSmall),
        onExpansionChanged: (open) {
          if (open) unawaited(_load());
        },
        children: [
          if (_loading && r == null)
            const Padding(
              padding: EdgeInsets.all(8),
              child: LinearProgressIndicator(),
            )
          else if (r != null && r.error != null)
            Text(r.error!, style: context.text.bodySmall?.copyWith(color: tokens.danger))
          else if (r != null) ...[
            Align(
              alignment: Alignment.centerLeft,
              child: Wrap(
                spacing: context.space(4),
                runSpacing: context.space(1),
                children: [
                  Text(tr.relatorioTotal(_formatSecs(r.totalSeconds.toInt()))),
                  Text(tr.relatorioTentativas(r.attempts.toInt())),
                  Text(tr.relatorioAlertas(r.alerts.toInt())),
                  Text(tr.relatorioRegrasAlteradas(r.rulesChanged.toInt())),
                  Text(tr.relatorioDiasNaCota(r.daysWithinQuota.toInt())),
                  Text(tr.relatorioSequencia(r.streakDays.toInt())),
                ],
              ),
            ),
            SizedBox(height: context.space(2)),
            if (r.rules.every((u) => u.seconds.toInt() == 0))
              Align(
                alignment: Alignment.centerLeft,
                child: Text(
                  tr.relatorioSemUso,
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                ),
              )
            else
              for (final u in r.rules.where((u) => u.seconds.toInt() > 0))
                Row(
                  children: [
                    Expanded(child: Text(u.displayName, overflow: TextOverflow.ellipsis)),
                    Text(
                      _formatSecs(u.seconds.toInt()),
                      style: context.text.bodySmall?.copyWith(fontWeight: FontWeight.w600),
                    ),
                  ],
                ),
          ],
        ],
      ),
    );
  }
}
