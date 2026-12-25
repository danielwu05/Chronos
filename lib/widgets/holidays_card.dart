import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';

import '../src/rust/api/holidays.dart';
import '../src/rust/api/simple.dart';
import 'collapsible_section.dart';

/// Holiday quotas: holiday > weekend > weekday. Shows national/custom holidays and
/// lets each rule have its own quota on holidays.
class HolidaysCard extends StatefulWidget {
  final bool forceExpanded;
  final bool initiallyExpanded;

  const HolidaysCard({
    super.key,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
  });

  @override
  State<HolidaysCard> createState() => _HolidaysCardState();
}

class _HolidaysCardState extends State<HolidaysCard> {
  List<HolidayDto> _custom = const [];
  bool _antiCheatActive = false;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  Future<void> _reload() async {
    bool ac = false;
    try {
      ac = (await getAntiCheatState()).isActive;
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _custom = getCustomHolidays();
      _antiCheatActive = ac;
    });
  }

  void _snack(ActionFeedback res) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(context.feedbackSnackBar(res.message, ok: res.success));
  }

  String _fmtDate(String ymd) {
    final p = ymd.split('-');
    return p.length == 3 ? '${p[2]}/${p[1]}/${p[0]}' : ymd;
  }

  Future<void> _addCustom() async {
    final now = DateTime.now();
    final picked = await showDatePicker(
      context: context,
      initialDate: now,
      firstDate: DateTime(now.year - 1),
      lastDate: DateTime(now.year + 3),
    );
    if (picked == null || !mounted) return;
    final nameCtl = TextEditingController();
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.nomeDoFeriado),
        content: TextField(
          controller: nameCtl,
          autofocus: true,
          decoration: InputDecoration(hintText: tr.exFeriasAniversario),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.cancelar)),
          FilledButton(onPressed: () => Navigator.pop(ctx, nameCtl.text), child: Text(tr.adicionar)),
        ],
      ),
    );
    if (name == null) return;
    final date =
        '${picked.year.toString().padLeft(4, '0')}-${picked.month.toString().padLeft(2, '0')}-${picked.day.toString().padLeft(2, '0')}';
    final next = [..._custom.where((h) => h.date != date), HolidayDto(date: date, name: name)];
    _snack(await saveCustomHolidays(holidays: next));
    await _reload();
  }

  Future<void> _removeCustom(HolidayDto h) async {
    _snack(await saveCustomHolidays(holidays: _custom.where((x) => x.date != h.date).toList()));
    await _reload();
  }

  @override
  Widget build(BuildContext context) {
    final today = getTodayHoliday();
    final upcoming = getUpcomingHolidays(limit: 5);

    return CollapsibleSection(
      id: 'holidays',
      title: tr.feriados,
      icon: Icons.celebration,
      iconColor: context.tokens.warning,
      summary: today,
      forceExpanded: widget.forceExpanded,
      initiallyExpanded: widget.initiallyExpanded,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            today != null
                ? tr.hojeEFeriadoP0AsCotas(today)
                : tr.aCotaDeFeriadoEDefinida,
            style: context.text.bodyMedium?.copyWith(color: today != null ? context.tokens.warning : context.tokens.mutedText),
          ),
            const SizedBox(height: 10),
            Text(tr.proximosFeriados, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
            for (final h in upcoming)
              Text('${_fmtDate(h.date)} — ${h.name}', style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
            const SizedBox(height: 12),
            // Wrap: em tela estreita ou com letra grande o botão desce para a linha de baixo.
            Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: 8,
              children: [
                Text(tr.feriadosPersonalizados, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
                A11ySafeTooltip(
                  message: _antiCheatActive
                      ? tr.comOAntiBurlaLigadoNao
                      : tr.adicionarUmaDataComACota,
                  child: TextButton.icon(
                    icon: Icon(_antiCheatActive ? Icons.lock : Icons.add, size: 16),
                    label: Text(tr.adicionarData),
                    onPressed: _antiCheatActive ? null : _addCustom,
                  ),
                ),
              ],
            ),
            if (_antiCheatActive)
              Text(
                tr.antiBurlaLigadoAdicionarFeriadosEsta,
                style: context.text.bodySmall?.copyWith(color: context.tokens.warning),
              ),
            if (_custom.isEmpty)
              Text(tr.nenhum, style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
            for (final h in _custom)
              Row(
                children: [
                  Expanded(
                    child: Text('${_fmtDate(h.date)} — ${h.name}', style: context.text.bodySmall),
                  ),
                  A11ySafeTooltip(
                    message: tr.remover,
                    child: IconButton(
                      visualDensity: VisualDensity.compact,
                      icon: Icon(Icons.close, size: 16, color: context.tokens.danger),
                      onPressed: () => _removeCustom(h),
                    ),
                  ),
                ],
              ),
          ],
        ),
      );
  }
}
