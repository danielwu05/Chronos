// MULTI M3-2: peças da tela Família por pessoas (esboço "Família", 30/11).
import 'package:flutter/material.dart';

import '../services/app_locale.dart';
import '../src/rust/api/people.dart';
import '../src/rust/api/sync.dart' show ChildDeviceOverviewDto;
import '../theme/theme_context.dart';
import 'a11y_safe_tooltip.dart';
import 'chronos_card.dart';
import 'device_version_line.dart';
import 'my_devices_view.dart' show agoLabel, deviceKindIcon, deviceKindLabel, formatShortDuration, platformLabel;

/// Largura mínima de um cartão de pessoa (o esboço usa `minmax(320px, 1fr)`).
const double kFamilyCardMinWidth = 320;

Color _hex(String hex, Color fallback) {
  final h = hex.replaceFirst('#', '');
  if (h.length != 6) return fallback;
  final v = int.tryParse(h, radix: 16);
  return v == null ? fallback : Color.fromARGB(255, (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
}

String _initial(String name) {
  final t = name.trim();
  return t.isEmpty ? '?' : t.characters.first.toUpperCase();
}

/// "48min / 1h 00min"; sem cota (0) só o uso.
String familyUsageOfQuota(int used, int quota) =>
    quota > 0 ? '${formatShortDuration(used)} / ${formatShortDuration(quota)}' : formatShortDuration(used);

/// Grade que reparte a largura em colunas de pelo menos [kFamilyCardMinWidth].
class FamilyCardGrid extends StatelessWidget {
  final List<Widget> children;
  const FamilyCardGrid({super.key, required this.children});

  @override
  Widget build(BuildContext context) {
    final gap = context.space(3);
    return LayoutBuilder(builder: (context, c) {
      final cols = ((c.maxWidth + gap) / (kFamilyCardMinWidth + gap)).floor().clamp(1, 4);
      final w = (c.maxWidth - gap * (cols - 1)) / cols;
      return Wrap(
        spacing: gap,
        runSpacing: gap,
        children: [for (final ch in children) SizedBox(width: w, child: ch)],
      );
    });
  }
}

class FamilyAvatar extends StatelessWidget {
  final String name;
  final String colorBg;
  final String colorFg;
  final double size;
  const FamilyAvatar({super.key, required this.name, required this.colorBg, required this.colorFg, this.size = 52});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Container(
      width: size,
      height: size,
      alignment: Alignment.center,
      decoration: BoxDecoration(shape: BoxShape.circle, color: _hex(colorBg, tokens.mutedBg)),
      child: Text(
        _initial(name),
        style: TextStyle(fontSize: size * 0.38, fontWeight: FontWeight.w700, color: _hex(colorFg, tokens.primary)),
      ),
    );
  }
}

class _Chip extends StatelessWidget {
  final String text;
  final Color fg;
  const _Chip({super.key, required this.text, required this.fg});

  @override
  Widget build(BuildContext context) => Container(
        padding: EdgeInsets.symmetric(horizontal: context.space(2) + 2, vertical: 3),
        decoration: BoxDecoration(color: fg.withValues(alpha: 0.16), borderRadius: BorderRadius.circular(context.tokens.radiusLg)),
        child: Text(text, style: context.text.labelSmall?.copyWith(color: fg, fontWeight: FontWeight.w600)),
      );
}

/// Faixa "n alertas novos · resumo · Ver alertas".
class FamilyAlertsBanner extends StatelessWidget {
  final int unread;
  final String summary;
  final VoidCallback onView;
  const FamilyAlertsBanner({super.key, required this.unread, required this.summary, required this.onView});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return ChronosCard(
      key: const Key('family_alerts_banner'),
      color: tokens.danger.withValues(alpha: 0.10),
      padding: EdgeInsets.symmetric(horizontal: context.space(4), vertical: context.space(3)),
      onTap: onView,
      child: Row(children: [
        Icon(Icons.notifications_active_outlined, color: tokens.danger, size: 22),
        SizedBox(width: context.space(3)),
        Expanded(
          child: Text.rich(
            TextSpan(children: [
              TextSpan(text: tr.alertasNovosBanner(unread), style: const TextStyle(fontWeight: FontWeight.w700)),
              if (summary.isNotEmpty) TextSpan(text: ' · $summary'),
            ]),
            style: context.text.bodyMedium,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        SizedBox(width: context.space(2)),
        Text(tr.verAlertas, style: context.text.bodySmall?.copyWith(color: tokens.danger)),
      ]),
    );
  }
}

/// Cartão de um dependente: avatar, resumo, selo de alertas, ícones dos aparelhos e a regra mais gasta hoje.
class FamilyPersonCard extends StatelessWidget {
  final FamilyPersonDto person;
  final int unreadAlerts;
  final VoidCallback? onTap;
  const FamilyPersonCard({super.key, required this.person, required this.unreadAlerts, this.onTap});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final top = person.rules.where((r) => r.dailyQuotaSeconds.toInt() > 0 || r.consumedTodaySeconds.toInt() > 0);
    final rule = top.isEmpty ? null : top.first;
    final id = person.personId;
    return ChronosCard(
      key: Key('family_person_card_$id'),
      padding: EdgeInsets.all(context.space(5)),
      onTap: onTap,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          FamilyAvatar(name: person.name, colorBg: person.colorBg, colorFg: person.colorFg),
          SizedBox(width: context.space(3) + 2),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(person.name,
                  style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis),
              const SizedBox(height: 3),
              Text(
                tr.pessoaResumo(person.devices.length, formatShortDuration(person.todaySeconds.toInt())),
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ]),
          ),
          SizedBox(width: context.space(2)),
          unreadAlerts > 0
              ? _Chip(key: Key('family_person_alerts_$id'), text: tr.alertasChip(unreadAlerts), fg: tokens.danger)
              : _Chip(key: Key('family_person_ok_$id'), text: tr.tudoCerto, fg: tokens.primary),
        ]),
        if (person.devices.isNotEmpty) ...[
          SizedBox(height: context.space(3) + 2),
          Wrap(spacing: context.space(2), runSpacing: context.space(2), children: [
            for (final d in person.devices)
              A11ySafeTooltip(
                message: d.name,
                child: Container(
                  key: Key('family_person_devicon_${d.deviceId}'),
                  width: 34,
                  height: 34,
                  decoration: BoxDecoration(color: tokens.mutedBg, borderRadius: BorderRadius.circular(tokens.radiusSm)),
                  child: Icon(deviceKindIcon(d.kind), size: 18, color: d.disconnected ? tokens.mutedText : tokens.primary),
                ),
              ),
          ]),
        ],
        if (rule != null) ...[
          SizedBox(height: context.space(3) + 2),
          _RuleBar(key: Key('family_person_toprule_$id'), rule: rule),
        ],
      ]),
    );
  }
}

class _RuleBar extends StatelessWidget {
  final FamilyPersonRuleDto rule;
  const _RuleBar({super.key, required this.rule});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final used = rule.consumedTodaySeconds.toInt();
    final quota = rule.dailyQuotaSeconds.toInt();
    final frac = quota > 0 ? (used / quota).clamp(0.0, 1.0) : 0.0;
    final color = frac >= 1 ? tokens.danger : (frac >= 0.75 ? tokens.warning : tokens.primary);
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      Row(children: [
        Expanded(
          child: Text(rule.displayName,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
              maxLines: 1,
              overflow: TextOverflow.ellipsis),
        ),
        SizedBox(width: context.space(2)),
        Text(familyUsageOfQuota(used, quota), style: context.text.bodySmall),
      ]),
      const SizedBox(height: 6),
      ClipRRect(
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        child: LinearProgressIndicator(value: frac, minHeight: 6, color: color, backgroundColor: tokens.border),
      ),
    ]);
  }
}

/// Cartão de responsável. [self] = este aparelho ("você").
class FamilyGuardianCard extends StatelessWidget {
  final String name;
  final String subtitle;
  final bool self;
  final String colorBg;
  final String colorFg;
  const FamilyGuardianCard({
    super.key,
    required this.name,
    required this.subtitle,
    this.self = false,
    this.colorBg = '#12322d',
    this.colorFg = '#5eead4',
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return ChronosCard(
      padding: EdgeInsets.all(context.space(4) + 2),
      child: Row(children: [
        FamilyAvatar(name: name, colorBg: colorBg, colorFg: colorFg),
        SizedBox(width: context.space(3) + 2),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text.rich(
              TextSpan(children: [
                TextSpan(text: name),
                if (self)
                  TextSpan(
                    text: ' ${tr.voceSufixo}',
                    style: TextStyle(fontWeight: FontWeight.w500, color: tokens.mutedText),
                  ),
              ]),
              style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.w700),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            const SizedBox(height: 3),
            Text(subtitle,
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                maxLines: 1,
                overflow: TextOverflow.ellipsis),
          ]),
        ),
      ]),
    );
  }
}

/// Destino do "Mover para…": id da pessoa ('' = sem pessoa) e nome.
typedef FamilyMoveTarget = ({String id, String name});

String familySeenLabel(FamilyPersonDeviceDto d) {
  if (d.disconnected) return tr.desconectado;
  final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
  final seen = d.lastSeenUtc.toInt();
  if (seen > 0 && now - seen < 120) return tr.onlineAgora;
  return seen <= 0 ? tr.vistoHa('—') : tr.vistoHa(agoLabel(seen));
}

/// Linha de um aparelho (Família → "sem pessoa" e tela Pessoa): tipo · plataforma · estado, uso de hoje,
/// renomear, endereço manual, desparear, "Mover para…"; desconectado (D2) com Reconectar/Excluir;
/// aviso de saída do modo parental; versão (VERSION-COMPAT) e tentativas de hoje.
class FamilyDeviceRow extends StatelessWidget {
  final FamilyPersonDeviceDto device;
  final ChildDeviceOverviewDto? overview;
  final List<FamilyMoveTarget> moveTargets;
  final ValueChanged<String> onMoveTo;
  final VoidCallback? onNewPerson;
  final VoidCallback? onRename;
  final VoidCallback? onEditAddress;
  final VoidCallback? onUnpair;
  final VoidCallback? onClearLeft;
  final VoidCallback onReconnect;
  final VoidCallback onDelete;
  final bool showToday;
  const FamilyDeviceRow({
    super.key,
    required this.device,
    this.overview,
    required this.moveTargets,
    required this.onMoveTo,
    this.onNewPerson,
    this.onRename,
    this.onEditAddress,
    this.onUnpair,
    this.onClearLeft,
    required this.onReconnect,
    required this.onDelete,
    this.showToday = false,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final id = device.deviceId;
    final ov = overview;
    final left = ov?.lastSyncStatus == 'left_parental';
    // Saiu do modo parental (também fica revogado): o aviso vem no lugar de "desconectado".
    final disconnected = device.disconnected && !left;
    final active = !device.disconnected && !left;
    final seen = familySeenLabel(device);
    final online = seen == tr.onlineAgora;
    final info = '${deviceKindLabel(device.kind)} · ${platformLabel(device.platform)} · ';
    return Container(
      padding: EdgeInsets.all(context.space(3)),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.border),
      ),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Container(
            width: 44,
            height: 44,
            decoration: BoxDecoration(color: tokens.cardBg, borderRadius: BorderRadius.circular(tokens.radiusSm)),
            child: Icon(deviceKindIcon(device.kind), color: active ? tokens.primary : tokens.mutedText),
          ),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Row(children: [
                Flexible(
                  child: Text(device.name.isEmpty ? id : device.name,
                      style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis),
                ),
                if (onRename != null)
                  A11ySafeTooltip(message: tr.renomearAparelho, child: IconButton(
                    key: Key('family_device_rename_$id'),
                    visualDensity: VisualDensity.compact,
                    iconSize: 15,
                    icon: const Icon(Icons.edit_outlined),
                    onPressed: onRename,
                  )),
              ]),
              const SizedBox(height: 2),
              Text.rich(
                TextSpan(children: [
                  TextSpan(text: info),
                  TextSpan(
                    text: seen,
                    style: TextStyle(
                      color: online ? tokens.success : (device.disconnected ? tokens.warning : tokens.mutedText),
                    ),
                  ),
                ]),
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
            ]),
          ),
          A11ySafeTooltip(message: tr.moverParaPessoa, child: PopupMenuButton<String>(
            key: Key('family_device_menu_$id'),
            icon: const Icon(Icons.drive_file_move_outline),
            onSelected: (v) => v == '__new__' ? onNewPerson?.call() : onMoveTo(v),
            itemBuilder: (_) => [
              for (final t in moveTargets)
                PopupMenuItem(
                  value: t.id,
                  key: Key('family_move_${id}_${t.id.isEmpty ? 'none' : t.id}'),
                  child: Text(t.name),
                ),
              if (onNewPerson != null)
                PopupMenuItem(value: '__new__', key: Key('family_move_${id}_new'), child: Text('${tr.novaPessoa}…')),
            ],
          )),
        ]),
        if (disconnected || showToday || (active && (onEditAddress != null || onUnpair != null)))
          Padding(
            padding: EdgeInsets.only(left: 44 + context.space(3), top: context.space(1)),
            child: Wrap(
              spacing: context.space(1),
              runSpacing: context.space(1),
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if (disconnected)
                  _Chip(key: Key('family_disconnected_$id'), text: tr.desconectado, fg: tokens.warning)
                else if (showToday && !left)
                  Padding(
                    padding: EdgeInsets.only(right: context.space(2)),
                    child: Text(tr.hojeUso(formatShortDuration(device.todaySeconds.toInt())),
                        style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
                  ),
                if (active && onEditAddress != null)
                  A11ySafeTooltip(message: tr.editarEnderecoManual, child: IconButton(
                    key: Key('family_edit_addr_btn_$id'),
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.edit_location_alt_outlined, size: 20),
                    onPressed: onEditAddress,
                  )),
                if (active && onUnpair != null)
                  A11ySafeTooltip(message: tr.desparearDispositivo, child: IconButton(
                    key: Key('family_unpair_btn_$id'),
                    visualDensity: VisualDensity.compact,
                    icon: Icon(Icons.link_off, size: 20, color: tokens.danger),
                    onPressed: onUnpair,
                  )),
              ],
            ),
          ),
        if (disconnected) ...[
          SizedBox(height: context.space(2)),
          Wrap(spacing: context.space(2), runSpacing: context.space(1), children: [
            OutlinedButton.icon(
              key: Key('family_reconnect_$id'),
              icon: const Icon(Icons.link, size: 18),
              label: Text(tr.reconectar),
              onPressed: onReconnect,
            ),
            TextButton.icon(
              key: Key('family_delete_device_$id'),
              icon: Icon(Icons.delete_outline, size: 18, color: tokens.danger),
              label: Text(tr.excluir, style: TextStyle(color: tokens.danger)),
              onPressed: onDelete,
            ),
          ]),
        ] else if (left) ...[
          SizedBox(height: context.space(2)),
          Container(
            key: Key('family_left_parental_banner_$id'),
            padding: EdgeInsets.all(context.space(2) + 2),
            decoration: BoxDecoration(
              color: tokens.danger.withValues(alpha: 0.12),
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: tokens.danger, width: tokens.borderWidth),
            ),
            child: Row(children: [
              Icon(Icons.warning_amber_rounded, color: tokens.danger, size: 20),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(tr.filhoSaiuDoModoParental,
                    style: context.text.bodySmall?.copyWith(color: tokens.danger, fontWeight: FontWeight.w600)),
              ),
              TextButton(key: Key('family_clear_left_$id'), onPressed: onClearLeft, child: Text(tr.removerAviso)),
            ]),
          ),
        ] else if ((ov?.lastError ?? '').isNotEmpty) ...[
          SizedBox(height: context.space(2)),
          Text(ov!.lastError!, style: context.text.bodySmall?.copyWith(color: tokens.warning)),
        ],
        if (ov != null && (ov.appVersion.isNotEmpty || ov.needsUpdate || ov.todayAttemptsCount.toInt() > 0)) ...[
          SizedBox(height: context.space(2)),
          Wrap(spacing: context.space(3), runSpacing: context.space(1), crossAxisAlignment: WrapCrossAlignment.center, children: [
            DeviceVersionLine(deviceId: id, appVersion: ov.appVersion, needsUpdate: ov.needsUpdate),
            if (ov.todayAttemptsCount.toInt() > 0)
              Text(tr.tentativasHoje(ov.todayAttemptsCount.toInt()),
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
          ]),
        ],
      ]),
    );
  }
}

/// Linha de aparelho anunciado pelo PGJ que ainda não apareceu na nuvem do responsável.
class FamilyPendingDeviceRow extends StatelessWidget {
  final String deviceId;
  final String name;
  final String kind;
  final String platform;
  const FamilyPendingDeviceRow({
    super.key,
    required this.deviceId,
    required this.name,
    required this.kind,
    required this.platform,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Container(
      key: Key('family_device_$deviceId'),
      padding: EdgeInsets.all(context.space(3)),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.border),
      ),
      child: Row(children: [
        Icon(deviceKindIcon(kind), color: tokens.mutedText),
        SizedBox(width: context.space(3)),
        Expanded(
          child: Text.rich(
            TextSpan(children: [
              TextSpan(text: name.isEmpty ? deviceId : name, style: const TextStyle(fontWeight: FontWeight.w600)),
              TextSpan(text: ' · ${tr.aguardandoAparelhoFicarOnline}', style: TextStyle(color: tokens.warning)),
            ]),
            style: context.text.bodySmall,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ]),
    );
  }
}

/// Diálogo "Nova pessoa" / "Renomear pessoa": mostra o erro do Rust sem fechar.
class FamilyPersonNameDialog extends StatefulWidget {
  final String title;
  final String initial;
  final Future<String?> Function(String name) onSave;
  const FamilyPersonNameDialog({super.key, required this.title, this.initial = '', required this.onSave});

  @override
  State<FamilyPersonNameDialog> createState() => _FamilyPersonNameDialogState();
}

class _FamilyPersonNameDialogState extends State<FamilyPersonNameDialog> {
  late final TextEditingController _ctl = TextEditingController(text: widget.initial);
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    if (_busy) return;
    setState(() => _busy = true);
    final err = await widget.onSave(_ctl.text);
    if (!mounted) return;
    if (err == null) {
      Navigator.of(context).pop(true);
    } else {
      setState(() {
        _error = err;
        _busy = false;
      });
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(widget.title),
        content: TextField(
          key: const Key('family_person_name_field'),
          controller: _ctl,
          autofocus: true,
          maxLength: 60,
          decoration: InputDecoration(labelText: tr.nomeDaPessoa, errorText: _error),
          onSubmitted: (_) => _save(),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(context).pop(false), child: Text(tr.cancelar)),
          FilledButton(key: const Key('family_person_save_btn'), onPressed: _busy ? null : _save, child: Text(tr.salvar)),
        ],
      );
}
