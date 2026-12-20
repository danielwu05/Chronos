import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/holidays.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeRulesApi implements RustLibApi {
  final List<RuleItemDto> rules;
  final List<WhitelistGroupDto> whitelistGroups;
  final List<String> deletedRuleIds = [];
  final List<String> restoredRuleIds = [];
  final List<String> deletedWhitelistIds = [];
  final List<String> restoredWhitelistIds = [];
  bool restoreRuleSucceeds = true;

  RuleItemDto? _trashedRule;
  WhitelistGroupDto? _trashedWhitelist;

  _FakeRulesApi({
    required this.rules,
    required this.whitelistGroups,
  });

  @override
  Future<List<RuleItemDto>> crateApiSimpleGetAllRules() async => List.of(rules);

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async =>
      List.of(whitelistGroups);

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async =>
      const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  List<ConflictDto> crateApiSimpleGetConflicts() => const [];

  @override
  List<HolidayQuotaDto> crateApiHolidaysGetHolidayQuotas() => const [];

  @override
  List<YtContentTypeDto> crateApiYoutubeGetYoutubeContentTypes() => const [];

  @override
  Future<ActionFeedback> crateApiSimpleDeleteRule({
    required String entityId,
  }) async {
    deletedRuleIds.add(entityId);
    final idx = rules.indexWhere((r) => r.entityId == entityId);
    if (idx != -1) {
      _trashedRule = rules.removeAt(idx);
    }
    return ActionFeedback(
      success: true,
      message: "Regra '$entityId' removida com sucesso!",
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleRestoreDeletedRule({
    required String entityId,
  }) async {
    restoredRuleIds.add(entityId);
    if (!restoreRuleSucceeds) {
      return const ActionFeedback(
        success: false,
        message: 'Não foi possível desfazer.',
      );
    }
    if (_trashedRule != null && _trashedRule!.entityId == entityId) {
      rules.add(_trashedRule!);
      _trashedRule = null;
    }
    return const ActionFeedback(
      success: true,
      message: 'Exclusão desfeita!',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleSaveWhitelistGroup({
    required String groupId,
    required String displayName,
    required String items,
  }) async {
    final idx = whitelistGroups.indexWhere((g) => g.groupId == groupId);
    final group = WhitelistGroupDto(
      groupId: groupId,
      displayName: displayName,
      items: items,
      createdAtUtc: 0,
    );
    if (idx != -1) {
      whitelistGroups[idx] = group;
    } else {
      whitelistGroups.add(group);
    }
    return const ActionFeedback(
      success: true,
      message: 'ok',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleDeleteWhitelistGroup({
    required String groupId,
  }) async {
    deletedWhitelistIds.add(groupId);
    final idx = whitelistGroups.indexWhere((g) => g.groupId == groupId);
    if (idx != -1) {
      _trashedWhitelist = whitelistGroups.removeAt(idx);
    }
    return const ActionFeedback(
      success: true,
      message: 'Grupo de Lista Branca removido com sucesso!',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleRestoreDeletedWhitelistGroup({
    required String groupId,
  }) async {
    restoredWhitelistIds.add(groupId);
    if (_trashedWhitelist != null && _trashedWhitelist!.groupId == groupId) {
      whitelistGroups.add(_trashedWhitelist!);
      _trashedWhitelist = null;
    }
    return const ActionFeedback(
      success: true,
      message: 'Exclusão desfeita!',
    );
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

RuleItemDto _sampleRule() => const RuleItemDto(
      entityId: 'r1',
      displayName: 'YouTube',
      dailyQuotaSeconds: 1800,
      isBlockedCompletely: false,
      mode: 'SELF_CONTROL',
      ratchetLockedUntilUtc: null,
      updatedAtUtc: 0,
      targetType: 'SITE',
      pattern: 'youtube.com',
      weekendQuotaSeconds: null,
      scheduleJson: null,
      breathSeconds: 0,
    );

WhitelistGroupDto _sampleWhitelist() => const WhitelistGroupDto(
      groupId: 'wl1',
      displayName: 'Estudos',
      items: 'docs.rs',
      createdAtUtc: 0,
    );

Widget _buildHarness({required VoidCallback onRulesUpdated}) {
  setAppLanguageCode('pt-BR');
  return MaterialApp(
    locale: const Locale('pt'),
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    home: Scaffold(
      body: RulesView(
        activeEntityId: '',
        onSelectEntity: (_) {},
        onRulesUpdated: onRulesUpdated,
      ),
    ),
  );
}

void main() {
  testWidgets('excluir regra exibe SnackBar com Desfazer e chama restore', (tester) async {
    tester.view.physicalSize = const Size(1200, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final api = _FakeRulesApi(
      rules: [_sampleRule()],
      whitelistGroups: const [],
    );
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);

    var updatedCalls = 0;
    await tester.pumpWidget(_buildHarness(onRulesUpdated: () => updatedCalls++));
    await tester.pumpAndSettle();

    expect(find.text('YouTube'), findsOneWidget);

    await tester.tap(find.byTooltip(tr.removerSessao));
    await tester.pumpAndSettle();

    expect(api.deletedRuleIds, ['r1']);
    expect(find.text('YouTube'), findsNothing);
    expect(find.widgetWithText(SnackBarAction, 'Desfazer'), findsOneWidget);
    final snackBar = tester.widget<SnackBar>(find.byType(SnackBar));
    expect(snackBar.duration, const Duration(seconds: 10));

    final updatedBeforeUndo = updatedCalls;
    await tester.tap(find.widgetWithText(SnackBarAction, 'Desfazer'));
    await tester.pumpAndSettle();

    expect(api.restoredRuleIds, ['r1']);
    expect(find.text('YouTube'), findsOneWidget);
    expect(updatedCalls, greaterThan(updatedBeforeUndo));
    expect(find.text(tr.exclusaoDesfeita), findsOneWidget);
  });

  testWidgets('remover item da whitelist exibe SnackBar com Desfazer e restaura o item', (tester) async {
    tester.view.physicalSize = const Size(1200, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final api = _FakeRulesApi(
      rules: const [],
      whitelistGroups: [_sampleWhitelist()],
    );
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);

    var updatedCalls = 0;
    await tester.pumpWidget(_buildHarness(onRulesUpdated: () => updatedCalls++));
    await tester.pumpAndSettle();

    // Switch to Whitelist tab
    await tester.tap(find.text(tr.listaBrancaWhitelistP0(1)));
    await tester.pumpAndSettle();
    expect(find.text('docs.rs'), findsOneWidget);

    await tester.tap(find.byTooltip(tr.removerP0DaListaBranca('docs.rs')));
    await tester.pumpAndSettle();

    // Confirm deletion dialog
    await tester.tap(find.widgetWithText(FilledButton, tr.remover));
    await tester.pumpAndSettle();

    expect(find.text('docs.rs'), findsNothing);
    expect(find.widgetWithText(SnackBarAction, 'Desfazer'), findsOneWidget);

    final updatedBeforeUndo = updatedCalls;
    await tester.tap(find.widgetWithText(SnackBarAction, 'Desfazer'));
    await tester.pumpAndSettle();

    expect(find.text('docs.rs'), findsOneWidget);
    expect(updatedCalls, greaterThan(updatedBeforeUndo));
    expect(find.text(tr.exclusaoDesfeita), findsOneWidget);
  });

  testWidgets('exibe mensagem de erro quando restore falha', (tester) async {
    tester.view.physicalSize = const Size(1200, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.reset);

    final api = _FakeRulesApi(
      rules: [_sampleRule()],
      whitelistGroups: const [],
    )..restoreRuleSucceeds = false;
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);

    await tester.pumpWidget(_buildHarness(onRulesUpdated: () {}));
    await tester.pumpAndSettle();

    await tester.tap(find.byTooltip(tr.removerSessao));
    await tester.pumpAndSettle();

    await tester.tap(find.widgetWithText(SnackBarAction, 'Desfazer'));
    await tester.pumpAndSettle();

    expect(api.restoredRuleIds, ['r1']);
    expect(find.text(tr.naoFoiPossivelDesfazer), findsOneWidget);
  });
}
