import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show PlatformInt64Util;
import 'family_people.dart';
import 'family_invite.dart';
import 'family_person_view.dart';
import 'my_devices_view.dart' show deviceKindLabel;
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';

import '../services/app_locale.dart';
import '../services/chronos_daemon_service.dart';
import '../src/rust/api/simple.dart' hide formatLockedTs, lockedDayStartUtc;
import '../src/rust/api/people.dart';
import '../src/rust/api/sync.dart';
import '../theme/theme_context.dart';
import 'add_block_dialog.dart';
import 'chronos_card.dart';
import 'family_alerts_section.dart';
import 'qr_scanner_dialog.dart';

/// Tela "Família" exibida no modo Parental quando este dispositivo é o Responsável (`PARENT`).
///
/// Mostra a lista de dispositivos do(a) filho(a) pareados, último contato, uso de hoje por
/// regra, gerenciamento de regras parentais, endereço manual (`ip:porta`), sincronização
/// imediata e despareamento com rotação da chave do grupo.
class FamilyView extends StatefulWidget {
  final VoidCallback? onRulesUpdated;

  /// M3-5c: depois de "Sair da família" dar certo, o app volta ao início.
  final FutureOr<void> Function()? onLeftFamily;

  @visibleForTesting
  final bool? isAndroidOverride;

  const FamilyView({
    super.key,
    this.onRulesUpdated,
    this.onLeftFamily,
    this.isAndroidOverride,
  });

  @override
  State<FamilyView> createState() => _FamilyViewState();
}

class _FamilyViewState extends State<FamilyView> {
  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;

  bool _loading = true;
  bool _syncing = false;
  List<ChildDeviceOverviewDto> _children = const [];
  List<FamilyDeviceGroupDto> _deviceGroups = const [];
  List<RuleItemDto> _rules = const [];
  String? _selectedChildIdForApps;
  // MULTI M3-2: pessoas da família.
  FamilyPeopleDto _people = const FamilyPeopleDto(people: [], unassigned: [], guardians: [], error: null);
  bool _canLeave = false;
  String? _peopleError;
  List<ParentalAlertDto> _unreadAlerts = const [];
  MyDeviceDto? _thisDevice;
  String _cloudProvider = '';
  // MULTI M3-4: pedidos para entrar (convite por link + código).
  List<FamilyJoinRequestDto> _joinRequests = const [];
  final GlobalKey _alertsKey = GlobalKey();

  @override
  void initState() {
    super.initState();
    ChronosDaemonEvents.instance.revision.addListener(_onExternalStateChanged);
    _loadAll();
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_onExternalStateChanged);
    super.dispose();
  }

  void _onExternalStateChanged() {
    if (!mounted) return;
    _loadAll();
  }

  /// Uma chamada da ponte que falhe (inclusive de forma síncrona) não derruba a carga da tela inteira.
  static Future<T> _safe<T>(Future<T> Function() call, T Function(Object e) fallback) async {
    try {
      return await call();
    } catch (e) {
      return fallback(e);
    }
  }

  Future<void> _loadAll() async {
    try {
      final results = await Future.wait<dynamic>([
        _safe(getPendingFamilyJoinRequests, (_) => const <FamilyJoinRequestDto>[]), // [0] M3-4
        getFamilyChildrenOverview(),
        getAllRules(),
        getFamilyDeviceGroups().catchError((_) => const <FamilyDeviceGroupDto>[]),
        _safe(getFamilyPeople, (Object e) => FamilyPeopleDto(people: const [], unassigned: const [], guardians: const [], error: '$e')),
        _safe(() => getParentalAlerts(limit: 200), (_) => const <ParentalAlertDto>[]),
        _safe(getMyDevices, (_) => const <MyDeviceDto>[]),
        _safe(() async {
          final c = await getCloudStatus();
          return c.connected ? c.providerName : '';
        }, (_) => ''),
        _safe(canLeaveFamily, (_) => false), // [8] M3-5c
      ]);
      if (!mounted) return;
      final children = results[1] as List<ChildDeviceOverviewDto>;
      final activeChildren = children
          .where((c) => c.lastSyncStatus != 'left_parental')
          .toList();
      final allRules = results[2] as List<RuleItemDto>;
      final parentalRules = allRules
          .where((r) => r.mode.toUpperCase() == 'PARENTAL')
          .toList();
      setState(() {
        _children = children;
        _rules = parentalRules;
        _deviceGroups = results[3] as List<FamilyDeviceGroupDto>;
        _people = results[4] as FamilyPeopleDto;
        _peopleError = _people.error;
        _unreadAlerts = (results[5] as List<ParentalAlertDto>).where((a) => a.unread).toList();
        final mine = (results[6] as List<MyDeviceDto>).where((d) => d.isThis);
        _thisDevice = mine.isEmpty ? null : mine.first;
        _cloudProvider = results[7] as String;
        _joinRequests = results[0] as List<FamilyJoinRequestDto>;
        _canLeave = results[8] as bool;
        if (_selectedChildIdForApps == null ||
            !activeChildren.any((c) => c.deviceId == _selectedChildIdForApps)) {
          _selectedChildIdForApps =
              activeChildren.isNotEmpty ? activeChildren.first.deviceId : null;
        }
        _loading = false;
      });
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _showFeedback(ActionFeedback fb) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(context.feedbackSnackBar(fb.message, ok: fb.success));
  }

  Future<void> _runSyncNow() async {
    if (_syncing) return;
    setState(() => _syncing = true);
    try {
      final res = await syncNow();
      await _loadAll();
      if (!mounted) return;
      _showFeedback(res);
    } finally {
      if (mounted) setState(() => _syncing = false);
    }
  }

  ChildDeviceOverviewDto? _childById(String deviceId) {
    for (final c in _children) {
      if (c.deviceId == deviceId) return c;
    }
    return null;
  }

  Future<void> _editManualAddress(String deviceId) async {
    final updated = await showDialog<String>(
      context: context,
      builder: (_) => _EditManualAddressDialog(
        deviceId: deviceId,
        initialAddress: _childById(deviceId)?.peerAddr ?? '',
      ),
    );
    if (updated == null) return;
    final res = await updatePairedDeviceAddress(
      deviceId: deviceId,
      address: updated,
    );
    _showFeedback(res);
    if (res.success) {
      await _runSyncNow();
    }
  }

  Future<void> _clearLeftParental(String deviceId) async {
    final res = await unpairDevice(deviceId: deviceId, guardianPassword: null);
    _showFeedback(res);
    await _loadAll();
    widget.onRulesUpdated?.call();
  }

  Future<void> _confirmUnpair(String deviceId) async {
    final tokens = context.tokens;
    final child = _childById(deviceId);
    final name = (child?.displayName.isNotEmpty ?? false) ? child!.displayName : _deviceName(deviceId);
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.desparearConfirmarTitulo),
        content: Text(
          '$name\n\n${tr.desparearFilhoConfirmarDesc}',
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            key: Key('family_confirm_unpair_$deviceId'),
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(tr.desparearDispositivo),
          ),
        ],
      ),
    );
    if (confirmed != true) return;
    final res = await unpairDevice(deviceId: deviceId, guardianPassword: null);
    _showFeedback(res);
    await _loadAll();
    widget.onRulesUpdated?.call();
  }

  List<({String id, String name})> get _dependents => [
        for (final p in _people.people)
          if (p.role == 'DEPENDENTE') (id: p.personId, name: p.name),
      ];

  /// M3-4: convite por link + código (a LAN continua como alternativa dentro do diálogo).
  Future<void> _openInviteDialog([String? personId]) async {
    final ok = await FamilyInviteDialog.show(
      context,
      dependents: _dependents,
      initialPersonId: personId,
      onPairLocal: _openPairAnotherDialog,
    );
    if (ok == true) await _loadAll();
  }

  Future<void> _openJoinRequest(FamilyJoinRequestDto r) async {
    final approved = await showFamilyJoinRequestDialog(context, r);
    if (approved == null) return;
    _showFeedback(ActionFeedback(
      success: true,
      message: approved ? tr.conviteAprovado(r.displayName) : tr.conviteRecusado,
    ));
    await _loadAll();
  }

  Future<void> _openPairAnotherDialog() async {
    final pairedFb = await showDialog<ActionFeedback>(
      context: context,
      builder: (_) => _PairAnotherDialog(isAndroid: _isAndroid),
    );
    if (pairedFb != null && pairedFb.success) {
      _showFeedback(pairedFb);
      await _loadAll();
    }
  }

  String _deviceName(String deviceId) {
    for (final p in _people.people) {
      for (final d in p.devices) {
        if (d.deviceId == deviceId && d.name.isNotEmpty) return d.name;
      }
    }
    for (final d in _people.unassigned) {
      if (d.deviceId == deviceId && d.name.isNotEmpty) return d.name;
    }
    return deviceId;
  }

  Future<void> _editRuleById(String entityId) async {
    RuleItemDto? rule;
    for (final r in _rules) {
      if (r.entityId == entityId) rule = r;
    }
    if (rule == null) {
      await _loadAll();
      for (final r in _rules) {
        if (r.entityId == entityId) rule = r;
      }
    }
    if (rule != null) await _createOrEditParentalRule(initialRule: rule);
  }

  FamilyPersonActions get _personActions => FamilyPersonActions(
        editAddress: _editManualAddress,
        unpair: _confirmUnpair,
        clearLeft: _clearLeftParental,
        deleteDevice: _confirmDeleteDevice,
        addDevice: (p) => _openInviteDialog(p.personId),
        newRule: (p) => _createOrEditParentalRule(person: p),
        editRule: _editRuleById,
        showFeedback: _showFeedback,
      );

  Future<void> _openPerson(FamilyPersonDto p) async {
    await Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => FamilyPersonView(personId: p.personId, actions: _personActions),
    ));
    if (mounted) await _loadAll();
  }

  Future<void> _createOrEditParentalRule({RuleItemDto? initialRule, FamilyPersonDto? person}) async {
    String? targetChildId = _selectedChildIdForApps;
    if (person != null) {
      final active = person.devices.where((d) => !d.disconnected);
      targetChildId = active.isEmpty ? null : active.first.deviceId;
    }
    final result = await AddBlockDialog.show(
      context,
      defaultMode: 'PARENTAL',
      initialRule: initialRule,
      installedAppsLoader: () async {
        if (targetChildId == null || targetChildId.isEmpty) {
          return const <InstalledAppDto>[];
        }
        try {
          return await getChildInstalledApps(deviceId: targetChildId);
        } catch (_) {
          return const <InstalledAppDto>[];
        }
      },
    );
    if (result == null) return;
    final res = (person != null && initialRule == null)
        ? await saveRuleForPerson(
            personId: person.personId,
            entityId: result.entityId,
            displayName: result.displayName,
            dailyQuotaSeconds: PlatformInt64Util.from(result.dailyQuotaSeconds),
            targetType: result.targetType,
            pattern: result.pattern,
            weekendQuotaSeconds:
                result.weekendQuotaSeconds == null ? null : PlatformInt64Util.from(result.weekendQuotaSeconds!),
            scheduleJson: result.scheduleJson,
          )
        : await saveRule(
            entityId: result.entityId,
            displayName: result.displayName,
            dailyQuotaSeconds: result.dailyQuotaSeconds,
            mode: 'PARENTAL',
            targetType: result.targetType,
            pattern: result.pattern,
            weekendQuotaSeconds: result.weekendQuotaSeconds,
            scheduleJson: result.scheduleJson,
          );
    var finalFb = res;
    if (res.success &&
        (initialRule == null
            ? result.isCompletelyBlocked
            : result.isCompletelyBlocked != initialRule.isBlockedCompletely)) {
      final t = await toggleEntityBlock(
        entityId: result.entityId,
        blocked: result.isCompletelyBlocked,
      );
      if (!t.success) finalFb = t;
    }
    _showFeedback(finalFb);
    if (finalFb.success) {
      await syncNow();
      await _loadAll();
      widget.onRulesUpdated?.call();
    }
  }

  Future<void> _deleteParentalRule(RuleItemDto rule) async {
    final res = await deleteRule(entityId: rule.entityId);
    _showFeedback(res);
    if (res.success) {
      await syncNow();
      await _loadAll();
      widget.onRulesUpdated?.call();
    }
  }

  String _formatDuration(int seconds) {
    if (seconds <= 0) return '0 min';
    final h = seconds ~/ 3600;
    final m = (seconds % 3600) ~/ 60;
    final s = seconds % 60;
    if (h > 0) return '${h}h ${m}min';
    if (m > 0) return '${m}min';
    return '${s}s';
  }

  // ---------- MULTI M3-2: pessoas ----------

  String _alertsSummary() {
    final names = <String, String>{
      for (final p in _people.people)
        for (final d in p.devices) d.deviceId: p.name,
    };
    return _unreadAlerts.take(2).map((a) {
      final who = names[a.deviceId] ?? a.deviceName;
      return who.isEmpty ? a.title : '$who: ${a.title}';
    }).join(' · ');
  }

  int _unreadFor(FamilyPersonDto p) {
    final ids = p.devices.map((d) => d.deviceId).toSet();
    return _unreadAlerts.where((a) => ids.contains(a.deviceId)).length;
  }

  Future<void> _openNewPersonDialog({String? thenMoveDeviceId}) async {
    String? createdId;
    final ok = await showDialog<bool>(
      context: context,
      builder: (_) => FamilyPersonNameDialog(
        title: tr.novaPessoa,
        onSave: (name) async {
          final res = await createFamilyPerson(name: name, role: 'DEPENDENTE');
          if (!res.success) return res.message;
          createdId = res.personId;
          return null;
        },
      ),
    );
    if (ok != true) return;
    if (thenMoveDeviceId != null && createdId != null) {
      final fb = await assignDeviceToPerson(deviceId: thenMoveDeviceId, personId: createdId!);
      if (!fb.success) _showFeedback(fb);
    }
    await _loadAll();
  }

  Future<void> _moveDevice(String deviceId, String personId) async {
    final fb = await assignDeviceToPerson(deviceId: deviceId, personId: personId);
    if (!fb.success) _showFeedback(fb);
    await _loadAll();
  }

  Future<void> _confirmDeleteDevice(FamilyPersonDeviceDto d) async {
    final name = d.name.isEmpty ? d.deviceId : d.name;
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.excluirAparelho),
        content: Text(tr.excluirAparelhoConfirmar(name)),
        actions: [
          TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: Text(tr.cancelar)),
          FilledButton(
            key: Key('family_confirm_delete_device_${d.deviceId}'),
            style: FilledButton.styleFrom(backgroundColor: ctx.tokens.danger, foregroundColor: ctx.tokens.onDanger),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(tr.excluir),
          ),
        ],
      ),
    );
    if (ok != true) return;
    _showFeedback(await deleteDisconnectedDevice(deviceId: d.deviceId));
    await _loadAll();
  }

  Future<void> _confirmLeaveFamily() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        key: const Key('family_leave_dialog'),
        title: Text(tr.sairDaFamilia),
        content: Text(tr.sairDaFamiliaConfirmar),
        actions: [
          TextButton(
            key: const Key('family_leave_cancel_btn'),
            onPressed: () => Navigator.of(ctx).pop(false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            key: const Key('family_leave_confirm_btn'),
            style: FilledButton.styleFrom(backgroundColor: ctx.tokens.danger, foregroundColor: ctx.tokens.onDanger),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(tr.sairDaFamilia),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    final res = await leaveFamilyAsGuardian();
    if (!mounted) return;
    _showFeedback(res);
    if (res.success) await Future.sync(() => widget.onLeftFamily?.call());
  }

  Widget _buildHeader(BuildContext context) {
    final tokens = context.tokens;
    return Wrap(
      alignment: WrapAlignment.spaceBetween,
      crossAxisAlignment: WrapCrossAlignment.start,
      spacing: context.space(4),
      runSpacing: context.space(3),
      children: [
        Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
          Text(tr.familiaTituloPessoas,
              style: context.text.headlineSmall?.copyWith(fontWeight: FontWeight.w700)),
          SizedBox(height: context.space(1) + 2),
          Text(
            _cloudProvider.isEmpty
                ? tr.familiaPessoasSubtituloSemNuvem
                : tr.familiaPessoasSubtitulo(_cloudProvider),
            style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          ),
        ]),
        Wrap(spacing: context.space(2) + 2, runSpacing: context.space(2), children: [
          OutlinedButton.icon(
            key: const Key('family_sync_now_btn'),
            icon: _syncing
                ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                : const Icon(Icons.sync, size: 18),
            label: Text(tr.sincronizarAgora),
            onPressed: _syncing ? null : _runSyncNow,
          ),
          FilledButton.icon(
            key: const Key('family_invite_btn'),
            icon: const Icon(Icons.add, size: 18),
            label: Text(tr.convidarAparelho),
            onPressed: _openInviteDialog,
          ),
        ]),
      ],
    );
  }

  Widget _sectionTitle(BuildContext context, String title, {String? desc, Widget? trailing}) {
    final tokens = context.tokens;
    return Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
      Expanded(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(title, style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.w600)),
          if (desc != null) ...[
            const SizedBox(height: 4),
            Text(desc, style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
          ],
        ]),
      ),
      if (trailing != null) Flexible(child: trailing),
    ]);
  }

  List<Widget> _buildPeopleSections(BuildContext context) {
    final tokens = context.tokens;
    final dependents = _people.people.where((p) => p.role == 'DEPENDENTE').toList();
    final guardians = _people.people.where((p) => p.role == 'RESPONSAVEL').toList();
    final me = _thisDevice;
    final pending = [
      for (final g in _deviceGroups)
        for (final r in g.devices)
          if (r.state == 'pending') r,
    ];
    return [
      _sectionTitle(
        context,
        tr.dependentes,
        trailing: TextButton.icon(
          key: const Key('family_new_person_btn'),
          icon: const Icon(Icons.person_add_alt_1_outlined, size: 18),
          label: Text(tr.novaPessoa),
          onPressed: () => _openNewPersonDialog(),
        ),
      ),
      SizedBox(height: context.space(3) + 2),
      if (dependents.isEmpty)
        ChronosCard(
          key: const Key('family_people_empty'),
          padding: EdgeInsets.all(context.space(5)),
          child: Row(children: [
            Icon(Icons.family_restroom_outlined, size: 32, color: tokens.mutedText),
            SizedBox(width: context.space(4)),
            Expanded(
              child: Text(tr.nenhumDependenteAinda,
                  style: context.text.bodyMedium?.copyWith(color: tokens.mutedText)),
            ),
          ]),
        )
      else
        FamilyCardGrid(children: [
          for (final p in dependents) FamilyPersonCard(person: p, unreadAlerts: _unreadFor(p), onTap: () => _openPerson(p)),
        ]),
      SizedBox(height: context.space(6)),
      _sectionTitle(
        context,
        tr.responsaveis,
        desc: tr.responsaveisDesc,
        trailing: _canLeave
            ? TextButton.icon(
                key: const Key('family_leave_btn'),
                icon: const Icon(Icons.logout, size: 18),
                label: Text(tr.sairDaFamilia),
                onPressed: _confirmLeaveFamily,
              )
            : null,
      ),
      SizedBox(height: context.space(3) + 2),
      FamilyCardGrid(children: [
        FamilyGuardianCard(
          key: const Key('family_guardian_self'),
          name: me?.name.isNotEmpty == true ? me!.name : tr.esteAparelho,
          subtitle: me == null ? '' : deviceKindLabel(me.kind),
          self: true,
        ),
        for (final d in _people.guardians)
          FamilyGuardianCard(
            key: Key('family_guardian_dev_${d.deviceId}'),
            name: d.name,
            subtitle: deviceKindLabel(d.kind),
          ),
        for (final g in guardians)
          FamilyGuardianCard(
            key: Key('family_guardian_${g.personId}'),
            name: g.name,
            subtitle: g.devices.map((d) => d.name).join(' · '),
            colorBg: g.colorBg,
            colorFg: g.colorFg,
          ),
      ]),
      if (_people.unassigned.isNotEmpty || pending.isNotEmpty) ...[
        SizedBox(height: context.space(6)),
        Column(key: const Key('family_unassigned_section'), crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          _sectionTitle(context, tr.aparelhosSemPessoa, desc: tr.aparelhosSemPessoaDesc),
          SizedBox(height: context.space(3)),
          FamilyCardGrid(children: [
            for (final d in _people.unassigned)
              FamilyDeviceRow(
                key: Key('family_unassigned_${d.deviceId}'),
                device: d,
                overview: _childById(d.deviceId),
                moveTargets: [for (final p in dependents) (id: p.personId, name: p.name)],
                onMoveTo: (pid) => _moveDevice(d.deviceId, pid),
                onNewPerson: () => _openNewPersonDialog(thenMoveDeviceId: d.deviceId),
                onEditAddress: () => _editManualAddress(d.deviceId),
                onUnpair: () => _confirmUnpair(d.deviceId),
                onClearLeft: () => _clearLeftParental(d.deviceId),
                onReconnect: _openPairAnotherDialog,
                onDelete: () => _confirmDeleteDevice(d),
              ),
            for (final r in pending)
              FamilyPendingDeviceRow(deviceId: r.deviceId, name: r.name, kind: r.kind, platform: r.platform),
          ]),
        ]),
      ],
    ];
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    if (_loading) {
      return const Center(child: CircularProgressIndicator());
    }
    return RefreshIndicator(
      onRefresh: _runSyncNow,
      child: ListView(
        padding: EdgeInsets.all(context.space(5)),
        children: [
          _buildHeader(context),
          if (_peopleError != null) ...[
            SizedBox(height: context.space(3)),
            Text(_peopleError!, style: context.text.bodySmall?.copyWith(color: tokens.danger)),
          ],
          if (_joinRequests.isNotEmpty) ...[
            SizedBox(height: context.space(5)),
            FamilyJoinRequestsBanner(requests: _joinRequests, onOpen: _openJoinRequest),
          ],
          if (_unreadAlerts.isNotEmpty) ...[
            SizedBox(height: context.space(5)),
            FamilyAlertsBanner(
              unread: _unreadAlerts.length,
              summary: _alertsSummary(),
              onView: () {
                final ctx = _alertsKey.currentContext;
                if (ctx != null) Scrollable.ensureVisible(ctx, duration: const Duration(milliseconds: 300));
              },
            ),
          ],
          SizedBox(height: context.space(6)),
          ..._buildPeopleSections(context),
          SizedBox(height: context.space(4)),
          if (_children.isNotEmpty || _unreadAlerts.isNotEmpty) FamilyAlertsSection(key: _alertsKey),
          SizedBox(height: context.space(4)),
          Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              Text(
                tr.regrasParaOFilho,
                style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
              ),
              Wrap(
                spacing: context.space(2),
                runSpacing: context.space(2),
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  Builder(
                    builder: (context) {
                      final activeChildren = _children
                          .where((c) => c.lastSyncStatus != 'left_parental')
                          .toList();
                      if (activeChildren.isEmpty) {
                        return const SizedBox.shrink();
                      }
                      final currentId = activeChildren.any((c) => c.deviceId == _selectedChildIdForApps)
                          ? _selectedChildIdForApps
                          : activeChildren.first.deviceId;
                      return Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            tr.regraParaQualFilho,
                            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                          ),
                          SizedBox(width: context.space(2)),
                          DropdownButton<String>(
                            key: const Key('family_child_apps_selector'),
                            value: currentId,
                            isDense: true,
                            items: [
                              for (final c in activeChildren)
                                DropdownMenuItem<String>(
                                  value: c.deviceId,
                                  child: Text(
                                    '${c.displayName.isNotEmpty ? c.displayName : c.deviceId}${c.platform.isNotEmpty ? ' (${c.platform.toUpperCase()})' : ''}',
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                            ],
                            onChanged: (val) {
                              if (val != null) {
                                setState(() => _selectedChildIdForApps = val);
                              }
                            },
                          ),
                        ],
                      );
                    },
                  ),
                  FilledButton.tonalIcon(
                    key: const Key('family_add_rule_btn'),
                    icon: const Icon(Icons.add, size: 18),
                    label: Text(tr.novaRegraParental),
                    onPressed: () => _createOrEditParentalRule(),
                  ),
                ],
              ),
            ],
          ),
          SizedBox(height: context.space(3)),
          for (final rule in _rules)
            ChronosCard(
              margin: EdgeInsets.only(bottom: context.space(2)),
              padding: EdgeInsets.symmetric(
                horizontal: context.space(4),
                vertical: context.space(3),
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          rule.displayName,
                          style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold),
                        ),
                        Text(
                          rule.isBlockedCompletely
                              ? tr.bloqueioTotal
                              : _formatDuration(rule.dailyQuotaSeconds.toInt()),
                          style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                        ),
                      ],
                    ),
                  ),
                  A11ySafeTooltip(
                    message: tr.editarGrupo,
                    child: IconButton(
                      icon: const Icon(Icons.edit_outlined),
                      onPressed: () => _createOrEditParentalRule(initialRule: rule),
                    ),
                  ),
                  A11ySafeTooltip(
                    message: tr.removerSessao,
                    child: IconButton(
                      icon: Icon(Icons.delete_outline, color: tokens.danger),
                      onPressed: () => _deleteParentalRule(rule),
                    ),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _EditManualAddressDialog extends StatefulWidget {
  final String deviceId;
  final String initialAddress;

  const _EditManualAddressDialog({
    required this.deviceId,
    required this.initialAddress,
  });

  @override
  State<_EditManualAddressDialog> createState() => _EditManualAddressDialogState();
}

class _EditManualAddressDialogState extends State<_EditManualAddressDialog> {
  late final TextEditingController _ctrl;

  @override
  void initState() {
    super.initState();
    _ctrl = TextEditingController(text: widget.initialAddress);
  }

  @override
  void dispose() {
    _ctrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(tr.editarEnderecoManual),
      content: TextField(
        key: Key('family_edit_addr_field_${widget.deviceId}'),
        controller: _ctrl,
        autofocus: true,
        decoration: InputDecoration(
          labelText: tr.enderecoManualLabel,
          hintText: tr.enderecoManualHint,
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(null),
          child: Text(tr.cancelar),
        ),
        FilledButton(
          key: Key('family_edit_addr_save_${widget.deviceId}'),
          onPressed: () => Navigator.of(context).pop(_ctrl.text.trim()),
          child: Text(tr.salvar),
        ),
      ],
    );
  }
}

class _PairAnotherDialog extends StatefulWidget {
  final bool isAndroid;

  const _PairAnotherDialog({required this.isAndroid});

  @override
  State<_PairAnotherDialog> createState() => _PairAnotherDialogState();
}

class _PairAnotherDialogState extends State<_PairAnotherDialog> {
  final TextEditingController _codeCtrl = TextEditingController();
  final TextEditingController _addrCtrl = TextEditingController();
  final TextEditingController _passCtrl = TextEditingController();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _codeCtrl.dispose();
    _addrCtrl.dispose();
    _passCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final code = _codeCtrl.text.trim();
    if (code.isEmpty || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final res = await pairWithChild(
      qrOrCode: code,
      manualAddress: _addrCtrl.text.trim().isNotEmpty ? _addrCtrl.text.trim() : null,
      guardianPassword: _passCtrl.text.trim(),
    );
    if (!mounted) return;
    if (res.success) {
      Navigator.of(context).pop(res);
    } else {
      setState(() {
        _busy = false;
        _error = res.message;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text(tr.parearOutroDispositivo),
      content: SizedBox(
        width: 420,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (widget.isAndroid) ...[
                OutlinedButton.icon(
                  icon: const Icon(Icons.camera_alt_outlined),
                  label: Text(tr.escanearQrComCamera),
                  onPressed: _busy
                      ? null
                      : () async {
                          final scanned = await QrScannerDialog.show(context);
                          if (scanned != null && scanned.isNotEmpty) {
                            _codeCtrl.text = scanned;
                          }
                        },
                ),
                const SizedBox(height: 12),
              ],
              TextField(
                key: const Key('family_pair_code_field'),
                controller: _codeCtrl,
                decoration: InputDecoration(
                  labelText: tr.ouColeAChaveUriDo,
                  hintText: '1234-5678 / chronos://pair?...',
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                key: const Key('family_pair_addr_field'),
                controller: _addrCtrl,
                decoration: InputDecoration(
                  labelText: tr.enderecoManualLabel,
                  hintText: tr.enderecoManualHint,
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                key: const Key('family_pair_pass_field'),
                controller: _passCtrl,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: tr.definirSenhaResponsavelTitulo,
                  hintText: tr.definirSenhaResponsavelHint,
                ),
              ),
              if (_error != null) ...[
                const SizedBox(height: 10),
                Text(
                  _error!,
                  style: context.text.bodySmall?.copyWith(color: context.tokens.danger),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: _busy ? null : () => Navigator.of(context).pop(null),
          child: Text(tr.cancelar),
        ),
        FilledButton(
          key: const Key('family_pair_submit_btn'),
          onPressed: _busy ? null : _submit,
          child: Text(tr.validarEParear),
        ),
      ],
    );
  }
}
