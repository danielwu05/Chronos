import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/main.dart' show themeModeNotifier;
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../support/fake_rust_api.dart';

class _EditRuleFakeApi extends FakeRustLibApi {
  bool antiCheatActive = false;
  String? lastSavedEntityId;
  String? lastSavedDisplayName;
  String? lastSavedPattern;
  String? lastSavedReason;
  String? lastSavedIcon;
  bool? lastSaveSuccess;
  int saveRuleCalls = 0;

  void resetTracking() {
    antiCheatActive = false;
    lastSavedEntityId = null;
    lastSavedDisplayName = null;
    lastSavedPattern = null;
    lastSavedReason = null;
    lastSavedIcon = null;
    lastSaveSuccess = null;
    saveRuleCalls = 0;
  }

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async =>
      AntiCheatStateDto(
        isActive: antiCheatActive,
        mode: antiCheatActive ? 'CHALLENGE' : 'NONE',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  Future<ActionFeedback> crateApiSimpleSaveRule({
    required String entityId,
    required String displayName,
    required PlatformInt64 dailyQuotaSeconds,
    required String mode,
    required String targetType,
    required String pattern,
    PlatformInt64? weekendQuotaSeconds,
    String? scheduleJson,
  }) async {
    saveRuleCalls++;
    lastSavedEntityId = entityId;
    lastSavedDisplayName = displayName;
    lastSavedPattern = pattern;
    if (rules != null) {
      final idx = rules!.indexWhere((r) => r.entityId == entityId);
      if (idx != -1) {
        final old = rules![idx];
        final unchanged =
            old.dailyQuotaSeconds == dailyQuotaSeconds &&
            old.mode == mode &&
            old.targetType == targetType &&
            old.pattern == pattern &&
            (old.weekendQuotaSeconds ?? 0) == (weekendQuotaSeconds ?? 0) &&
            (old.scheduleJson ?? '') == (scheduleJson ?? '');
        if (antiCheatActive && !unchanged) {
          lastSaveSuccess = false;
          return const ActionFeedback(
            success: false,
            message: 'Modo Anti-Burla ativo!',
          );
        }
        lastSaveSuccess = true;
        rules![idx] = RuleItemDto(
          entityId: entityId,
          displayName: displayName,
          dailyQuotaSeconds: dailyQuotaSeconds,
          isBlockedCompletely: old.isBlockedCompletely,
          mode: mode,
          ratchetLockedUntilUtc: old.ratchetLockedUntilUtc,
          updatedAtUtc: old.updatedAtUtc,
          targetType: targetType,
          pattern: pattern,
          weekendQuotaSeconds: weekendQuotaSeconds,
          scheduleJson: scheduleJson,
          reason: old.reason,
          icon: old.icon,
          breathSeconds: old.breathSeconds,
        );
      }
    }
    return const ActionFeedback(success: true, message: 'Regra salva!');
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetRuleReason({
    required String entityId,
    required String reason,
  }) async {
    lastSavedReason = reason;
    if (rules != null) {
      final idx = rules!.indexWhere((r) => r.entityId == entityId);
      if (idx != -1) {
        final old = rules![idx];
        rules![idx] = RuleItemDto(
          entityId: old.entityId,
          displayName: old.displayName,
          dailyQuotaSeconds: old.dailyQuotaSeconds,
          isBlockedCompletely: old.isBlockedCompletely,
          mode: old.mode,
          ratchetLockedUntilUtc: old.ratchetLockedUntilUtc,
          updatedAtUtc: old.updatedAtUtc,
          targetType: old.targetType,
          pattern: old.pattern,
          weekendQuotaSeconds: old.weekendQuotaSeconds,
          scheduleJson: old.scheduleJson,
          reason: reason,
          icon: old.icon,
          breathSeconds: old.breathSeconds,
        );
      }
    }
    return const ActionFeedback(success: true, message: '');
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetRuleIcon({
    required String entityId,
    String? icon,
  }) async {
    lastSavedIcon = icon;
    return super.crateApiSimpleSetRuleIcon(entityId: entityId, icon: icon);
  }
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late _EditRuleFakeApi fakeApi;

  setUpAll(() {
    fakeApi = _EditRuleFakeApi();
    RustLib.initMock(api: fakeApi);
  });

  Widget buildTestApp({required Brightness brightness}) {
    themeModeNotifier.value =
        brightness == Brightness.dark ? ThemeMode.dark : ThemeMode.light;
    activeStyle.value = ChronosStyleId.minimalSlate;

    return MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(activeStyle.value).toThemeData(brightness),
      home: Scaffold(
        body: RulesView(
          activeEntityId: 'youtube.com',
          onSelectEntity: (_) {},
          onRulesUpdated: () {},
        ),
      ),
    );
  }

  for (final brightness in [Brightness.light, Brightness.dark]) {
    final modeLabel = brightness == Brightness.dark ? 'dark' : 'light';

    testWidgets(
      'RulesView collapsible lists expand and collapse properly in $modeLabel mode',
      (tester) async {
        tester.view.physicalSize = const Size(1200, 900);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        await tester.pumpWidget(buildTestApp(brightness: brightness));
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);

        // 1. Rules list loaded with 3 items from FakeRustLibApi
        expect(find.text('YouTube'), findsOneWidget);
        expect(find.text('Reddit'), findsOneWidget);
        expect(find.text('Steam'), findsOneWidget);

        // 2. Starts collapsed: items are not expanded yet
        expect(find.text('youtube.com'), findsNothing);
        expect(find.text('reddit.com'), findsNothing);

        // 3. Tap to expand YouTube rule
        final ytExpandBtn = find.byKey(const ValueKey('rule_expand_youtube.com'));
        expect(ytExpandBtn, findsOneWidget);
        await tester.tap(ytExpandBtn);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        // Now expanded: youtube.com site chip is visible
        expect(find.text('youtube.com'), findsOneWidget);

        // 4. Tap again to collapse YouTube rule
        await tester.tap(ytExpandBtn);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        expect(find.text('youtube.com'), findsNothing);

        // 5. Expand Reddit rule
        final redditExpandBtn = find.byKey(const ValueKey('rule_expand_reddit.com'));
        expect(redditExpandBtn, findsOneWidget);
        await tester.tap(redditExpandBtn);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        expect(find.text('reddit.com'), findsOneWidget);

        // Collapse Reddit rule
        await tester.tap(redditExpandBtn);
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);
        expect(find.text('reddit.com'), findsNothing);

        // 6. Switch to Whitelist tab
        await tester.tap(find.byIcon(Icons.verified_user));
        await tester.pumpAndSettle();

        expect(tester.takeException(), isNull);

        // All items from migrated groups are visible in the single whitelist list
        expect(find.text('arxiv.org'), findsOneWidget);
        expect(find.text('docs.python.org'), findsOneWidget);
        expect(find.text('github.com'), findsOneWidget);
        expect(find.text('linear.app'), findsOneWidget);
      },
    );
  }

  testWidgets('Editar grupo loads and saves name, apps, reason and icon in full dialog', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    tester.view.physicalSize = const Size(1200, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.resetTracking();
    fakeApi.rules = [
      RuleItemDto(
        entityId: 'group_estudos',
        displayName: 'Estudos',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(1700000000),
        targetType: 'GROUP',
        pattern: '{"apps":[{"name":"Firefox","exec":"firefox"}],"sites":["arxiv.org"]}',
        scheduleJson: '{"days":[1,2,3,4,5]}',
        reason: 'Motivo inicial',
        icon: 'bookOpen',
        breathSeconds: 0,
      ),
    ];
    addTearDown(() {
      fakeApi.resetTracking();
      fakeApi.rules = null;
    });

    await tester.pumpWidget(buildTestApp(brightness: Brightness.light));
    await tester.pumpAndSettle();

    // Old partial actions must be gone; single "Editar grupo" action is present.
    expect(find.byIcon(Icons.timer_outlined), findsNothing);
    expect(find.byIcon(Icons.library_add_outlined), findsNothing);
    final editBtn = find.byKey(const ValueKey('rule_edit_group_estudos'));
    expect(editBtn, findsOneWidget);

    await tester.tap(editBtn);
    await tester.pumpAndSettle();

    // Loaded fields: name, reason, 1 app + 1 site.
    expect(find.text('Editar Sessão de Foco'), findsOneWidget);
    expect(find.text('Estudos'), findsWidgets);
    expect(find.text('Motivo inicial'), findsOneWidget);
    expect(find.text('1 apps • 1 sites'), findsOneWidget);

    // Edit name and reason.
    final textFields = find.byType(TextField);
    await tester.enterText(textFields.at(0), 'Estudos Avançados');
    await tester.enterText(textFields.at(1), 'Foco para prova');
    await tester.pumpAndSettle();

    // Change icon to graduationCap.
    await tester.tap(find.byKey(const ValueKey('choose_rule_icon_button')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('icon_choice_graduationCap')));
    await tester.pumpAndSettle();

    // Add Steam app.
    await tester.ensureVisible(find.text('Steam'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Steam'));
    await tester.pumpAndSettle();
    expect(find.text('2 apps • 1 sites'), findsOneWidget);

    // Advance to step 1 and save.
    await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();

    expect(fakeApi.saveRuleCalls, 1);
    expect(fakeApi.lastSavedEntityId, 'group_estudos');
    expect(fakeApi.lastSavedDisplayName, 'Estudos Avançados');
    final savedPattern = jsonDecode(fakeApi.lastSavedPattern!) as Map<String, dynamic>;
    final savedExecs = (savedPattern['apps'] as List)
        .map((a) => (a as Map)['exec'])
        .toList();
    expect(savedExecs, containsAll(<String>['firefox', 'steam']));
    expect(savedPattern['sites'], contains('arxiv.org'));
    expect(fakeApi.lastSavedReason, 'Foco para prova');
    expect(fakeApi.lastSavedIcon, 'graduationCap');
    expect(find.text('Estudos Avançados'), findsOneWidget);
    expect(find.textContaining('Foco para prova'), findsOneWidget);
  });

  testWidgets('Editar grupo with Anti-Burla active saves reason/icon and refuses loosening', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    tester.view.physicalSize = const Size(1200, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    fakeApi.resetTracking();
    fakeApi.antiCheatActive = true;
    fakeApi.rules = [
      RuleItemDto(
        entityId: 'group_estudos',
        displayName: 'Estudos',
        dailyQuotaSeconds: PlatformInt64Util.from(3600),
        isBlockedCompletely: false,
        mode: 'SELF_CONTROL',
        updatedAtUtc: PlatformInt64Util.from(1700000000),
        targetType: 'GROUP',
        pattern: '{"apps":[{"name":"Firefox","exec":"firefox"}],"sites":["arxiv.org"]}',
        scheduleJson: '{"days":[1,2,3,4,5]}',
        reason: 'Motivo inicial',
        icon: 'bookOpen',
        breathSeconds: 0,
      ),
    ];
    addTearDown(() {
      fakeApi.resetTracking();
      fakeApi.rules = null;
    });

    await tester.pumpWidget(buildTestApp(brightness: Brightness.light));
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('rule_edit_group_estudos')));
    await tester.pumpAndSettle();

    // Update name, reason and icon without touching apps/quota/days -> allowed under Anti-Burla.
    final textFields = find.byType(TextField);
    await tester.enterText(textFields.at(0), 'Estudos Renomeado');
    await tester.enterText(textFields.at(1), 'Novo motivo sob anti-burla');
    await tester.tap(find.byKey(const ValueKey('choose_rule_icon_button')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('icon_choice_graduationCap')));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();

    expect(fakeApi.lastSavedDisplayName, 'Estudos Renomeado');
    expect(fakeApi.lastSavedReason, 'Novo motivo sob anti-burla');
    expect(fakeApi.lastSavedIcon, 'graduationCap');
    expect(find.text('Estudos Renomeado'), findsOneWidget);

    // Attempting to remove an app while Anti-Burla is active is refused by saveRule,
    // while reason/icon remain permitted.
    await tester.tap(find.byKey(const ValueKey('rule_edit_group_estudos')));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).at(1), 'Outro motivo');
    await tester.ensureVisible(find.text('Firefox'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Firefox'));
    await tester.pumpAndSettle();
    expect(find.text('0 apps • 1 sites'), findsOneWidget);
    // Keep a site so "Avançar" stays enabled.
    await tester.tap(find.text('Avançar: Tempo de Tela & Regras'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Salvar Grupo de Foco'));
    await tester.pumpAndSettle();
    await tester.pump(const Duration(milliseconds: 500));

    expect(fakeApi.saveRuleCalls, 2);
    expect(fakeApi.lastSaveSuccess, isFalse);
    expect(fakeApi.lastSavedReason, 'Outro motivo');
    expect(find.textContaining('Anti-Burla'), findsWidgets);
  });
}
