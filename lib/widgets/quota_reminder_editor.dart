import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../services/app_locale.dart';
import '../src/rust/api/simple.dart';
import '../theme/theme_context.dart';

/// Reusable editor for configurable quota reminder thresholds (% used and remaining minutes).
class QuotaReminderEditor extends StatefulWidget {
  final bool enabled;
  final List<int> percentThresholds;
  final bool remainingMinutesEnabled;
  final List<int> remainingMinutes;
  final ValueChanged<QuotaReminderConfigDto> onChanged;

  const QuotaReminderEditor({
    super.key,
    required this.enabled,
    required this.percentThresholds,
    required this.remainingMinutesEnabled,
    required this.remainingMinutes,
    required this.onChanged,
  });

  @override
  State<QuotaReminderEditor> createState() => _QuotaReminderEditorState();
}

class _QuotaReminderEditorState extends State<QuotaReminderEditor> {
  final TextEditingController _pctController = TextEditingController();
  final TextEditingController _minController = TextEditingController();

  @override
  void dispose() {
    _pctController.dispose();
    _minController.dispose();
    super.dispose();
  }

  void _emit({
    bool? enabled,
    List<int>? percentThresholds,
    bool? remainingMinutesEnabled,
    List<int>? remainingMinutes,
  }) {
    final pcts = (percentThresholds ?? widget.percentThresholds)
        .where((v) => v >= 1 && v <= 99)
        .toSet()
        .toList()
      ..sort();
    final mins = (remainingMinutes ?? widget.remainingMinutes)
        .where((v) => v >= 1 && v <= 1440)
        .toSet()
        .toList()
      ..sort((a, b) => b.compareTo(a));
    widget.onChanged(
      QuotaReminderConfigDto(
        enabled: enabled ?? widget.enabled,
        percentThresholds: Int64List.fromList(pcts),
        remainingMinutesEnabled:
            remainingMinutesEnabled ?? widget.remainingMinutesEnabled,
        remainingMinutes: Int64List.fromList(mins),
      ),
    );
  }

  void _addPercent() {
    final val = int.tryParse(_pctController.text.trim());
    if (val == null || val < 1 || val > 99) return;
    _pctController.clear();
    _emit(percentThresholds: [...widget.percentThresholds, val]);
  }

  void _addMinutes() {
    final val = int.tryParse(_minController.text.trim());
    if (val == null || val < 1 || val > 1440) return;
    _minController.clear();
    _emit(remainingMinutes: [...widget.remainingMinutes, val]);
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: Text(
            tr.lembretesDeCotaTitulo,
            style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold),
          ),
          subtitle: Text(
            tr.lembretesDeCotaDesc,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          value: widget.enabled,
          onChanged: (v) => _emit(enabled: v),
        ),
        if (widget.enabled) ...[
          SizedBox(height: context.space(2)),
          Text(
            tr.lembretesPorcentagem,
            style: context.text.bodySmall?.copyWith(
              color: tokens.mutedText,
              fontWeight: FontWeight.w600,
            ),
          ),
          SizedBox(height: context.space(1)),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              for (final pct in widget.percentThresholds)
                InputChip(
                  label: Text('$pct%'),
                  onDeleted: () => _emit(
                    percentThresholds: widget.percentThresholds
                        .where((v) => v != pct)
                        .toList(),
                  ),
                ),
            ],
          ),
          SizedBox(height: context.space(1)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(1),
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              SizedBox(
                width: 96,
                child: TextField(
                  key: const ValueKey('quota_reminder_pct_input'),
                  controller: _pctController,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    isDense: true,
                    hintText: '1–99 %',
                    border: OutlineInputBorder(),
                  ),
                  onSubmitted: (_) => _addPercent(),
                ),
              ),
              OutlinedButton(
                key: const ValueKey('quota_reminder_pct_add'),
                onPressed: _addPercent,
                child: Text(tr.lembretesAdicionarLimiar),
              ),
            ],
          ),
          SizedBox(height: context.space(3)),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(
              tr.lembretesMinutosRestantes,
              style: context.text.bodyMedium,
            ),
            value: widget.remainingMinutesEnabled,
            onChanged: (v) => _emit(remainingMinutesEnabled: v),
          ),
          if (widget.remainingMinutesEnabled) ...[
            Wrap(
              spacing: 8,
              runSpacing: 6,
              children: [
                for (final m in widget.remainingMinutes)
                  InputChip(
                    label: Text('${m}m'),
                    onDeleted: () => _emit(
                      remainingMinutes: widget.remainingMinutes
                          .where((v) => v != m)
                          .toList(),
                    ),
                  ),
              ],
            ),
            SizedBox(height: context.space(1)),
            Wrap(
              spacing: context.space(2),
              runSpacing: context.space(1),
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                SizedBox(
                  width: 96,
                  child: TextField(
                    key: const ValueKey('quota_reminder_min_input'),
                    controller: _minController,
                    keyboardType: TextInputType.number,
                    decoration: const InputDecoration(
                      isDense: true,
                      hintText: 'min',
                      border: OutlineInputBorder(),
                    ),
                    onSubmitted: (_) => _addMinutes(),
                  ),
                ),
                OutlinedButton(
                  key: const ValueKey('quota_reminder_min_add'),
                  onPressed: _addMinutes,
                  child: Text(tr.lembretesAdicionarLimiar),
                ),
              ],
            ),
          ],
        ],
      ],
    );
  }
}
