// MULTI M3-3: tela "Pessoa" (esboço "Pessoa: aparelhos e regras", 30/11).
import 'package:flutter/material.dart';

import '../services/app_locale.dart';
import '../services/chronos_daemon_service.dart';
import '../src/rust/api/people.dart';
import '../src/rust/api/simple.dart' show ActionFeedback;
import '../src/rust/api/sync.dart';
import '../theme/theme_context.dart';
import 'a11y_safe_tooltip.dart';
import 'chronos_card.dart';
import 'family_people.dart';
import 'my_devices_view.dart' show formatShortDuration;

/// Ações que a tela Pessoa pede à Família (diálogos que já existem lá).
class FamilyPersonActions {
  final Future<void> Function(String deviceId) editAddress;
  final Future<void> Function(String deviceId) unpair;
  final Future<void> Function(String deviceId) clearLeft;
  final Future<void> Function(FamilyPersonDeviceDto device) deleteDevice;
  final Future<void> Function(FamilyPersonDto person) addDevice;
  final Future<void> Function(FamilyPersonDto person) newRule;
  final Future<void> Function(String entityId) editRule;
  final void Function(ActionFeedback fb) showFeedback;
  const FamilyPersonActions({
    required this.editAddress,
    required this.unpair,
    required this.clearLeft,
    required this.deleteDevice,
    required this.addDevice,
    required this.newRule,
    required this.editRule,
    required this.showFeedback,
  });
}

class FamilyPersonView extends StatefulWidget {
  final String personId;
  final FamilyPersonActions actions;
  const FamilyPersonView({super.key, required this.personId, required this.actions});

  @override
  State<FamilyPersonView> createState() => _FamilyPersonViewState();
}

class _FamilyPersonViewState extends State<FamilyPersonView> {
  FamilyPeopleDto? _all;
  Map<String, ChildDeviceOverviewDto> _overview = const {};
  bool _gone = false;

  @override
  void initState() {
    super.initState();
    ChronosDaemonEvents.instance.revision.addListener(_reload);
    _reload();
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_reload);
    super.dispose();
  }

  Future<void> _reload() async {
    FamilyPeopleDto all;
    try {
      all = await getFamilyPeople();
    } catch (_) {
      all = FamilyPeopleDto(people: const [], unassigned: const [], guardians: const [], error: tr.naoFoiPossivelCarregarPessoas);
    }
    Map<String, ChildDeviceOverviewDto> ov = const {};
    try {
      ov = {for (final c in await getFamilyChildrenOverview()) c.deviceId: c};
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _all = all;
      _overview = ov;
    });
    if (all.error == null && !all.people.any((p) => p.personId == widget.personId) && !_gone) {
      _gone = true;
      Navigator.of(context).maybePop();
    }
  }

  FamilyPersonDto? get _person {
    final all = _all;
    if (all == null) return null;
    for (final p in all.people) {
      if (p.personId == widget.personId) return p;
    }
    return null;
  }

  Future<void> _after(Future<void> f) async {
    await f;
    await _reload();
  }

  Future<void> _rename(FamilyPersonDto p) async {
    await showDialog<bool>(
      context: context,
      builder: (_) => FamilyPersonNameDialog(
        title: tr.renomearPessoa,
        initial: p.name,
        onSave: (name) async {
          final fb = await renameFamilyPerson(personId: p.personId, name: name);
          return fb.success ? null : fb.message;
        },
      ),
    );
    await _reload();
  }

  Future<void> _renameDevice(FamilyPersonDeviceDto d) async {
    final name = await showDialog<String>(context: context, builder: (_) => _DeviceNameDialog(initial: d.name));
    if (name == null || name.trim().isEmpty || name.trim() == d.name) return;
    final fb = await labelDevice(deviceId: d.deviceId, name: name.trim());
    if (!fb.success) widget.actions.showFeedback(fb);
    await _reload();
  }

  Future<void> _move(String deviceId, String personId) async {
    final fb = await assignDeviceToPerson(deviceId: deviceId, personId: personId);
    if (!fb.success) widget.actions.showFeedback(fb);
    await _reload();
  }

  Future<void> _deletePerson(FamilyPersonDto p) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.excluirPessoa),
        content: Text(tr.excluirPessoaConfirmar(p.name)),
        actions: [
          TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: Text(tr.cancelar)),
          FilledButton(
            key: const Key('family_person_delete_confirm'),
            style: FilledButton.styleFrom(backgroundColor: ctx.tokens.danger, foregroundColor: ctx.tokens.onDanger),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(tr.excluir),
          ),
        ],
      ),
    );
    if (ok != true) return;
    final fb = await deleteFamilyPerson(personId: p.personId);
    widget.actions.showFeedback(fb);
    if (fb.success && mounted) {
      _gone = true;
      Navigator.of(context).maybePop();
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final p = _person;
    final all = _all;
    Widget body;
    if (all == null) {
      body = const Center(child: CircularProgressIndicator());
    } else if (p == null) {
      body = Center(child: Text(all.error ?? tr.naoFoiPossivelCarregarPessoas));
    } else {
      body = _buildBody(context, p, all);
    }
    return Scaffold(
      key: Key('family_person_view_${widget.personId}'),
      backgroundColor: tokens.background,
      body: SafeArea(child: body),
    );
  }

  Widget _buildBody(BuildContext context, FamilyPersonDto p, FamilyPeopleDto all) {
    final tokens = context.tokens;
    final active = p.devices.where((d) => !d.disconnected).toList();
    final names = {for (final d in p.devices) d.deviceId: d.name.isEmpty ? d.deviceId : d.name};
    final targets = <FamilyMoveTarget>[
      for (final o in all.people.where((o) => o.personId != p.personId && o.role == 'DEPENDENTE'))
        (id: o.personId, name: o.name),
      (id: '', name: tr.semPessoa),
    ];

    final devicesCard = ChronosCard(
      padding: EdgeInsets.all(context.space(5)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text(tr.aparelhosDaPessoa, style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.w600)),
        SizedBox(height: context.space(3) + 2),
        if (p.devices.isEmpty)
          Text(tr.nenhumAparelhoDaPessoa, style: context.text.bodyMedium?.copyWith(color: tokens.mutedText))
        else
          for (final d in p.devices) ...[
            FamilyDeviceRow(
              key: Key('family_device_row_${d.deviceId}'),
              device: d,
              overview: _overview[d.deviceId],
              moveTargets: targets,
              showToday: true,
              onMoveTo: (pid) => _move(d.deviceId, pid),
              onRename: () => _renameDevice(d),
              onEditAddress: () => _after(widget.actions.editAddress(d.deviceId)),
              onUnpair: () => _after(widget.actions.unpair(d.deviceId)),
              onClearLeft: () => _after(widget.actions.clearLeft(d.deviceId)),
              onReconnect: () => _after(widget.actions.addDevice(p)),
              onDelete: () => _after(widget.actions.deleteDevice(d)),
            ),
            SizedBox(height: context.space(2) + 2),
          ],
      ]),
    );

    final rulesCard = ChronosCard(
      padding: EdgeInsets.all(context.space(5)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text(tr.regrasDe(p.name), style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.w600)),
        SizedBox(height: context.space(3) + 2),
        if (p.rules.isEmpty)
          Text(tr.nenhumaRegraDaPessoa(p.name), style: context.text.bodyMedium?.copyWith(color: tokens.mutedText))
        else
          for (final r in p.rules) ...[
            _PersonRuleTile(
              rule: r,
              deviceNames: names,
              onEdit: () => _after(widget.actions.editRule(r.entityId)),
            ),
            SizedBox(height: context.space(2) + 2),
          ],
      ]),
    );

    return LayoutBuilder(builder: (context, viewport) {
      final narrow = viewport.maxWidth < 720;
      return _buildList(context, narrow, p, devicesCard, rulesCard, active);
    });
  }

  Widget _buildList(
    BuildContext context,
    bool narrow,
    FamilyPersonDto p,
    Widget devicesCard,
    Widget rulesCard,
    List<FamilyPersonDeviceDto> active,
  ) {
    final tokens = context.tokens;
    return ListView(
      padding: EdgeInsets.fromLTRB(context.space(narrow ? 4 : 8), context.space(6), context.space(narrow ? 4 : 8), context.space(8)),
      children: [
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            key: const Key('family_person_back_btn'),
            icon: const Icon(Icons.chevron_left),
            label: Text(tr.familiaTituloPessoas),
            onPressed: () => Navigator.of(context).maybePop(),
          ),
        ),
        SizedBox(height: context.space(4)),
        LayoutBuilder(builder: (context, c) {
          final identity = Row(children: [
            FamilyAvatar(name: p.name, colorBg: p.colorBg, colorFg: p.colorFg, size: 64),
            SizedBox(width: context.space(4)),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Row(children: [
                  Flexible(
                    child: Text(p.name,
                        style: context.text.headlineSmall?.copyWith(fontWeight: FontWeight.w700),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis),
                  ),
                  A11ySafeTooltip(message: tr.renomearPessoa, child: IconButton(
                    key: const Key('family_person_rename_btn'),
                    iconSize: 17,
                    icon: const Icon(Icons.edit_outlined),
                    onPressed: () => _rename(p),
                  )),
                  PopupMenuButton<String>(
                    key: const Key('family_person_menu'),
                    icon: const Icon(Icons.more_vert),
                    onSelected: (_) => _deletePerson(p),
                    itemBuilder: (_) => [
                      PopupMenuItem(
                        value: 'delete',
                        key: const Key('family_person_delete'),
                        child: Text(tr.excluirPessoa, style: TextStyle(color: tokens.danger)),
                      ),
                    ],
                  ),
                ]),
                Text(
                  '${tr.papelDependente} · ${tr.pessoaResumo(p.devices.length, formatShortDuration(p.todaySeconds.toInt()))}',
                  style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                ),
              ]),
            ),
          ]);
          final buttons = Wrap(spacing: context.space(2) + 2, runSpacing: context.space(2), children: [
            OutlinedButton.icon(
              key: const Key('family_person_add_device_btn'),
              icon: const Icon(Icons.add, size: 18),
              label: Text(tr.adicionarAparelhoDe(p.name)),
              onPressed: () => _after(widget.actions.addDevice(p)),
            ),
            FilledButton(
              key: const Key('family_person_new_rule_btn'),
              onPressed: active.isEmpty ? null : () => _after(widget.actions.newRule(p)),
              child: Text(tr.novaRegraPara(p.name)),
            ),
          ]);
          if (c.maxWidth < 900) {
            return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              identity,
              SizedBox(height: context.space(4)),
              buttons,
            ]);
          }
          return Row(children: [
            Expanded(child: identity),
            SizedBox(width: context.space(4)),
            buttons,
          ]);
        }),
        SizedBox(height: context.space(6)),
        if (narrow) ...[
          devicesCard,
          SizedBox(height: context.space(5)),
          rulesCard,
        ] else
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Expanded(flex: 10, child: devicesCard),
            SizedBox(width: context.space(5)),
            Expanded(flex: 13, child: rulesCard),
          ]),
      ],
    );
  }
}

class _PersonRuleTile extends StatelessWidget {
  final FamilyPersonRuleDto rule;
  final Map<String, String> deviceNames;
  final VoidCallback onEdit;
  const _PersonRuleTile({required this.rule, required this.deviceNames, required this.onEdit});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final used = rule.consumedTodaySeconds.toInt();
    final quota = rule.dailyQuotaSeconds.toInt();
    final frac = rule.isBlockedCompletely ? 1.0 : (quota > 0 ? (used / quota).clamp(0.0, 1.0) : 0.0);
    final color = frac >= 1 ? tokens.danger : (frac >= 0.75 ? tokens.warning : tokens.primary);
    return Container(
      key: Key('family_person_rule_${rule.entityId}'),
      padding: EdgeInsets.all(context.space(3) + 2),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.border),
      ),
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Row(children: [
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(rule.displayName,
                  style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w700),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis),
              if (rule.createdBy.isNotEmpty)
                Text(tr.criadaPor(rule.createdBy), style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
            ]),
          ),
          Text(rule.isBlockedCompletely ? tr.bloqueioTotal : familyUsageOfQuota(used, quota),
              style: context.text.bodySmall),
          A11ySafeTooltip(message: tr.editarGrupo, child: IconButton(
            key: Key('family_person_rule_edit_${rule.entityId}'),
            iconSize: 16,
            icon: const Icon(Icons.edit_outlined),
            onPressed: onEdit,
          )),
        ]),
        SizedBox(height: context.space(2)),
        ClipRRect(
          borderRadius: BorderRadius.circular(tokens.radiusSm),
          child: LinearProgressIndicator(value: frac, minHeight: 6, color: color, backgroundColor: tokens.border),
        ),
        SizedBox(height: context.space(2) + 2),
        Wrap(spacing: 6, runSpacing: 6, children: [
          for (final id in rule.onDeviceIds)
            Container(
              key: Key('family_rule_chip_${rule.entityId}_$id'),
              padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 3),
              decoration: BoxDecoration(color: tokens.cardBg, borderRadius: BorderRadius.circular(tokens.radiusLg)),
              child: Text(deviceNames[id] ?? id, style: context.text.labelSmall),
            ),
        ]),
      ]),
    );
  }
}

/// Dono do próprio campo: o controlador só é descartado quando o diálogo sai da árvore (não durante a animação).
class _DeviceNameDialog extends StatefulWidget {
  final String initial;
  const _DeviceNameDialog({required this.initial});

  @override
  State<_DeviceNameDialog> createState() => _DeviceNameDialogState();
}

class _DeviceNameDialogState extends State<_DeviceNameDialog> {
  late final TextEditingController _ctl = TextEditingController(text: widget.initial);

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
        title: Text(tr.renomearAparelho),
        content: TextField(
          key: const Key('family_device_name_field'),
          controller: _ctl,
          autofocus: true,
          maxLength: 60,
          decoration: InputDecoration(labelText: tr.nomeDoAparelho),
          onSubmitted: (v) => Navigator.of(context).pop(v),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(context).pop(), child: Text(tr.cancelar)),
          FilledButton(
            key: const Key('family_device_name_save'),
            onPressed: () => Navigator.of(context).pop(_ctl.text),
            child: Text(tr.salvar),
          ),
        ],
      );
}
