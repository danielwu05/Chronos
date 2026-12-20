import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'device_version_line.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';

import '../services/app_locale.dart';
import '../services/chronos_daemon_service.dart';
import '../src/rust/api/simple.dart' show ActionFeedback;
import '../src/rust/api/sync.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';
import 'family_invite.dart';

/// MULTI (M1): "Meus aparelhos" — aparelhos ligados à mesma nuvem (auto-controle), com ícone por
/// tipo, renomear, e a entrada no grupo pela senha da sincronização.
class MyDevicesView extends StatefulWidget {
  @visibleForTesting
  final Future<List<MyDeviceDto>> Function()? loadDevicesOverride;
  @visibleForTesting
  final Future<SyncGroupStatusDto> Function()? loadStatusOverride;
  @visibleForTesting
  final Future<String> Function()? loadProviderOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function(String password)? createOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function(String password)? joinOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function(String deviceId, String? name, String? kind)? labelOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function(String deviceId)? removeOverride;
  @visibleForTesting
  final Future<List<DeviceGroupRuleDto>> Function()? loadOtherRulesOverride;
  @visibleForTesting
  final Future<ActionFeedback> Function(String sourceDeviceId, String entityId)? copyOverride;

  /// Aba ativa do app e o índice desta aba: ao abrir a aba, recarrega o estado do grupo
  /// (a nuvem pode ter sido conectada em Configurações).
  /// Teste: no lugar do diálogo "Entrar na família com convite" (devolve `true` se entrou).
  final Future<bool?> Function(BuildContext context)? acceptInviteOverride;

  /// M35-MODE-RELOAD: chamado depois de entrar na família, para o app reler o modo (abas do responsável/filho).
  final FutureOr<void> Function()? onJoinedFamily;
  final ValueListenable<int>? activeTab;
  final int? tabIndex;

  const MyDevicesView({
    super.key,
    this.activeTab,
    this.tabIndex,
    this.loadDevicesOverride,
    this.loadStatusOverride,
    this.loadProviderOverride,
    this.createOverride,
    this.joinOverride,
    this.labelOverride,
    this.removeOverride,
    this.loadOtherRulesOverride,
    this.copyOverride,
    this.acceptInviteOverride,
    this.onJoinedFamily,
  });

  @override
  State<MyDevicesView> createState() => _MyDevicesViewState();
}

IconData deviceKindIcon(String kind) {
  switch (kind) {
    case 'laptop':
      return Icons.laptop_outlined;
    case 'phone':
      return Icons.smartphone_outlined;
    case 'tablet':
      return Icons.tablet_android_outlined;
    default:
      return Icons.desktop_windows_outlined;
  }
}

String deviceKindLabel(String kind) {
  switch (kind) {
    case 'laptop':
      return tr.tipoLaptop;
    case 'phone':
      return tr.tipoPhone;
    case 'tablet':
      return tr.tipoTablet;
    default:
      return tr.tipoDesktop;
  }
}

String platformLabel(String p) {
  switch (p) {
    case 'linux':
      return 'Linux';
    case 'windows':
      return 'Windows';
    case 'android':
      return 'Android';
    case 'macos':
      return 'macOS';
    default:
      return p;
  }
}

String formatShortDuration(int secs) {
  final h = secs ~/ 3600;
  final m = (secs % 3600) ~/ 60;
  if (h == 0) return '${m}min';
  return '${h}h ${m.toString().padLeft(2, '0')}min';
}

String agoLabel(int lastSeenUtc) {
  final now = DateTime.now().millisecondsSinceEpoch ~/ 1000;
  final d = (now - lastSeenUtc).clamp(0, 1 << 40);
  if (d < 3600) return '${(d ~/ 60).clamp(1, 59)} min';
  if (d < 86400) return '${d ~/ 3600} h';
  return '${d ~/ 86400} d';
}

class _MyDevicesViewState extends State<MyDevicesView> {
  List<MyDeviceDto> _devices = const [];
  List<DeviceGroupRuleDto> _otherRules = const [];
  SyncGroupStatusDto? _status;
  String _provider = '';
  bool _loading = true;
  bool _busy = false;
  String? _formError;
  final _pw1 = TextEditingController();
  final _pw2 = TextEditingController();

  @override
  void initState() {
    super.initState();
    ChronosDaemonEvents.instance.revision.addListener(_onRevisionChanged);
    widget.activeTab?.addListener(_onTabChanged);
    _loadAll();
  }

  void _onRevisionChanged() {
    unawaited(_reloadDevices());
    final s = _status;
    if (s != null && s.cloudConnected && s.joined && s.error == null) {
      unawaited(_reloadOtherRules());
    }
  }

  void _onTabChanged() {
    if (widget.activeTab?.value == widget.tabIndex) unawaited(_loadAll());
  }

  @override
  void didUpdateWidget(covariant MyDevicesView oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.activeTab != widget.activeTab) {
      oldWidget.activeTab?.removeListener(_onTabChanged);
      widget.activeTab?.addListener(_onTabChanged);
    }
    if (oldWidget.loadDevicesOverride != widget.loadDevicesOverride ||
        oldWidget.loadStatusOverride != widget.loadStatusOverride ||
        oldWidget.loadProviderOverride != widget.loadProviderOverride ||
        oldWidget.loadOtherRulesOverride != widget.loadOtherRulesOverride) {
      unawaited(_loadAll());
    }
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_onRevisionChanged);
    widget.activeTab?.removeListener(_onTabChanged);
    _pw1.dispose();
    _pw2.dispose();
    super.dispose();
  }

  Future<void> _reloadDevices() async {
    try {
      final d = await (widget.loadDevicesOverride ?? getMyDevices)();
      if (mounted) setState(() => _devices = d);
    } catch (_) {}
  }

  Future<void> _reloadOtherRules() async {
    try {
      final r = await (widget.loadOtherRulesOverride ?? getOtherDeviceRules)();
      if (mounted) setState(() => _otherRules = r);
    } catch (_) {}
  }

  Future<void> _loadAll() async {
    await _reloadDevices();
    try {
      final s = await (widget.loadStatusOverride ?? getSyncGroupStatus)();
      final p = await (widget.loadProviderOverride ?? () async => (await getCloudStatus()).providerName)();
      List<DeviceGroupRuleDto> r = const [];
      if (s.cloudConnected && s.joined && s.error == null) {
        try {
          r = await (widget.loadOtherRulesOverride ?? getOtherDeviceRules)();
        } catch (_) {}
      }
      if (mounted) {
        setState(() {
          _status = s;
          _provider = p;
          _otherRules = r;
        });
      }
    } catch (_) {}
    if (mounted) setState(() => _loading = false);
  }

  void _toast(ActionFeedback fb) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(context.feedbackSnackBar(fb.message, ok: fb.success));
  }

  Future<void> _submitGroup({required bool create}) async {
    final pw = _pw1.text;
    if (create && pw != _pw2.text) {
      setState(() => _formError = tr.senhasNaoConferem);
      return;
    }
    setState(() {
      _busy = true;
      _formError = null;
    });
    try {
      final fb = create
          ? await (widget.createOverride ?? (p) => createSyncGroup(password: p))(pw)
          : await (widget.joinOverride ?? (p) => joinSyncGroup(password: p))(pw);
      if (!mounted) return;
      if (fb.success) {
        _pw1.clear();
        _pw2.clear();
        _toast(fb);
        await _loadAll();
      } else {
        setState(() => _formError = fb.message);
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _editDevice(MyDeviceDto d) async {
    final result = await showDialog<(String, String)>(
      context: context,
      builder: (_) => _DeviceEditDialog(name: d.name, kind: d.kind.isEmpty ? 'desktop' : d.kind),
    );
    if (result == null) return;
    final (newName, kind) = result;
    final fb = await (widget.labelOverride ??
        (id, n, k) => labelDevice(deviceId: id, name: n, kind: k))(
      d.deviceId,
      newName == d.name ? null : newName,
      kind == d.kind ? null : kind,
    );
    _toast(fb);
    await _reloadDevices();
  }

  Future<void> _removeDevice(MyDeviceDto d) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        key: const Key('device_remove_dialog'),
        title: Text(tr.removerDaLista),
        content: Text(tr.removerAparelhoConfirmar(d.name)),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
          FilledButton(
            key: const Key('remove_device_confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    final fb = await (widget.removeOverride ?? (id) => removeMyDevice(deviceId: id))(d.deviceId);
    _toast(fb);
    if (fb.success) await _reloadDevices();
  }

  Future<void> _copyRule(DeviceGroupRuleDto r) async {
    setState(() => _busy = true);
    try {
      final fb = await (widget.copyOverride ??
          (src, eid) => copyRuleToThisDevice(sourceDeviceId: src, entityId: eid))(
        r.sourceDeviceId,
        r.entityId,
      );
      if (!mounted) return;
      _toast(fb);
      if (fb.success) {
        await _reloadOtherRules();
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    if (_loading) return const Center(child: CircularProgressIndicator());
    final status = _status;
    return RefreshIndicator(
      onRefresh: _loadAll,
      child: ListView(
        padding: EdgeInsets.all(context.space(5)),
        children: [
          Text(tr.meusAparelhosTitulo,
              style: context.text.headlineSmall?.copyWith(fontWeight: FontWeight.bold)),
          if (_provider.isNotEmpty) ...[
            SizedBox(height: context.space(1)),
            Text(tr.meusAparelhosSubtitulo(_provider),
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
          ],
          SizedBox(height: context.space(3)),
          // MULTI M3-4: este aparelho entra na família de um responsável pelo convite (link + código).
          Align(
            alignment: Alignment.centerLeft,
            child: OutlinedButton.icon(
              key: const Key('my_devices_accept_invite_btn'),
              icon: const Icon(Icons.family_restroom, size: 18),
              label: Text(tr.entrarComConvite),
              onPressed: () async {
                final joined = await (widget.acceptInviteOverride?.call(context) ??
                    FamilyAcceptInviteDialog.show(context, isAndroid: defaultTargetPlatform == TargetPlatform.android));
                if (joined == true && context.mounted) {
                  ScaffoldMessenger.maybeOf(context)?.showSnackBar(SnackBar(content: Text(tr.conviteEntrou)));
                  if (widget.onJoinedFamily != null) {
                    await widget.onJoinedFamily!();
                  } else {
                    await _loadAll();
                  }
                }
              },
            ),
          ),
          SizedBox(height: context.space(4)),
          if (status != null && _needsGroupCard(status)) ...[
            _buildGroupCard(context, status),
            SizedBox(height: context.space(4)),
          ],
          Text(tr.aparelhosCount(_devices.length),
              style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold)),
          SizedBox(height: context.space(3)),
          LayoutBuilder(
            builder: (context, c) {
              final cols = (c.maxWidth / 260).floor().clamp(1, 4);
              final w = (c.maxWidth - (cols - 1) * context.space(3)) / cols;
              return Wrap(
                spacing: context.space(3),
                runSpacing: context.space(3),
                children: [for (final d in _devices) SizedBox(width: w, child: _deviceCard(context, d))],
              );
            },
          ),
          if (status != null &&
              status.cloudConnected &&
              status.joined &&
              status.cloudHasGroup &&
              status.error == null) ...[
            SizedBox(height: context.space(5)),
            _buildOtherRulesSection(context),
          ],
        ],
      ),
    );
  }

  Widget _buildOtherRulesSection(BuildContext context) {
    final tokens = context.tokens;
    final hasOtherDevices = _devices.any((d) => !d.isThis);
    if (!hasOtherDevices && _otherRules.isEmpty) {
      return ChronosCard(
        key: const Key('my_devices_no_other_devices'),
        padding: EdgeInsets.all(context.space(4)),
        child: Row(
          children: [
            Icon(Icons.devices_other_outlined, color: tokens.mutedText),
            SizedBox(width: context.space(3)),
            Expanded(child: Text(tr.semOutrosAparelhos, style: context.text.bodyMedium)),
          ],
        ),
      );
    }

    final byId = {for (final d in _devices) d.deviceId: d};
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(tr.gruposDeOutrosAparelhos,
            style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold)),
        SizedBox(height: context.space(3)),
        if (_otherRules.isEmpty)
          ChronosCard(
            padding: EdgeInsets.all(context.space(4)),
            child: Text(tr.semGruposNosOutrosAparelhos,
                style: context.text.bodyMedium?.copyWith(color: tokens.mutedText)),
          )
        else
          Column(
            children: [
              for (var i = 0; i < _otherRules.length; i++) ...[
                if (i > 0) SizedBox(height: context.space(2)),
                _otherRuleCard(context, _otherRules[i], byId[_otherRules[i].sourceDeviceId]),
              ],
            ],
          ),
      ],
    );
  }

  Widget _otherRuleCard(BuildContext context, DeviceGroupRuleDto r, MyDeviceDto? src) {
    final tokens = context.tokens;
    final srcName = src?.name ?? r.sourceDeviceId;
    final quotaText = r.isBlockedCompletely
        ? tr.bloqueioTotal
        : tr.cotaDiariaCurta(formatShortDuration(r.dailyQuotaSeconds.toInt()));
    return ChronosCard(
      padding: EdgeInsets.all(context.space(4)),
      child: Row(
        children: [
          Container(
            width: 40,
            height: 40,
            decoration: BoxDecoration(
              color: tokens.accent.withValues(alpha: 0.12),
              borderRadius: BorderRadius.circular(tokens.radiusMd),
            ),
            child: Icon(deviceKindIcon(src?.kind ?? ''), color: tokens.accent),
          ),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(r.displayName,
                    overflow: TextOverflow.ellipsis,
                    style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold)),
                SizedBox(height: 2),
                Text('${tr.noAparelhoOrigem(srcName)} · $quotaText',
                    overflow: TextOverflow.ellipsis,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
              ],
            ),
          ),
          SizedBox(width: context.space(3)),
          if (r.alreadyOnThisDevice)
            OutlinedButton(
              key: Key('copy_rule_${r.sourceDeviceId}_${r.entityId}'),
              onPressed: null,
              child: Text(tr.jaNesteAparelho),
            )
          else
            FilledButton.tonal(
              key: Key('copy_rule_${r.sourceDeviceId}_${r.entityId}'),
              onPressed: _busy ? null : () => unawaited(_copyRule(r)),
              child: Text(tr.copiarParaEsteAparelho),
            ),
        ],
      ),
    );
  }

  Widget _deviceCard(BuildContext context, MyDeviceDto d) {
    final tokens = context.tokens;
    final statusColor = d.online ? tokens.success : tokens.mutedText;
    return ChronosCard(
      key: Key('my_device_${d.deviceId}'),
      padding: EdgeInsets.all(context.space(4)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 44,
                height: 44,
                decoration: BoxDecoration(
                  color: tokens.accent.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(tokens.radiusMd),
                ),
                child: Icon(deviceKindIcon(d.kind), color: tokens.accent, semanticLabel: deviceKindLabel(d.kind)),
              ),
              const Spacer(),
              if (d.isThis)
                Container(
                  padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: 3),
                  decoration: BoxDecoration(
                    color: tokens.accent.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(tokens.radiusLg * 4),
                  ),
                  child: Text(tr.esteAparelho,
                      style: context.text.labelSmall?.copyWith(color: tokens.accent, fontWeight: FontWeight.w600)),
                ),
            ],
          ),
          SizedBox(height: context.space(3)),
          Row(
            children: [
              Flexible(
                child: Text(d.name,
                    overflow: TextOverflow.ellipsis,
                    style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold)),
              ),
              A11ySafeTooltip(
                message: tr.renomearAparelho,
                child: IconButton(
                  key: Key('rename_device_${d.deviceId}'),
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.edit_outlined, size: 18),
                  onPressed: () => _editDevice(d),
                ),
              ),
              if (!d.isThis)
                A11ySafeTooltip(
                  message: tr.removerDaLista,
                  child: IconButton(
                    key: Key('remove_device_${d.deviceId}'),
                    visualDensity: VisualDensity.compact,
                    icon: Icon(Icons.delete_outline, size: 18, color: tokens.mutedText),
                    onPressed: () => _removeDevice(d),
                  ),
                ),
            ],
          ),
          Text('${deviceKindLabel(d.kind)} · ${platformLabel(d.platform)}',
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
          SizedBox(height: context.space(1)),
          DeviceVersionLine(deviceId: d.deviceId, appVersion: d.appVersion, needsUpdate: d.needsUpdate),
          SizedBox(height: context.space(3)),
          Row(
            children: [
              Icon(Icons.circle, size: 9, color: statusColor),
              SizedBox(width: context.space(1)),
              Expanded(
                child: Text(d.online ? tr.onlineAgora : tr.vistoHa(agoLabel(d.lastSeenUtc.toInt())),
                    style: context.text.bodySmall?.copyWith(color: statusColor)),
              ),
              Text(tr.hojeUso(formatShortDuration(d.todaySeconds.toInt())),
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
            ],
          ),
        ],
      ),
    );
  }

  /// Mostra o cartão quando este aparelho ainda não entrou no grupo, ou quando já entrou mas a nuvem
  /// conectada não tem o grupo (pasta apagada ou outra conta): sem isso, outro aparelho criaria um
  /// grupo novo com outra chave e os dois nunca se veriam.
  /// M34-GROUP-BANNER: na família (modo parental) a chave do grupo vem do responsável (convite/pareamento) e a nuvem
  /// não guarda a chave por senha: "recriar o grupo" aqui seria falso alarme e trocaria a chave da família.
  static bool _needsGroupCard(SyncGroupStatusDto s) =>
      !s.joined || (!s.isParental && s.cloudConnected && s.error == null && !s.cloudHasGroup);

  Widget _buildGroupCard(BuildContext context, SyncGroupStatusDto s) {
    final tokens = context.tokens;
    if (!s.cloudConnected) {
      return ChronosCard(
        key: const Key('my_devices_no_cloud'),
        padding: EdgeInsets.all(context.space(4)),
        child: Row(
          children: [
            Icon(Icons.cloud_off_outlined, color: tokens.mutedText),
            SizedBox(width: context.space(3)),
            Expanded(child: Text(tr.meusAparelhosSemNuvem, style: context.text.bodyMedium)),
          ],
        ),
      );
    }
    if (s.error != null) {
      return ChronosCard(
        padding: EdgeInsets.all(context.space(4)),
        child: Text(s.error!, style: context.text.bodyMedium?.copyWith(color: tokens.danger)),
      );
    }
    final create = !s.cloudHasGroup;
    final recreate = create && s.joined;
    return ChronosCard(
      key: Key(create ? 'my_devices_create_group' : 'my_devices_join_group'),
      padding: EdgeInsets.all(context.space(5)),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
                recreate
                    ? tr.meusAparelhosRecriarTitulo
                    : (create ? tr.meusAparelhosCriarTitulo : tr.meusAparelhosEntrarTitulo),
                style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold)),
            SizedBox(height: context.space(1)),
            Text(
                recreate
                    ? tr.meusAparelhosRecriarDesc
                    : (create ? tr.meusAparelhosCriarDesc : tr.meusAparelhosEntrarDesc),
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
            SizedBox(height: context.space(3)),
            TextField(
              key: const Key('sync_password_field'),
              controller: _pw1,
              obscureText: true,
              enabled: !_busy,
              decoration: InputDecoration(labelText: tr.senhaSincronizacao),
              onSubmitted: create ? null : (_) => _submitGroup(create: false),
            ),
            if (create) ...[
              SizedBox(height: context.space(2)),
              TextField(
                key: const Key('sync_password_confirm_field'),
                controller: _pw2,
                obscureText: true,
                enabled: !_busy,
                decoration: InputDecoration(labelText: tr.confirmarSenha),
                onSubmitted: (_) => _submitGroup(create: true),
              ),
            ],
            if (_formError != null) ...[
              SizedBox(height: context.space(2)),
              Text(_formError!, style: context.text.bodySmall?.copyWith(color: tokens.danger)),
            ],
            SizedBox(height: context.space(3)),
            FilledButton(
              key: const Key('sync_group_submit'),
              onPressed: _busy ? null : () => unawaited(_submitGroup(create: create)),
              child: Text(recreate ? tr.recriarGrupo : (create ? tr.criarGrupo : tr.entrarNoGrupo)),
            ),
          ],
        ),
      ),
    );
  }
}

/// Diálogo de renomear/trocar o tipo (dono do próprio campo de texto).
class _DeviceEditDialog extends StatefulWidget {
  final String name;
  final String kind;
  const _DeviceEditDialog({required this.name, required this.kind});

  @override
  State<_DeviceEditDialog> createState() => _DeviceEditDialogState();
}

class _DeviceEditDialogState extends State<_DeviceEditDialog> {
  late final TextEditingController _name = TextEditingController(text: widget.name);
  late String _kind = widget.kind;

  @override
  void initState() {
    super.initState();
    _name.addListener(_onNameChanged);
  }

  void _onNameChanged() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    _name.removeListener(_onNameChanged);
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      key: const Key('device_edit_dialog'),
      title: Text(tr.renomearAparelho),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 380),
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextField(
                key: const Key('device_edit_name'),
                controller: _name,
                autofocus: true,
                maxLength: 60,
                decoration: InputDecoration(labelText: tr.nomeDoAparelho),
              ),
              SizedBox(height: context.space(2)),
              Text(tr.tipoDoAparelho, style: context.text.labelLarge),
              SizedBox(height: context.space(1)),
              Wrap(
                spacing: context.space(2),
                runSpacing: context.space(2),
                children: [
                  for (final k in const ['desktop', 'laptop', 'phone', 'tablet'])
                    ChoiceChip(
                      key: Key('device_kind_$k'),
                      avatar: Icon(deviceKindIcon(k), size: 18),
                      label: Text(deviceKindLabel(k)),
                      selected: _kind == k,
                      onSelected: (_) => setState(() => _kind = k),
                    ),
                ],
              ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: Text(tr.cancelar)),
        FilledButton(
          key: const Key('device_edit_save'),
          onPressed: _name.text.trim().isEmpty
              ? null
              : () {
                  final n = _name.text.trim();
                  if (n.isEmpty) return;
                  Navigator.pop(context, (n, _kind));
                },
          child: Text(tr.salvar),
        ),
      ],
    );
  }
}
