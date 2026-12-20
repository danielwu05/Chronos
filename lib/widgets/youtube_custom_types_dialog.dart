import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';

import '../src/rust/api/youtube.dart';
import '../theme/breakpoints.dart';
import '../theme/theme_context.dart';

/// Edits user rules that assign a YouTube content type by channel or keyword
/// (e.g. "Flow Podcast" -> Podcasts, or a new type "Minecraft" by keyword).
class YoutubeCustomTypesDialog extends StatefulWidget {
  @visibleForTesting
  final bool? isAndroidOverride;

  const YoutubeCustomTypesDialog({super.key, this.isAndroidOverride});

  @override
  State<YoutubeCustomTypesDialog> createState() => _YoutubeCustomTypesDialogState();
}

class _RuleDraft {
  String typeId;
  final TextEditingController name;
  final TextEditingController channels;
  final TextEditingController keywords;

  _RuleDraft({required this.typeId, String name = '', String channels = '', String keywords = ''})
      : name = TextEditingController(text: name),
        channels = TextEditingController(text: channels),
        keywords = TextEditingController(text: keywords);
}

class _YoutubeCustomTypesDialogState extends State<YoutubeCustomTypesDialog> {
  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;

  static const _newType = '__new__';
  late final List<YtContentTypeDto> _builtin;
  final List<_RuleDraft> _rules = [];
  bool _saving = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _builtin = getYoutubeContentTypes().where((t) => !t.id.startsWith('custom_')).toList();
    for (final r in getYoutubeCustomRules()) {
      final isBuiltin = _builtin.any((b) => b.id == r.typeId);
      _rules.add(_RuleDraft(
        typeId: isBuiltin ? r.typeId : _newType,
        name: isBuiltin ? '' : r.name,
        channels: r.channels.join(', '),
        keywords: r.keywords.join(', '),
      ));
    }
  }

  List<String> _split(String raw) =>
      raw.split(RegExp(r'[,\n]')).map((s) => s.trim()).where((s) => s.isNotEmpty).toList();

  String _slug(String name) {
    final s = name.toLowerCase().replaceAll(RegExp(r'[^a-z0-9]+'), '_').replaceAll(RegExp(r'^_+|_+$'), '');
    return 'custom_${s.isEmpty ? DateTime.now().millisecondsSinceEpoch : s}';
  }

  Future<void> _save() async {
    final out = <YtCustomRuleDto>[];
    for (final r in _rules) {
      final isNew = r.typeId == _newType;
      final name = r.name.text.trim();
      if (isNew && name.isEmpty) {
        setState(() => _error = tr.deUmNomeAoTipoNovo);
        return;
      }
      out.add(YtCustomRuleDto(
        typeId: isNew ? _slug(name) : r.typeId,
        name: isNew ? name : '',
        channels: _split(r.channels.text),
        keywords: _split(r.keywords.text),
      ));
    }
    setState(() {
      _saving = true;
      _error = null;
    });
    final res = await saveYoutubeCustomRules(rules: out);
    if (!mounted) return;
    if (res.success) {
      Navigator.of(context).pop();
    } else {
      setState(() {
        _saving = false;
        _error = res.message;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final isCompact = ChronosBreakpoint.of(context) == ChronosBreakpoint.compact;

    return AlertDialog(
      title: Text(tr.tiposDoYoutubePorCanalOu),
      insetPadding: isCompact
          ? EdgeInsets.zero
          : const EdgeInsets.symmetric(horizontal: 16, vertical: 24),
      content: SizedBox(
        width: isCompact ? double.maxFinite : 520,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              tr.exCanalFlowPodcastContaComo,
              style: context.text.bodyMedium?.copyWith(
                color: tokens.mutedText,
                height: 1.4,
              ),
            ),
            if (_isAndroid) ...[
              SizedBox(height: context.space(2)),
              Container(
                width: double.infinity,
                padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1)),
                decoration: BoxDecoration(
                  color: tokens.warning.withValues(alpha: 0.10),
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                ),
                child: Row(
                  children: [
                    Icon(Icons.info_outline, size: 14, color: tokens.warning),
                    SizedBox(width: context.space(1)),
                    Expanded(
                      child: Text(
                        tr.funcionaApenasNoFirefoxAndroidComExtensao,
                        style: context.text.labelSmall?.copyWith(color: tokens.warning),
                      ),
                    ),
                  ],
                ),
              ),
            ],
            SizedBox(height: context.space(3)),
            Flexible(
              child: ListView.separated(
                shrinkWrap: true,
                itemCount: _rules.length,
                separatorBuilder: (_, _) => Divider(height: context.space(5)),
                itemBuilder: (_, i) {
                  final r = _rules[i];
                  return Column(
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: DropdownButtonFormField<String>(
                              initialValue: r.typeId,
                              decoration: InputDecoration(labelText: tr.tipo, isDense: true),
                              items: [
                                for (final t in _builtin) DropdownMenuItem(value: t.id, child: Text(t.label)),
                                DropdownMenuItem(value: _newType, child: Text(tr.novoTipo)),
                              ],
                              onChanged: (v) => setState(() => r.typeId = v ?? r.typeId),
                            ),
                          ),
                          if (r.typeId == _newType) ...[
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: TextField(
                                controller: r.name,
                                decoration: InputDecoration(labelText: tr.nomeDoTipo, isDense: true),
                              ),
                            ),
                          ],
                          A11ySafeTooltip(
                            message: tr.remover,
                            child: IconButton(
                              icon: Icon(Icons.delete_outline, color: tokens.danger),
                              onPressed: () => setState(() => _rules.removeAt(i)),
                            ),
                          ),
                        ],
                      ),
                      TextField(
                        controller: r.channels,
                        decoration: InputDecoration(labelText: tr.canais, isDense: true),
                      ),
                      TextField(
                        controller: r.keywords,
                        decoration: InputDecoration(labelText: tr.palavrasNoTituloTags, isDense: true),
                      ),
                    ],
                  );
                },
              ),
            ),
            SizedBox(height: context.space(2)),
            TextButton.icon(
              icon: const Icon(Icons.add),
              label: Text(tr.adicionarRegra),
              onPressed: () => setState(() => _rules.add(_RuleDraft(typeId: _builtin.isNotEmpty ? _builtin.first.id : _newType))),
            ),
            if (_error != null)
              Padding(
                padding: EdgeInsets.only(top: context.space(2)),
                child: Text(
                  _error!,
                  style: context.text.bodyMedium?.copyWith(color: tokens.danger),
                ),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: _saving ? null : () => Navigator.of(context).pop(), child: Text(tr.cancelar)),
        FilledButton(onPressed: _saving ? null : _save, child: Text(tr.salvar)),
      ],
    );
  }
}
