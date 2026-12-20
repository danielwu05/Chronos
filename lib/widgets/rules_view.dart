import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:chronos_app/main.dart' show homeTabNotifier;
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/services/whitelist_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/holidays.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/rule_icons.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../theme/chronos_tokens.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';

class RuleAppItem {
  final dynamic raw;
  final String name;
  const RuleAppItem(this.raw, this.name);
}

class RulesView extends StatefulWidget {
  final String activeEntityId;
  final ValueChanged<String> onSelectEntity;
  final VoidCallback onRulesUpdated;

  @visibleForTesting
  final bool? isAndroidOverride;

  const RulesView({
    super.key,
    required this.activeEntityId,
    required this.onSelectEntity,
    required this.onRulesUpdated,
    this.isAndroidOverride,
  });

  @override
  State<RulesView> createState() => _RulesViewState();
}

class _RulesViewState extends State<RulesView> with SingleTickerProviderStateMixin {
  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;

  late TabController _tabController;
  List<RuleItemDto> _rules = [];
  List<WhitelistGroupDto> _whitelistGroups = [];
  Set<String> _guardianManagedRuleIds = {};
  bool _isParentalChild = false;
  final Set<String> _expandedRuleIds = {};
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _tabController = TabController(length: 2, vsync: this);
    ChronosDaemonEvents.instance.revision.addListener(_onExternalStateChanged);
    homeTabNotifier.addListener(_onHomeTabChanged);
    _loadAll();
  }

  @override
  void dispose() {
    homeTabNotifier.removeListener(_onHomeTabChanged);
    ChronosDaemonEvents.instance.revision.removeListener(_onExternalStateChanged);
    _tabController.dispose();
    super.dispose();
  }

  void _onExternalStateChanged() {
    if (!mounted) return;
    _loadAll(showSpinner: false);
  }

  void _onHomeTabChanged() {
    if (mounted && homeTabNotifier.value == 2) {
      _loadAll(showSpinner: false);
    }
  }

  Future<void> _loadAll({bool showSpinner = true}) async {
    if (showSpinner) {
      setState(() => _loading = true);
    }
    try {
      final rules = await getAllRules().timeout(const Duration(seconds: 4), onTimeout: () => _rules);
      final rawWl = await getAllWhitelistGroups().timeout(const Duration(seconds: 4), onTimeout: () => _whitelistGroups);
      final wl = await WhitelistService.migrateIfNeeded(rawWl);
      var isChild = false;
      var managed = <String>{};
      try {
        final onb = await getOnboardingState();
        isChild = onb.appMode.toUpperCase() == 'PARENTAL' &&
            onb.deviceRole.toUpperCase() == 'CHILD';
        if (isChild) {
          managed = (await getGuardianManagedRuleIds()).toSet();
        }
      } catch (_) {}
      if (mounted) {
        setState(() {
          _rules = rules;
          _whitelistGroups = wl;
          _isParentalChild = isChild;
          _guardianManagedRuleIds = managed;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  ParsedWhitelist get _parsedWhitelist => WhitelistService.parseAllGroups(_whitelistGroups);

  void _showFeedback(ActionFeedback fb) {
    if (!mounted) return;
    ScaffoldMessenger.of(context)
      ..hideCurrentSnackBar()
      ..showSnackBar(
        context.feedbackSnackBar(fb.message, ok: fb.success),
      );
  }

  void _showUndoableDeleteSnackBar(
    String message, {
    required Future<ActionFeedback> Function() onUndo,
  }) {
    if (!mounted) return;
    final messenger = ScaffoldMessenger.of(context);
    final fg = context.onColor(context.tokens.success);
    final undoneSnack = context.feedbackSnackBar(tr.exclusaoDesfeita, ok: true);
    final failedSnack = context.feedbackSnackBar(tr.naoFoiPossivelDesfazer, ok: false);

    messenger.hideCurrentSnackBar();
    messenger.showSnackBar(
      context.feedbackSnackBar(
        message,
        ok: true,
        duration: const Duration(seconds: 10),
        action: SnackBarAction(
          label: tr.desfazer,
          textColor: fg,
          onPressed: () async {
            final restoreRes = await onUndo();
            messenger.hideCurrentSnackBar();
            messenger.showSnackBar(restoreRes.success ? undoneSnack : failedSnack);
            if (restoreRes.success && mounted) {
              await _loadAll();
              widget.onRulesUpdated();
            }
          },
        ),
      ),
    );
  }

  Future<bool> _ensureAntiCheatAllowed(String actionName) async {
    final state = await getAntiCheatState();
    if (state.isActive) {
      if (!mounted) return false;
      final tokens = context.tokens;
      showDialog(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Row(
            children: [
              Icon(
                state.mode == 'NUKE' ? Icons.warning_amber_rounded : Icons.shield_rounded,
                color: state.mode == 'NUKE' ? tokens.danger : tokens.warning,
              ),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  tr.modoAntiCheatAtivo,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          content: Text(
            state.mode == 'NUKE'
                ? tr.oChronosEstaNoModoNuke(state.nukeRemainingSeconds ~/ 60, actionName)
                : tr.naoEPermitidoP0EnquantoO(actionName),
            style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(tr.entendido),
            ),
            if (state.mode == 'CHALLENGE')
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: tokens.warning,
                  foregroundColor: tokens.text,
                ),
                icon: const Icon(Icons.lock_open, size: 16),
                label: Text(tr.resolverDesafio),
                onPressed: () {
                  Navigator.pop(ctx);
                  showDialog(
                    context: context,
                    builder: (c) => AntiCheatDialog(
                      onStateChanged: () {
                        _loadAll();
                        widget.onRulesUpdated();
                      },
                    ),
                  );
                },
              ),
          ],
        ),
      );
      return false;
    }
    return true;
  }

  Future<void> _toggleBlock(String entityId, bool current) async {
    if (current && _isParentalChild && _guardianManagedRuleIds.contains(entityId)) {
      _showFeedback(ActionFeedback(success: false, message: tr.regraResponsavelNaoAfrouxa));
      return;
    }
    if (current) {
      final allowed = await _ensureAntiCheatAllowed(tr.desbloquearEntidades);
      if (!allowed) return;
    }
    final res = await toggleEntityBlock(entityId: entityId, blocked: !current);
    _showFeedback(res);
    await _loadAll();
    widget.onRulesUpdated();
  }

  Future<void> _deleteRule(String entityId) async {
    if (_isParentalChild && _guardianManagedRuleIds.contains(entityId)) {
      _showFeedback(ActionFeedback(success: false, message: tr.regraResponsavelNaoAfrouxa));
      return;
    }
    final allowed = await _ensureAntiCheatAllowed(tr.removerRegrasDeBloqueio);
    if (!allowed) return;
    final res = await deleteRule(entityId: entityId);
    if (!mounted) return;
    if (res.success) {
      _showUndoableDeleteSnackBar(
        res.message,
        onUndo: () => restoreDeletedRule(entityId: entityId),
      );
    } else {
      _showFeedback(res);
    }
    await _loadAll();
    widget.onRulesUpdated();
  }

  String _editarGrupoLabel(BuildContext context) {
    final loc = Localizations.of<AppLocalizations>(context, AppLocalizations) ?? tr;
    return loc.editarGrupo;
  }

  Future<void> _editRule(RuleItemDto rule) async {
    final result = await AddBlockDialog.show(
      context,
      initialRule: rule,
    );
    if (result == null) return;

    if (rule.isBlockedCompletely && !result.isCompletelyBlocked) {
      final unblockRes = await toggleEntityBlock(
        entityId: result.entityId,
        blocked: false,
      );
      if (!unblockRes.success) {
        _showFeedback(unblockRes);
        await _loadAll();
        widget.onRulesUpdated();
        return;
      }
    }

    final res = await saveRule(
      entityId: result.entityId,
      displayName: result.displayName,
      dailyQuotaSeconds: result.dailyQuotaSeconds,
      mode: result.mode,
      targetType: result.targetType,
      pattern: result.pattern,
      weekendQuotaSeconds: result.weekendQuotaSeconds,
      scheduleJson: result.scheduleJson,
    );
    // Motivo, ícone, respiro e lembretes de cota seguem regras próprias sob Anti-Burla.
    await _saveReason(result);
    await _saveIcon(result);
    final breathFb = await _saveBreath(result, previous: rule.breathSeconds.toInt());
    await _saveQuotaReminders(result);

    var finalFb = res.success ? (breathFb ?? res) : res;
    if (res.success && !rule.isBlockedCompletely && result.isCompletelyBlocked) {
      final toggleRes = await toggleEntityBlock(
        entityId: result.entityId,
        blocked: true,
      );
      if (!toggleRes.success) {
        finalFb = toggleRes;
      }
    }

    _showFeedback(await _applyHolidayQuota(finalFb, result));
    await _loadAll();
    widget.onRulesUpdated();
  }

  List<HolidayQuotaDto> _holidayQuotasSafe() {
    try {
      return getHolidayQuotas();
    } catch (_) {
      return const [];
    }
  }

  String _ruleQuotaSummary(RuleItemDto rule) {
    final extras = <String>[
      if (rule.weekendQuotaSeconds != null && rule.weekendQuotaSeconds! > 0)
        tr.finsDeSemanaP0(_formatSeconds(rule.weekendQuotaSeconds!)),
      for (final hq in _holidayQuotasSafe())
        if (hq.entityId == rule.entityId && hq.seconds > 0) 'Feriados: ${_formatSeconds(hq.seconds.toInt())}',
    ];
    final extra = extras.isEmpty ? '' : ' (${extras.join(', ')})';
    return tr.tempoDeTelaP0P1P2(_formatSeconds(rule.dailyQuotaSeconds), extra, _formatPatternSummary(rule.pattern, rule.entityId));
  }

  Future<ActionFeedback> _applyHolidayQuota(ActionFeedback ruleRes, BlockConfigResult result) async {
    if (!ruleRes.success) return ruleRes;
    final hq = await setHolidayQuota(entityId: result.entityId, seconds: result.holidayQuotaSeconds);
    return hq.success ? ruleRes : hq;
  }

  /// The "why" is stored separately (allowed under Anti-Burla: it never loosens a rule).
  Future<void> _saveReason(BlockConfigResult result) async {
    final reason = result.reason;
    if (reason == null) return;
    try {
      await setRuleReason(entityId: result.entityId, reason: reason);
    } catch (_) {}
  }

  /// Rule icon is stored separately (allowed under Anti-Burla: it never loosens a rule).
  Future<void> _saveIcon(BlockConfigResult result) async {
    final icon = result.icon;
    try {
      await setRuleIcon(entityId: result.entityId, icon: icon);
    } catch (_) {}
  }

  /// Breath countdown is stored separately (increasing/enabling allowed under Anti-Burla).
  Future<ActionFeedback?> _saveBreath(
    BlockConfigResult result, {
    int? previous,
  }) async {
    if (previous != null && previous == result.breathSeconds) return null;
    if (previous == null && result.breathSeconds == 0) return null;
    try {
      final fb = await setRuleBreathSeconds(
        entityId: result.entityId,
        breathSeconds: result.breathSeconds,
      );
      return fb.success ? null : fb;
    } catch (_) {
      return null;
    }
  }

  /// Per-rule quota reminder thresholds never loosen blocking (always allowed).
  Future<void> _saveQuotaReminders(BlockConfigResult result) async {
    final cfg = result.quotaReminderConfig;
    if (cfg == null) return;
    try {
      await setRuleQuotaReminders(
        entityId: result.entityId,
        useGlobal: cfg.useGlobal,
        config: cfg.config,
      );
    } catch (_) {}
  }

  Future<void> _openAddRuleDialog() async {
    final result = await AddBlockDialog.show(context);
    if (result == null) return;

    final res = await saveRule(
      entityId: result.entityId,
      displayName: result.displayName,
      dailyQuotaSeconds: result.dailyQuotaSeconds,
      mode: result.mode,
      targetType: result.targetType,
      pattern: result.pattern,
      weekendQuotaSeconds: result.weekendQuotaSeconds,
      scheduleJson: result.scheduleJson,
    );
    await _saveReason(result);
    await _saveIcon(result);
    await _saveBreath(result);
    await _saveQuotaReminders(result);

    if (result.isCompletelyBlocked) {
      await toggleEntityBlock(entityId: result.entityId, blocked: true);
    }

    _showFeedback(await _applyHolidayQuota(res, result));
    await _loadAll();
    widget.onRulesUpdated();
  }

  Future<void> _openAddWhitelistDialog() async {
    final allowed = await _ensureAntiCheatAllowed(
      tr.adicionarItensAListaBranca,
    );
    if (!allowed) return;

    if (!mounted) return;
    final res = await AddBlockDialog.show(
      context,
      isWhitelist: true,
    );
    if (res != null) {
      await _loadAll();
      widget.onRulesUpdated();
    }
  }

  WhitelistGroupDto? _getWhitelistMainGroup() {
    if (_whitelistGroups.isEmpty) return null;
    return _whitelistGroups.firstWhere(
      (g) => g.groupId == kWhitelistMainGroupId,
      orElse: () => _whitelistGroups.first,
    );
  }

  Future<void> _removeAppFromWhitelist(RuleAppItem appItem) async {
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerDaListaBranca),
        content: Text(
          tr.desejaRemoverP0DestaListaBranca(appItem.name),
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (confirm != true) return;

    final group = _getWhitelistMainGroup();
    if (group == null) return;

    final backupItems = group.items;
    final updatedJson = WhitelistService.removeItemFromJson(
      group.items,
      type: WhitelistItemType.app,
      identifier: appItem.raw,
      displayName: appItem.name,
    );

    final res = await saveWhitelistGroup(
      groupId: group.groupId,
      displayName: group.displayName,
      items: updatedJson,
    );

    if (!res.success) {
      _showFeedback(res);
      return;
    }

    await _loadAll();
    widget.onRulesUpdated();

    _showUndoableDeleteSnackBar(
      tr.removerP0DaListaBranca(appItem.name),
      onUndo: () async {
        return await saveWhitelistGroup(
          groupId: group.groupId,
          displayName: group.displayName,
          items: backupItems,
        );
      },
    );
  }

  Future<void> _removeSiteFromWhitelist(String site) async {
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerDaListaBranca),
        content: Text(
          tr.desejaRemoverP0DestaListaBranca(site),
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (confirm != true) return;

    final group = _getWhitelistMainGroup();
    if (group == null) return;

    final backupItems = group.items;
    final updatedJson = WhitelistService.removeItemFromJson(
      group.items,
      type: WhitelistItemType.site,
      identifier: site,
    );

    final res = await saveWhitelistGroup(
      groupId: group.groupId,
      displayName: group.displayName,
      items: updatedJson,
    );

    if (!res.success) {
      _showFeedback(res);
      return;
    }

    await _loadAll();
    widget.onRulesUpdated();

    _showUndoableDeleteSnackBar(
      tr.removerP0DaListaBranca(site),
      onUndo: () async {
        return await saveWhitelistGroup(
          groupId: group.groupId,
          displayName: group.displayName,
          items: backupItems,
        );
      },
    );
  }

  Future<void> _removeKeywordFromWhitelist(String keyword) async {
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerDaListaBranca),
        content: Text(
          tr.desejaRemoverP0DestaListaBranca(keyword),
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (confirm != true) return;

    final group = _getWhitelistMainGroup();
    if (group == null) return;

    final backupItems = group.items;
    final updatedJson = WhitelistService.removeItemFromJson(
      group.items,
      type: WhitelistItemType.keyword,
      identifier: keyword,
    );

    final res = await saveWhitelistGroup(
      groupId: group.groupId,
      displayName: group.displayName,
      items: updatedJson,
    );

    if (!res.success) {
      _showFeedback(res);
      return;
    }

    await _loadAll();
    widget.onRulesUpdated();

    _showUndoableDeleteSnackBar(
      tr.removerP0DaListaBranca(keyword),
      onUndo: () async {
        return await saveWhitelistGroup(
          groupId: group.groupId,
          displayName: group.displayName,
          items: backupItems,
        );
      },
    );
  }

  Future<void> _removeYtTypeFromWhitelist(String type, String label) async {
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerDaListaBranca),
        content: Text(
          tr.desejaRemoverP0DestaListaBranca(label),
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (confirm != true) return;

    final group = _getWhitelistMainGroup();
    if (group == null) return;

    final backupItems = group.items;
    final updatedJson = WhitelistService.removeItemFromJson(
      group.items,
      type: WhitelistItemType.ytType,
      identifier: type,
    );

    final res = await saveWhitelistGroup(
      groupId: group.groupId,
      displayName: group.displayName,
      items: updatedJson,
    );

    if (!res.success) {
      _showFeedback(res);
      return;
    }

    await _loadAll();
    widget.onRulesUpdated();

    _showUndoableDeleteSnackBar(
      tr.removerP0DaListaBranca(label),
      onUndo: () async {
        return await saveWhitelistGroup(
          groupId: group.groupId,
          displayName: group.displayName,
          items: backupItems,
        );
      },
    );
  }

  String _cleanAppName(dynamic item) {
    if (item == null) return '';
    if (item is Map) {
      final name = item['name']?.toString().trim() ?? '';
      if (name.isNotEmpty) return name;
      final exec = item['exec']?.toString().trim() ?? '';
      return _cleanExecutableName(exec);
    }
    final str = item.toString().trim();
    if (str.startsWith('{') && str.endsWith('}')) {
      try {
        final m = jsonDecode(str);
        if (m is Map && m['name'] != null) return m['name'].toString().trim();
      } catch (_) {}
    }
    if (str.contains('(')) {
      final beforeParen = str.split('(').first.trim();
      if (beforeParen.isNotEmpty) return beforeParen;
    }
    return _cleanExecutableName(str);
  }

  String _cleanExecutableName(String raw) {
    var s = raw.trim();
    if (s.isEmpty) return '';
    if (s.contains('/')) {
      s = s.split('/').last.trim();
    }
    s = s.replaceAll(RegExp(r'\.exe$', caseSensitive: false), '');
    s = s.replaceAll(RegExp(r'\.desktop$', caseSensitive: false), '');
    if (s.isNotEmpty && s == s.toLowerCase()) {
      s = s[0].toUpperCase() + s.substring(1);
    }
    return s;
  }

  Future<void> _removeAppFromRule(RuleItemDto rule, dynamic rawAppItem, String appDisplayName) async {
    final allowed = await _ensureAntiCheatAllowed(tr.removerAplicativoDoGrupoDeBloqueio);
    if (!allowed) return;

    if (!mounted) return;
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerDoGrupoDeBloqueio),
        content: Text(
          tr.desejaRealmenteRemoverP0DesteGrupo(appDisplayName),
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.remover),
          ),
        ],
      ),
    );
    if (confirm != true) return;

    try {
      final pattern = rule.pattern.trim();
      Map<String, dynamic> patternMap = {};
      if (pattern.startsWith('{')) {
        patternMap = Map<String, dynamic>.from(jsonDecode(pattern) as Map);
      } else {
        patternMap = {'apps': pattern.split(RegExp(r'[\n\r,]+')).map((e) => e.trim()).where((e) => e.isNotEmpty).toList(), 'sites': []};
      }

      final appsList = (patternMap['apps'] as List?)?.toList() ?? [];
      appsList.removeWhere((item) {
        if (item == rawAppItem) return true;
        if (_cleanAppName(item) == appDisplayName) return true;
        if (item is Map && rawAppItem is Map && item['exec'] == rawAppItem['exec']) return true;
        return false;
      });
      patternMap['apps'] = appsList;
      final newPattern = jsonEncode(patternMap);

      final res = await saveRule(
        entityId: rule.entityId,
        displayName: rule.displayName,
        dailyQuotaSeconds: rule.dailyQuotaSeconds,
        mode: rule.mode,
        targetType: rule.targetType,
        pattern: newPattern,
        weekendQuotaSeconds: rule.weekendQuotaSeconds,
        scheduleJson: rule.scheduleJson,
      );

      _showFeedback(res);
      await _loadAll();
      widget.onRulesUpdated();
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              tr.erroAoRemoverAplicativoP0(e),
              style: TextStyle(color: tokens.onDanger),
            ),
            backgroundColor: tokens.danger,
          ),
        );
      }
    }
  }



  String _formatSeconds(int s) {
    if (s <= 0) return tr.t0mBloqueioTotal;
    final h = s ~/ 3600;
    final m = (s % 3600) ~/ 60;
    if (h > 0) return tr.p0HP1M(h, m);
    return '${m}m';
  }

  (List<RuleAppItem>, List<String>) _parseRuleAppsAndSites(RuleItemDto rule) {
    final pattern = rule.pattern.trim();
    if (pattern.startsWith('{')) {
      try {
        final decoded = jsonDecode(pattern);
        if (decoded is Map) {
          final rawApps = decoded['apps'] as List? ?? [];
          final apps = <RuleAppItem>[];
          for (final a in rawApps) {
            final clean = _cleanAppName(a);
            if (clean.isNotEmpty) {
              apps.add(RuleAppItem(a, clean));
            }
          }
          final sites = (decoded['sites'] as List?)?.map((e) => e.toString().trim()).where((s) => s.isNotEmpty).toList() ?? <String>[];
          return (apps, sites);
        }
      } catch (_) {}
    }

    final items = pattern.split(RegExp(r'[\n\r,]+')).map((s) => s.trim()).where((s) => s.isNotEmpty).toList();
    final t = rule.targetType.toUpperCase();
    if (t == 'SITE' || t == 'SITE_GROUP' || t == 'KEYWORD') {
      return (<RuleAppItem>[], items);
    }
    final appItems = items.map((i) => RuleAppItem(i, _cleanAppName(i))).toList();
    return (appItems, <String>[]);
  }



  String _formatPatternSummary(String pattern, String entityId) {
    if (pattern.trim().startsWith('{')) {
      try {
        final decoded = jsonDecode(pattern);
        if (decoded is Map) {
          final apps = (decoded['apps'] as List?)?.cast<String>() ?? [];
          final sites = (decoded['sites'] as List?)?.cast<String>() ?? [];
          final parts = <String>[];
          if (apps.isNotEmpty) parts.add(tr.p0AplicativoS(apps.length));
          if (sites.isNotEmpty) parts.add(tr.p0SiteSPalavraS(sites.length));
          if (parts.isNotEmpty) return parts.join(' • ');
        }
      } catch (_) {}
    }
    return pattern.isNotEmpty ? pattern : entityId;
  }

  String? _extractTimeWindowBadge(String? scheduleJson) {
    if (scheduleJson == null || scheduleJson.trim().isEmpty) return null;
    try {
      final map = jsonDecode(scheduleJson);
      if (map is Map && map['time_window_enabled'] == true) {
        final start = map['time_window_start'] ?? '08:00';
        final end = map['time_window_end'] ?? '18:00';
        final mode = map['time_window_mode'] == 'ALLOW_INSIDE' ? tr.permitirSomente : tr.bloquear;
        return tr.janelaP0P1P2(mode, start, end);
      }
    } catch (_) {}
    return null;
  }

  Color _getColorForType(String targetType, ChronosStyleTokens tokens) {
    switch (targetType.toUpperCase()) {
      case 'GROUP':
        return tokens.accent;
      case 'SITE_GROUP':
      case 'SITE':
        return tokens.info;
      case 'KEYWORD':
        return tokens.warning;
      case 'APP':
      default:
        return tokens.primary;
    }
  }

  Future<void> _showExtensionDialog() async {
    final tokens = context.tokens;
    if (_isAndroid) {
      showDialog(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Row(
            children: [
              Icon(Icons.extension, color: tokens.info),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  tr.extensaoProtecaoDosNavegadores,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          content: Text(
            tr.extensaoProtecaoAndroidDesc,
            style: context.text.bodyMedium?.copyWith(color: tokens.text),
          ),
          actions: [
            FilledButton(
              onPressed: () => Navigator.pop(ctx),
              child: Text(tr.entendi),
            ),
          ],
        ),
      );
      return;
    }

    var browsers = await BrowserExtensionInstaller.detectInstalledBrowsers();
    var guardStatus = await ChronosGuardService.checkStatus();
    if (!mounted) return;

    void showSnack(String msg, bool ok) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            msg,
            style: TextStyle(color: ok ? tokens.onPrimary : tokens.onDanger),
          ),
          backgroundColor: ok ? tokens.success : tokens.danger,
        ),
      );
    }

    var installing = false;

    showDialog(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) {
          Future<void> refreshDialog() async {
            final updatedBrowsers = await BrowserExtensionInstaller.detectInstalledBrowsers();
            final updatedGuard = await ChronosGuardService.checkStatus();
            if (ctx.mounted) {
              setDialogState(() {
                browsers = updatedBrowsers;
                guardStatus = updatedGuard;
              });
            }
          }

          return AlertDialog(
            title: Row(
              children: [
                Icon(Icons.extension, color: tokens.info),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    tr.extensaoProtecaoDosNavegadores,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
            content: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 540),
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tr.oChronosAplicaAExtensaoEm,
                      style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                    ),
                    const SizedBox(height: 12),
                    BrowserSetupFlowStepper(
                      hasPackages: browsers.isNotEmpty || guardStatus.isInstalled,
                      guardStatus: guardStatus,
                      browsers: browsers,
                    ),
                    const SizedBox(height: 14),
                    Text(
                      tr.navegadoresInstaladosDetectadosP0(browsers.length),
                      style: context.text.bodyMedium?.copyWith(
                        fontWeight: FontWeight.bold,
                        color: tokens.primary,
                      ),
                    ),
                    const SizedBox(height: 8),
                    BrowserStatusChipsWrap(
                      browsers: browsers,
                      guardStatus: guardStatus,
                      onFeedback: showSnack,
                      onRequestRelaunch: (browser) async {
                        await showConfirmRelaunchBrowsersDialog(
                          ctx,
                          [browser],
                          onCompleted: refreshDialog,
                          onFeedback: showSnack,
                        );
                      },
                    ),
                    const SizedBox(height: 14),
                    Row(
                      children: [
                        Icon(Icons.check_circle, color: tokens.success, size: 16),
                        const SizedBox(width: 6),
                        Expanded(
                          child: Text(
                            tr.servidorLocalAtivoNaPortaP0(WebBlockServer.port),
                            style: context.text.bodySmall?.copyWith(color: tokens.success),
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    ManualBrowserFallbackTile(
                      browsers: browsers,
                      guardStatus: guardStatus,
                      onFeedback: showSnack,
                      onShowChromeGuide: () => showChromeGuideDialog(context, isEdge: false),
                      onShowEdgeGuide: () => showChromeGuideDialog(context, isEdge: true),
                      onShowFirefoxGuide: () async {
                        await BrowserExtensionInstaller.launchFirefoxWithExtensionGuide();
                        showSnack(
                          tr.firefoxAbertoEmAboutPoliciesPara,
                          true,
                        );
                      },
                      onShowGuardTerminal: () async {
                        final launched = await ChronosGuardService.launchInstallerInTerminal();
                        if (launched) {
                          showSnack(tr.terminalAbertoParaAutorizacaoDoChronos, true);
                        } else {
                          final cmd = ChronosGuardService.getInstallCliCommand();
                          await Clipboard.setData(ClipboardData(text: cmd));
                          showSnack(tr.comandoCopiadoExecuteNoTerminalPara, true);
                        }
                      },
                    ),
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.pop(ctx),
                child: Text(tr.fechar),
              ),
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: tokens.primary,
                  foregroundColor: tokens.onPrimary,
                ),
                icon: installing
                    ? SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: tokens.onPrimary,
                        ),
                      )
                    : const Icon(Icons.security_update_good, size: 16),
                label: Text(
                  installing
                      ? tr.configurando
                      : tr.instalarAtualizarEmTodosOsNavegadores,
                ),
                onPressed: installing
                    ? null
                    : () async {
                        setDialogState(() => installing = true);
                        try {
                          final ac = await getAntiCheatState();
                          if (!ctx.mounted) return;
                          await runUnifiedBrowserSetupFlow(
                            ctx,
                            isAntiCheatActive: ac.isActive,
                            onRefresh: refreshDialog,
                            onFeedback: showSnack,
                            onPolkitFallback: () async {
                              final launched = await ChronosGuardService.launchInstallerInTerminal();
                              if (!launched) {
                                final cmd = ChronosGuardService.getInstallCliCommand();
                                await Clipboard.setData(ClipboardData(text: cmd));
                                showSnack(tr.comandoGuardCopiadoParaOTerminal, false);
                              }
                            },
                          );
                        } finally {
                          if (ctx.mounted) setDialogState(() => installing = false);
                        }
                      },
              ),
            ],
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return const Center(child: CircularProgressIndicator());
    }

    final tokens = context.tokens;

    return Column(
      children: [
        TabBar(
          controller: _tabController,
          indicatorColor: tokens.primary,
          tabs: [
            Tab(
              icon: const Icon(Icons.lock_clock),
              text: tr.sessoesBloqueiosP0(_rules.length),
            ),
            Tab(
              icon: const Icon(Icons.verified_user),
              text: tr.listaBrancaWhitelistP0(_parsedWhitelist.totalCount),
            ),
          ],
        ),
        _buildConflictsBanner(),
        Expanded(
          child: TabBarView(
            controller: _tabController,
            children: [
              _buildRulesList(),
              _buildWhitelistList(),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildConflictsBanner() {
    List<ConflictDto> conflicts;
    try {
      conflicts = getConflicts();
    } catch (_) {
      conflicts = const [];
    }
    if (conflicts.isEmpty) return const SizedBox.shrink();

    final tokens = context.tokens;
    return Container(
      width: double.infinity,
      margin: EdgeInsets.fromLTRB(context.space(4), context.space(2) + 2, context.space(4), 0),
      padding: EdgeInsets.all(context.space(2) + 2),
      decoration: BoxDecoration(
        color: tokens.warning.withValues(alpha: 0.15),
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        border: Border.all(color: tokens.warning.withValues(alpha: 0.4)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.warning_amber_rounded, color: tokens.warning, size: 18),
              const SizedBox(width: 8),
              Expanded(
                child: Text(
                  tr.conflitosEncontradosP0(conflicts.length),
                  style: context.text.titleSmall?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.warning,
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          const SizedBox(height: 4),
          for (final c in conflicts.take(6))
            Text(
              '• ${c.message}',
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
          if (conflicts.length > 6)
            Text(
              tr.eMaisP0(conflicts.length - 6),
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
        ],
      ),
    );
  }

  Widget _buildRulesList() {
    final tokens = context.tokens;

    return Column(
      children: [
        Padding(
          padding: EdgeInsets.symmetric(horizontal: context.space(4), vertical: context.space(3)),
          child: SizedBox(
            width: double.infinity,
            child: Wrap(
              alignment: WrapAlignment.spaceBetween,
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: context.space(3),
              runSpacing: context.space(2),
              children: [
                Text(
                  tr.sessoesConfiguradasP0(_rules.length),
                  style: context.text.titleMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
                Wrap(
                  spacing: context.space(2),
                  runSpacing: context.space(2),
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (!_isAndroid)
                      OutlinedButton.icon(
                        icon: Icon(Icons.extension, size: 16, color: tokens.info),
                        label: Text(
                          tr.extensaoWeb,
                          style: context.text.labelLarge?.copyWith(color: tokens.info),
                        ),
                        onPressed: _showExtensionDialog,
                      ),
                    FilledButton.icon(
                      icon: const Icon(Icons.add, size: 18),
                      label: Text(tr.novaSessaoDeBloqueio),
                      onPressed: _openAddRuleDialog,
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
        Expanded(
          child: _rules.isEmpty
              ? Center(
                  child: Text(
                    tr.nenhumaSessaoCriadaAindaCliqueEm,
                    textAlign: TextAlign.center,
                    style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                  ),
                )
              : ListView.separated(
                  padding: EdgeInsets.symmetric(horizontal: context.space(4), vertical: context.space(2)),
                  itemCount: _rules.length,
                  separatorBuilder: (_, _) => SizedBox(height: context.space(2)),
                  itemBuilder: (context, index) {
                    final rule = _rules[index];
                    final isSelected = rule.entityId == widget.activeEntityId;
                    final isExpanded = _expandedRuleIds.contains(rule.entityId);
                    final isRatchetActive = rule.ratchetLockedUntilUtc != null &&
                        rule.ratchetLockedUntilUtc! >
                            DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
                    final typeColor = _getColorForType(rule.targetType, tokens);
                    final (appsList, sitesList) = _parseRuleAppsAndSites(rule);
                    final twBadge = _extractTimeWindowBadge(rule.scheduleJson);
                    final isGuardianManaged =
                        _isParentalChild && _guardianManagedRuleIds.contains(rule.entityId);

                    return ChronosCard(
                      key: ValueKey('rule_card_${rule.entityId}'),
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(tokens.radiusMd),
                        side: BorderSide(
                          color: isSelected ? tokens.primary : tokens.border,
                          width: isSelected ? (tokens.borderWidth * 1.5) : tokens.borderWidth,
                        ),
                      ),
                      color: isSelected ? tokens.primary.withValues(alpha: 0.12) : tokens.cardBg,
                      child: Padding(
                        padding: EdgeInsets.all(context.space(3) + 2),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Row(
                              children: [
                                Expanded(
                                  child: InkWell(
                                    borderRadius: BorderRadius.circular(tokens.radiusMd),
                                    onTap: () {
                                      setState(() {
                                        if (isExpanded) {
                                          _expandedRuleIds.remove(rule.entityId);
                                        } else {
                                          _expandedRuleIds.add(rule.entityId);
                                        }
                                      });
                                    },
                                    child: Row(
                                      children: [
                                        CircleAvatar(
                                          backgroundColor: rule.isBlockedCompletely
                                              ? tokens.danger
                                              : (isSelected ? tokens.primary : tokens.mutedBg),
                                          child: PhosphorIcon(
                                            resolveRuleIcon(
                                              rule.icon,
                                              targetType: rule.targetType,
                                              isBlocked: rule.isBlockedCompletely,
                                              style: tokens.iconWeight,
                                            ),
                                            color: rule.isBlockedCompletely
                                                ? tokens.onDanger
                                                : (isSelected ? tokens.onPrimary : tokens.text),
                                          ),
                                        ),
                                        const SizedBox(width: 14),
                                        Expanded(
                                          child: Column(
                                            crossAxisAlignment: CrossAxisAlignment.start,
                                            children: [
                                              Wrap(
                                                spacing: 6,
                                                runSpacing: 4,
                                                crossAxisAlignment: WrapCrossAlignment.center,
                                                children: [
                                                  Text(
                                                    rule.displayName,
                                                    style: context.text.titleMedium?.copyWith(
                                                      fontWeight: FontWeight.bold,
                                                      color: tokens.text,
                                                    ),
                                                  ),
                                                  Container(
                                                    padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                                    decoration: BoxDecoration(
                                                      color: typeColor.withValues(alpha: 0.15),
                                                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                                                      border: Border.all(color: typeColor, width: tokens.borderWidth),
                                                    ),
                                                    child: Text(
                                                      rule.targetType,
                                                      style: context.text.labelSmall?.copyWith(
                                                        fontWeight: FontWeight.bold,
                                                        // Type color stays on border/tint; text must stay legible.
                                                        color: tokens.text,
                                                      ),
                                                    ),
                                                  ),
                                                  if (twBadge != null)
                                                    Container(
                                                      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                                      decoration: BoxDecoration(
                                                        color: tokens.warning.withValues(alpha: 0.15),
                                                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                                                        border: Border.all(color: tokens.warning, width: tokens.borderWidth),
                                                      ),
                                                      child: Text(
                                                        twBadge,
                                                        style: context.text.labelSmall?.copyWith(
                                                          fontWeight: FontWeight.bold,
                                                          color: tokens.warning,
                                                        ),
                                                      ),
                                                    ),
                                                  if (isGuardianManaged)
                                                    Container(
                                                      key: ValueKey('guardian_badge_${rule.entityId}'),
                                                      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                                      decoration: BoxDecoration(
                                                        color: tokens.accent.withValues(alpha: 0.15),
                                                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                                                        border: Border.all(color: tokens.accent, width: tokens.borderWidth),
                                                      ),
                                                      child: Text(
                                                        tr.definidaPeloResponsavel,
                                                        style: context.text.labelSmall?.copyWith(
                                                          fontWeight: FontWeight.bold,
                                                          color: tokens.accent,
                                                        ),
                                                      ),
                                                    ),
                                                  if (isSelected)
                                                    Container(
                                                      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                                      decoration: BoxDecoration(
                                                        color: tokens.primary,
                                                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                                                      ),
                                                      child: Text(
                                                        'MONITORANDO',
                                                        style: context.text.labelSmall?.copyWith(
                                                          fontWeight: FontWeight.bold,
                                                          color: tokens.onPrimary,
                                                        ),
                                                      ),
                                                    ),
                                                ],
                                              ),
                                              if ((rule.reason ?? '').trim().isNotEmpty)
                                                Padding(
                                                  padding: EdgeInsets.only(top: context.space(1)),
                                                  child: Text(
                                                    '“${rule.reason!.trim()}”',
                                                    maxLines: 2,
                                                    overflow: TextOverflow.ellipsis,
                                                    style: context.text.bodySmall?.copyWith(
                                                      fontStyle: FontStyle.italic,
                                                      color: tokens.mutedText,
                                                    ),
                                                  ),
                                                ),
                                              const SizedBox(height: 4),
                                              Text(
                                                _ruleQuotaSummary(rule),
                                                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                                              ),
                                              if (rule.breathSeconds.toInt() > 0)
                                                Padding(
                                                  padding: const EdgeInsets.only(top: 4),
                                                  child: Row(
                                                    children: [
                                                      Icon(Icons.hourglass_bottom_rounded, size: 14, color: tokens.warning),
                                                      const SizedBox(width: 4),
                                                      Text(
                                                        '${tr.respiroAntesDeAbrir}: ${tr.respiroSegundos(rule.breathSeconds.toInt())}',
                                                        style: context.text.labelSmall?.copyWith(color: tokens.warning),
                                                      ),
                                                    ],
                                                  ),
                                                ),
                                              if (isRatchetActive)
                                                Padding(
                                                  padding: const EdgeInsets.only(top: 4),
                                                  child: Row(
                                                    children: [
                                                      Icon(Icons.lock_clock, size: 14, color: tokens.warning),
                                                      const SizedBox(width: 4),
                                                      Expanded(
                                                        child: Text(
                                                          tr.catracaTravadaAumentosProibidos,
                                                          style: context.text.labelSmall?.copyWith(color: tokens.warning),
                                                          overflow: TextOverflow.ellipsis,
                                                        ),
                                                      ),
                                                    ],
                                                  ),
                                                ),
                                            ],
                                          ),
                                        ),
                                      ],
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 8),
                                LayoutBuilder(
                                  builder: (context, constraints) {
                                    final screenWidth = MediaQuery.of(context).size.width;
                                    final isCompact = screenWidth < 800;

                                    if (isCompact) {
                                      return Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: [
                                          A11ySafeTooltip(
                                            message: isExpanded ? tr.recolher : tr.expandir,
                                            child: IconButton(
                                              key: ValueKey('rule_expand_${rule.entityId}'),
                                              icon: Icon(
                                                isExpanded ? Icons.expand_less : Icons.expand_more,
                                                color: tokens.primary,
                                                size: 20,
                                              ),
                                              onPressed: () {
                                                setState(() {
                                                  if (isExpanded) {
                                                    _expandedRuleIds.remove(rule.entityId);
                                                  } else {
                                                    _expandedRuleIds.add(rule.entityId);
                                                  }
                                                });
                                              },
                                            ),
                                          ),
                                          A11ySafeTooltip(
                                            message: _editarGrupoLabel(context),
                                            child: IconButton(
                                              key: ValueKey('rule_edit_${rule.entityId}'),
                                              icon: Icon(Icons.edit_outlined, color: tokens.primary, size: 20),
                                              onPressed: () => _editRule(rule),
                                            ),
                                          ),
                                          PopupMenuButton<String>(
                                            icon: Icon(Icons.more_vert, color: tokens.mutedText, size: 20),
                                            onSelected: (val) {
                                              if (val == 'edit') {
                                                _editRule(rule);
                                              } else if (val == 'select') {
                                                widget.onSelectEntity(rule.entityId);
                                              } else if (val == 'block') {
                                                _toggleBlock(rule.entityId, rule.isBlockedCompletely);
                                              } else if (val == 'delete') {
                                                _deleteRule(rule.entityId);
                                              }
                                            },
                                            itemBuilder: (ctx) => [
                                              PopupMenuItem(
                                                value: 'edit',
                                                child: Row(
                                                  children: [
                                                    Icon(Icons.edit_outlined, color: tokens.primary, size: 16),
                                                    const SizedBox(width: 8),
                                                    Text(_editarGrupoLabel(context)),
                                                  ],
                                                ),
                                              ),
                                              PopupMenuItem(
                                                value: 'select',
                                                child: Row(
                                                  children: [
                                                    Icon(
                                                      isSelected ? Icons.radio_button_checked : Icons.radio_button_unchecked,
                                                      color: tokens.primary,
                                                      size: 16,
                                                    ),
                                                    const SizedBox(width: 8),
                                                    Text(tr.focarNoDashboard),
                                                  ],
                                                ),
                                              ),
                                              if (!(isGuardianManaged && rule.isBlockedCompletely))
                                                PopupMenuItem(
                                                  value: 'block',
                                                  child: Row(
                                                    children: [
                                                      Icon(
                                                        rule.isBlockedCompletely ? Icons.lock_open : Icons.lock,
                                                        color: rule.isBlockedCompletely ? tokens.success : tokens.danger,
                                                        size: 16,
                                                      ),
                                                      const SizedBox(width: 8),
                                                      Text(rule.isBlockedCompletely ? tr.desbloquear : tr.bloquearCompletamente),
                                                    ],
                                                  ),
                                                ),
                                              if (!isGuardianManaged)
                                                PopupMenuItem(
                                                  value: 'delete',
                                                  child: Row(
                                                    children: [
                                                      Icon(Icons.delete_outline, color: tokens.danger, size: 16),
                                                      const SizedBox(width: 8),
                                                      Text(tr.removerSessao),
                                                    ],
                                                  ),
                                                ),
                                            ],
                                          ),
                                        ],
                                      );
                                    }

                                    return Row(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        A11ySafeTooltip(
                                          message: isExpanded ? tr.recolherItensDaSessao : tr.expandirParaVerTodosOsApps,
                                          child: IconButton(
                                            key: ValueKey('rule_expand_${rule.entityId}'),
                                            icon: Icon(
                                              isExpanded ? Icons.expand_less : Icons.expand_more,
                                              color: tokens.primary,
                                            ),
                                            onPressed: () {
                                              setState(() {
                                                if (isExpanded) {
                                                  _expandedRuleIds.remove(rule.entityId);
                                                } else {
                                                  _expandedRuleIds.add(rule.entityId);
                                                }
                                              });
                                            },
                                          ),
                                        ),
                                        A11ySafeTooltip(
                                          message: _editarGrupoLabel(context),
                                          child: IconButton(
                                            key: ValueKey('rule_edit_${rule.entityId}'),
                                            icon: Icon(Icons.edit_outlined, color: tokens.primary),
                                            onPressed: () => _editRule(rule),
                                          ),
                                        ),
                                        A11ySafeTooltip(
                                          message: isSelected ? tr.sessaoSelecionada : tr.focarNoDashboard,
                                          child: IconButton(
                                            icon: Icon(
                                              isSelected ? Icons.radio_button_checked : Icons.radio_button_unchecked,
                                              color: isSelected ? tokens.primary : tokens.mutedText,
                                            ),
                                            onPressed: () => widget.onSelectEntity(rule.entityId),
                                          ),
                                        ),
                                        if (!(isGuardianManaged && rule.isBlockedCompletely))
                                          A11ySafeTooltip(
                                            message: rule.isBlockedCompletely ? tr.desbloquear : tr.bloquearCompletamente,
                                            child: IconButton(
                                              icon: Icon(
                                                rule.isBlockedCompletely ? Icons.lock : Icons.lock_open,
                                                color: rule.isBlockedCompletely ? tokens.danger : tokens.success,
                                              ),
                                              onPressed: () => _toggleBlock(rule.entityId, rule.isBlockedCompletely),
                                            ),
                                          ),
                                        if (!isGuardianManaged)
                                          A11ySafeTooltip(
                                            message: tr.removerSessao,
                                            child: IconButton(
                                              key: ValueKey('rule_delete_${rule.entityId}'),
                                              icon: Icon(Icons.delete_outline, color: tokens.mutedText),
                                              onPressed: () => _deleteRule(rule.entityId),
                                            ),
                                          ),
                                      ],
                                    );
                                  },
                                ),
                              ],
                            ),
                            if (isExpanded) ...[
                              const SizedBox(height: 10),
                              Divider(color: tokens.border, height: 1),
                              const SizedBox(height: 10),
                              if (appsList.isNotEmpty) ...[
                                Text(
                                  tr.aplicativosBloqueadosP0(appsList.length),
                                  style: context.text.labelMedium?.copyWith(
                                    fontWeight: FontWeight.bold,
                                    color: tokens.accent,
                                  ),
                                ),
                                const SizedBox(height: 6),
                                Column(
                                  crossAxisAlignment: CrossAxisAlignment.stretch,
                                  children: appsList.map((appItem) {
                                    return Container(
                                      margin: const EdgeInsets.only(bottom: 6),
                                      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                                      decoration: BoxDecoration(
                                        color: tokens.accent.withValues(alpha: 0.12),
                                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                                        border: Border.all(color: tokens.accent.withValues(alpha: 0.3)),
                                      ),
                                      child: Row(
                                        children: [
                                          Icon(Icons.apps, size: 16, color: tokens.accent),
                                          const SizedBox(width: 10),
                                          Expanded(
                                            child: Text(
                                              appItem.name,
                                              style: context.text.bodyMedium?.copyWith(
                                                fontWeight: FontWeight.w600,
                                                color: tokens.text,
                                              ),
                                              overflow: TextOverflow.ellipsis,
                                            ),
                                          ),
                                          A11ySafeTooltip(
                                            message: tr.removerP0DoGrupoAntiCheat(appItem.name),
                                            child: IconButton(
                                              icon: Icon(Icons.delete_outline, size: 18, color: tokens.danger),
                                              onPressed: () => _removeAppFromRule(rule, appItem.raw, appItem.name),
                                            ),
                                          ),
                                        ],
                                      ),
                                    );
                                  }).toList(),
                                ),
                                const SizedBox(height: 10),
                              ],
                              if (sitesList.isNotEmpty) ...[
                                Text(
                                  tr.sitesEPalavrasChaveBloqueadosP0(sitesList.length),
                                  style: context.text.labelMedium?.copyWith(
                                    fontWeight: FontWeight.bold,
                                    color: tokens.info,
                                  ),
                                ),
                                const SizedBox(height: 6),
                                Wrap(
                                  spacing: 6,
                                  runSpacing: 6,
                                  children: sitesList.map((site) {
                                    return Container(
                                      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
                                      decoration: BoxDecoration(
                                        color: tokens.info.withValues(alpha: 0.12),
                                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                                        border: Border.all(color: tokens.info.withValues(alpha: 0.4)),
                                      ),
                                      child: Row(
                                        mainAxisSize: MainAxisSize.min,
                                        children: [
                                          Icon(Icons.public, size: 13, color: tokens.info),
                                          const SizedBox(width: 5),
                                          Text(
                                            site,
                                            style: context.text.bodySmall?.copyWith(color: tokens.text),
                                          ),
                                        ],
                                      ),
                                    );
                                  }).toList(),
                                ),
                              ],
                              if (appsList.isEmpty && sitesList.isEmpty)
                                Text(
                                  tr.nenhumAplicativoOuSiteListadoNesta,
                                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                                ),
                            ],
                          ],
                        ),
                      ),
                    );
                  },
                ),
        ),
      ],
    );
  }

  Widget _buildWhitelistList() {
    final tokens = context.tokens;
    final parsed = _parsedWhitelist;

    return Column(
      children: [
        Padding(
          padding: EdgeInsets.symmetric(horizontal: context.space(4), vertical: context.space(3)),
          child: SizedBox(
            width: double.infinity,
            child: Wrap(
              alignment: WrapAlignment.spaceBetween,
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: context.space(3),
              runSpacing: context.space(2),
              children: [
                Text(
                  parsed.totalCount > 0 ? '${tr.listaBranca} (${parsed.totalCount})' : tr.listaBranca,
                  style: context.text.titleMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
                FilledButton.icon(
                  key: const ValueKey('add_whitelist_items_button'),
                  icon: const Icon(Icons.add, size: 18),
                  label: Text(tr.adicionarItensAListaBranca),
                  onPressed: _openAddWhitelistDialog,
                ),
              ],
            ),
          ),
        ),
        Expanded(
          child: parsed.isEmpty
              ? Center(
                  child: Padding(
                    padding: EdgeInsets.all(context.space(4)),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Icon(Icons.shield_outlined, size: 48, color: tokens.mutedText),
                        const SizedBox(height: 12),
                        Text(
                          tr.nenhumItemNaListaBranca,
                          textAlign: TextAlign.center,
                          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                        ),
                      ],
                    ),
                  ),
                )
              : ListView(
                  padding: EdgeInsets.symmetric(horizontal: context.space(4), vertical: context.space(2)),
                  children: [
                    Container(
                      padding: const EdgeInsets.all(12),
                      margin: const EdgeInsets.only(bottom: 12),
                      decoration: BoxDecoration(
                        color: tokens.primary.withValues(alpha: 0.08),
                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                        border: Border.all(color: tokens.primary.withValues(alpha: 0.3)),
                      ),
                      child: Row(
                        children: [
                          Icon(Icons.shield, color: tokens.primary, size: 20),
                          const SizedBox(width: 10),
                          Expanded(
                            child: Text(
                              tr.itensProtegidosContraContagemDeTempo,
                              style: context.text.bodySmall?.copyWith(color: tokens.text),
                            ),
                          ),
                        ],
                      ),
                    ),
                    if (parsed.apps.isNotEmpty) ...[
                      Text(
                        tr.aplicativosProtegidosP0(parsed.apps.length),
                        style: context.text.labelMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: tokens.accent,
                        ),
                      ),
                      const SizedBox(height: 8),
                      ...parsed.apps.map((appItem) {
                        return Container(
                          key: ValueKey('whitelist_app_${appItem.raw}'),
                          margin: const EdgeInsets.only(bottom: 6),
                          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                          decoration: BoxDecoration(
                            color: tokens.accent.withValues(alpha: 0.12),
                            borderRadius: BorderRadius.circular(tokens.radiusSm),
                            border: Border.all(color: tokens.accent.withValues(alpha: 0.3)),
                          ),
                          child: Row(
                            children: [
                              Icon(Icons.shield, size: 16, color: tokens.accent),
                              const SizedBox(width: 10),
                              Expanded(
                                child: Text(
                                  appItem.name,
                                  style: context.text.bodyMedium?.copyWith(
                                    fontWeight: FontWeight.w600,
                                    color: tokens.text,
                                  ),
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ),
                              A11ySafeTooltip(
                                message: tr.removerP0DaListaBranca(appItem.name),
                                child: IconButton(
                                  icon: Icon(Icons.delete_outline, size: 18, color: tokens.danger),
                                  onPressed: () => _removeAppFromWhitelist(appItem),
                                ),
                              ),
                            ],
                          ),
                        );
                      }),
                      const SizedBox(height: 12),
                    ],
                    if (parsed.sites.isNotEmpty) ...[
                      Text(
                        tr.sitesEPalavrasProtegidosP0(parsed.sites.length),
                        style: context.text.labelMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: tokens.info,
                        ),
                      ),
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: parsed.sites.map<Widget>((site) {
                          return Chip(
                            key: ValueKey('whitelist_site_$site'),
                            backgroundColor: tokens.info.withValues(alpha: 0.15),
                            side: BorderSide(color: tokens.info.withValues(alpha: 0.3)),
                            avatar: Icon(Icons.public, size: 14, color: tokens.info),
                            label: Text(
                              site,
                              style: context.text.bodySmall?.copyWith(color: tokens.text),
                            ),
                            deleteIcon: Icon(Icons.close, size: 16, color: tokens.danger),
                            deleteButtonTooltipMessage: tr.removerP0DaListaBranca(site),
                            onDeleted: () => _removeSiteFromWhitelist(site),
                          );
                        }).toList(),
                      ),
                      const SizedBox(height: 12),
                    ],
                    if (parsed.keywords.isNotEmpty) ...[
                      Text(
                        'Palavras-chave (${parsed.keywords.length})',
                        style: context.text.labelMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: tokens.warning,
                        ),
                      ),
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: parsed.keywords.map<Widget>((kw) {
                          return Chip(
                            key: ValueKey('whitelist_kw_$kw'),
                            backgroundColor: tokens.warning.withValues(alpha: 0.15),
                            side: BorderSide(color: tokens.warning.withValues(alpha: 0.3)),
                            avatar: Icon(Icons.vpn_key_outlined, size: 14, color: tokens.warning),
                            label: Text(
                              kw,
                              style: context.text.bodySmall?.copyWith(color: tokens.text),
                            ),
                            deleteIcon: Icon(Icons.close, size: 16, color: tokens.danger),
                            deleteButtonTooltipMessage: tr.removerP0DaListaBranca(kw),
                            onDeleted: () => _removeKeywordFromWhitelist(kw),
                          );
                        }).toList(),
                      ),
                      const SizedBox(height: 12),
                    ],
                    if (parsed.ytTypes.isNotEmpty) ...[
                      Text(
                        tr.tiposDoYoutubePermitidosP0(parsed.ytTypes.length),
                        style: context.text.labelMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: tokens.danger,
                        ),
                      ),
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 6,
                        runSpacing: 6,
                        children: parsed.ytTypes.map<Widget>((t) {
                          return Chip(
                            key: ValueKey('whitelist_yt_${t.type}'),
                            backgroundColor: tokens.danger.withValues(alpha: 0.15),
                            side: BorderSide(color: tokens.danger.withValues(alpha: 0.3)),
                            avatar: Icon(Icons.play_circle_outline, size: 14, color: tokens.danger),
                            label: Text(
                              t.label,
                              style: context.text.bodySmall?.copyWith(color: tokens.text),
                            ),
                            deleteIcon: Icon(Icons.close, size: 16, color: tokens.danger),
                            deleteButtonTooltipMessage: tr.removerP0DaListaBranca(t.label),
                            onDeleted: () => _removeYtTypeFromWhitelist(t.type, t.label),
                          );
                        }).toList(),
                      ),
                    ],
                  ],
                ),
        ),
      ],
    );
  }
}
