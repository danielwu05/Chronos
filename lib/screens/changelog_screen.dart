// CHANGELOG-TAB: tela "Novidades" (lista por versão, mais nova primeiro; versão instalada destacada).
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/services/changelog.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:flutter/material.dart';

class ChangelogScreen extends StatelessWidget {
  const ChangelogScreen({super.key, required this.entries, required this.currentVersion});

  final List<ChangelogVersion> entries;
  final String currentVersion;

  @override
  Widget build(BuildContext context) {
    final l = AppLocalizations.of(context);
    final tokens = context.tokens;
    return Scaffold(
      appBar: AppBar(title: Text(l.novidades)),
      body: entries.isEmpty
          ? Center(child: Text(l.semNovidades, style: context.text.bodyLarge?.copyWith(color: tokens.mutedText)))
          : ListView.builder(
              padding: EdgeInsets.all(context.space(4)),
              itemCount: entries.length,
              itemBuilder: (context, i) => _VersionBlock(entry: entries[i], isCurrent: entries[i].version == currentVersion),
            ),
    );
  }
}

class _VersionBlock extends StatelessWidget {
  const _VersionBlock({required this.entry, required this.isCurrent});
  final ChangelogVersion entry;
  final bool isCurrent;

  @override
  Widget build(BuildContext context) {
    final l = AppLocalizations.of(context);
    final tokens = context.tokens;
    final title = entry.isDev ? l.versaoDeDesenvolvimento : 'v${entry.version}';
    return Container(
      margin: EdgeInsets.only(bottom: context.space(4)),
      padding: EdgeInsets.all(context.space(3)),
      decoration: BoxDecoration(
        color: isCurrent ? tokens.primary.withValues(alpha: 0.08) : tokens.cardBg,
        border: Border.all(color: isCurrent ? tokens.primary : tokens.border, width: isCurrent ? 2 : 1),
        borderRadius: BorderRadius.circular(tokens.radiusMd),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(1),
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(entry.date.isEmpty ? title : '$title — ${entry.date}',
                  style: context.text.titleMedium?.copyWith(color: tokens.text, fontWeight: FontWeight.w700)),
              if (isCurrent)
                Container(
                  key: ValueKey('changelog-current-${entry.version}'),
                  padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: 2),
                  decoration: BoxDecoration(color: tokens.primary, borderRadius: BorderRadius.circular(tokens.radiusMd)),
                  child: Text(l.versaoInstalada, style: context.text.labelSmall?.copyWith(color: tokens.onPrimary)),
                ),
            ],
          ),
          SizedBox(height: context.space(2)),
          for (final c in entry.commits) ...[
            SelectableText(c.subject, style: context.text.bodyLarge?.copyWith(color: tokens.text, fontWeight: FontWeight.w600)),
            if (c.body.isNotEmpty)
              Padding(
                padding: EdgeInsets.only(top: context.space(1), left: context.space(2)),
                child: SelectableText(c.body, style: context.text.bodyMedium?.copyWith(color: tokens.mutedText)),
              ),
            SizedBox(height: context.space(2)),
          ],
        ],
      ),
    );
  }
}
