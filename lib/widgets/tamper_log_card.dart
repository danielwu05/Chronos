import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';

import '../services/chronos_daemon_service.dart';
import '../src/rust/api/tamper.dart';
import 'collapsible_section.dart';

/// Layered anti-cheat: tampering attempts caught by the root vault (database edits,
/// stopped daemon, removed autostart, clock changes) and the chosen reaction.
class TamperLogCard extends StatefulWidget {
  final bool forceExpanded;
  final bool initiallyExpanded;

  const TamperLogCard({
    super.key,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
  });

  @override
  State<TamperLogCard> createState() => _TamperLogCardState();
}

class _TamperLogCardState extends State<TamperLogCard> {
  late String _reaction;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _reaction = _safe(getTamperReaction, 'restore');
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    super.dispose();
  }

  void _onDaemonStateChanged() {
    if (!mounted) return;
    setState(() {
      _reaction = _safe(getTamperReaction, _reaction);
    });
  }

  static T _safe<T>(T Function() f, T fallback) {
    try {
      return f();
    } catch (_) {
      return fallback;
    }
  }

  void _snack(String msg, bool ok) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(context.feedbackSnackBar(msg, ok: ok));
  }

  Future<void> _setReaction(String value) async {
    setState(() => _busy = true);
    final res = await setTamperReaction(reaction: value);
    _snack(res.message, res.success);
    if (!mounted) return;
    setState(() {
      _reaction = _safe(getTamperReaction, _reaction);
      _busy = false;
    });
  }

  @override
  Widget build(BuildContext context) {
    final status = _safe(
      getVaultStatus,
      const VaultStatusDto(installed: false, clockOffsetSeconds: 0, penaltyUntilUtc: 0),
    );
    final events = _safe(() => getTamperEvents(limit: 8), const <TamperEventDto>[]);
    final penaltyUntil = status.penaltyUntilUtc.toInt();
    final summaryStr = status.installed ? (penaltyUntil > 0 ? tr.nukeP0('Penalidade') : null) : null;
    return CollapsibleSection(
      id: 'tamper_log',
      title: tr.registroDeBurlas,
      icon: Icons.gpp_maybe_outlined,
      iconColor: context.tokens.warning,
      summary: summaryStr,
      forceExpanded: widget.forceExpanded,
      initiallyExpanded: widget.initiallyExpanded,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            status.installed
                ? tr.cofreDoChronosAtivoComO
                : tr.cofreDoChronosNaoInstaladoInstale,
            style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
          ),
            if (status.clockOffsetSeconds.toInt().abs() > 60)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  tr.relogioDoSistemaCorrigidoEmP0((status.clockOffsetSeconds.toInt() / 60).round()),
                  style: context.text.bodySmall?.copyWith(color: context.tokens.warning),
                ),
              ),
            if (penaltyUntil > 0)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text(
                  tr.penalidadeAtivaTodasAsSessoesBloqueadas(_fmt(penaltyUntil, withDate: false)),
                  style: context.text.bodySmall?.copyWith(color: context.tokens.danger),
                ),
              ),
            const SizedBox(height: 10),
            Text(tr.aoDetectarUmaBurla, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
            RadioGroup<String>(
              groupValue: _reaction,
              onChanged: (v) {
                if (_busy || v == null || v == _reaction) return;
                _setReaction(v);
              },
              child: Column(
                children: [
                  RadioListTile<String>(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    value: 'restore',
                    title: Text(tr.restaurarERegistrar, style: context.text.bodyMedium),
                  ),
                  RadioListTile<String>(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    value: 'restore_penalty',
                    title: Text(tr.restaurarRegistrarEBloquearTudoAte, style: context.text.bodyMedium),
                    subtitle: Text(tr.comOAntiBurlaAtivoNao,
                        style: context.text.labelSmall),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 6),
            if (events.isEmpty)
              Text(tr.nenhumaTentativaDeBurlaRegistrada, style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText))
            else ...[
              Text(tr.ultimasTentativas, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
              for (final e in events)
                Text('${_fmt(e.atUtc.toInt())} — ${_kind(e.kind)}: ${e.detail}',
                    style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  icon: const Icon(Icons.history, size: 16),
                  label: Text(tr.verHistoricoCompleto),
                  onPressed: () => showDialog<void>(context: context, builder: (_) => const _TamperHistoryDialog()),
                ),
              ),
            ],
          ],
        ),
      );
  }
}

String _two(int n) => n.toString().padLeft(2, '0');

String _fmt(int utc, {bool withDate = true}) {
  final d = DateTime.fromMillisecondsSinceEpoch(utc * 1000);
  final time = '${_two(d.hour)}:${_two(d.minute)}';
  return withDate ? '${_two(d.day)}/${_two(d.month)} $time' : time;
}

String _kind(String k) => switch (k) {
      'db_edit' => tr.bancoEditado,
      'db_deleted' => tr.bancoApagado,
      'daemon_stopped' => tr.servicoParado,
      'daemon_unit_removed' => tr.servicoApagado,
      'autostart_removed' => tr.autostartApagado,
      'clock_changed' => tr.relogioAlterado,
      'unlock_failed' => tr.desbloqueioRecusado,
      'window_switch_burst' || 'censor_switch_burst' => tr.iaDeImagensNaTelaInteira,
      _ => k,
    };

class _TamperHistoryDialog extends StatefulWidget {
  const _TamperHistoryDialog();

  @override
  State<_TamperHistoryDialog> createState() => _TamperHistoryDialogState();
}

class _TamperHistoryDialogState extends State<_TamperHistoryDialog> {
  static List<(String, int?)> get _periods => [(tr.hoje, 0), (tr.t7Dias, 7), (tr.t30Dias, 30), (tr.tudo, null)];
  int _period = 1;
  late final List<TamperEventDto> _all = () {
    try {
      return getTamperEvents(limit: 5000);
    } catch (_) {
      return const <TamperEventDto>[];
    }
  }();

  @override
  Widget build(BuildContext context) {
    final days = _periods[_period].$2;
    final now = DateTime.now();
    final from = days == null
        ? null
        : DateTime(now.year, now.month, now.day).subtract(Duration(days: days == 0 ? 0 : days - 1));
    final items = _all
        .where((e) => from == null || DateTime.fromMillisecondsSinceEpoch(e.atUtc.toInt() * 1000).isAfter(from))
        .toList();
    return AlertDialog(
      title: Text(tr.historicoDeBurlas),
      content: SizedBox(
        width: 560,
        height: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: 8,
              children: [
                for (var i = 0; i < _periods.length; i++)
                  ChoiceChip(
                    label: Text(_periods[i].$1),
                    selected: _period == i,
                    onSelected: (_) => setState(() => _period = i),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            Text(tr.p0EventoS(items.length), style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
            Expanded(
              child: items.isEmpty
                  ? Center(child: Text(tr.nenhumaBurlaNestePeriodo))
                  : ListView.builder(
                      itemCount: items.length,
                      itemBuilder: (_, i) {
                        final e = items[i];
                        final d = DateTime.fromMillisecondsSinceEpoch(e.atUtc.toInt() * 1000);
                        return ListTile(
                          dense: true,
                          contentPadding: EdgeInsets.zero,
                          leading: Icon(Icons.gpp_bad_outlined, size: 18, color: context.tokens.warning),
                          title: Text(_kind(e.kind), style: context.text.bodyMedium),
                          subtitle: Text(
                            '${_two(d.day)}/${_two(d.month)}/${d.year} ${_two(d.hour)}:${_two(d.minute)} • ${e.detail}',
                            style: context.text.labelSmall,
                          ),
                        );
                      },
                    ),
            ),
          ],
        ),
      ),
      actions: [TextButton(onPressed: () => Navigator.pop(context), child: Text(tr.fechar))],
    );
  }
}
