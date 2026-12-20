import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/db_test_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _TokenStatsFakeApi extends FakeRustLibApi {
  int emergencyTokens = 2;
  int advanceDayCalls = 0;
  int resetClockCalls = 0;

  @override
  Future<DatabaseStatsDto> crateApiSimpleGetDatabaseStats() async =>
      DatabaseStatsDto(
        totalRules: 1,
        totalIntervals: 5,
        totalQuarantineItems: 0,
        emergencyTokens: PlatformInt64Util.from(emergencyTokens),
      );

  @override
  Future<ActionFeedback> crateApiSimpleDevAdvanceDay() async {
    advanceDayCalls++;
    return const ActionFeedback(
      success: true,
      message: 'Dia avançado para 2026-12-03 00:01 (simulado; relógio do sistema intacto).',
    );
  }

  @override
  Future<ActionFeedback> crateApiSimpleDevResetClock() async {
    resetClockCalls++;
    return const ActionFeedback(
      success: true,
      message: 'Relógio simulado restaurado para o relógio real.',
    );
  }
}

LiveEngineTick _tickWithTokens(int tokens) => LiveEngineTick(
      entityId: 'yt',
      displayName: 'YouTube',
      remainingSeconds: 0,
      dailyQuotaSeconds: 1800,
      consumedSeconds: 1800,
      isActiveNow: false,
      isBackgroundPlayback: false,
      isBlocked: true,
      detectedActivityLabel: '',
      ratchetLockedUntilUtc: null,
      emergencyTokensRemaining: PlatformInt64Util.from(tokens),
      leisureLockedUntilUtc: PlatformInt64Util.from(0),
      targetType: 'APP',
      isWeekend: false,
      weekendQuotaSeconds: null,
      activeSessionsJson: '[]',
    );

void main() {
  final fakeApi = _TokenStatsFakeApi();
  setUpAll(() => RustLib.initMock(api: fakeApi));

  setUp(() {
    fakeApi.emergencyTokens = 2;
    fakeApi.advanceDayCalls = 0;
    fakeApi.resetClockCalls = 0;
  });

  testWidgets('DbTestPanel refreshes Tokens Mês when tick or tab changes', (tester) async {
    final tickNotifier = ValueNotifier<LiveEngineTick?>(_tickWithTokens(2));
    final tabNotifier = ValueNotifier<int>(0);
    addTearDown(tickNotifier.dispose);
    addTearDown(tabNotifier.dispose);

    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.brutalist).toThemeData(Brightness.light),
        home: Scaffold(
          body: SingleChildScrollView(
            child: DbTestPanel(
              activeEntityId: 'yt',
              onDbChanged: () {},
              tickListenable: tickNotifier,
              activeTabListenable: tabNotifier,
              devTabIndex: 4,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('2/2'), findsOneWidget);

    // Simulate spending a token outside DbTestPanel -> tick updates to 1 token remaining.
    fakeApi.emergencyTokens = 1;
    tickNotifier.value = _tickWithTokens(1);
    await tester.pumpAndSettle();
    expect(find.text('1/2'), findsOneWidget);
    expect(find.text('2/2'), findsNothing);

    // Simulate refilling tokens externally and switching back to the SQLite tab.
    fakeApi.emergencyTokens = 2;
    tabNotifier.value = 4;
    await tester.pumpAndSettle();
    expect(find.text('2/2'), findsOneWidget);
  });

  testWidgets('DbTestPanel has Avançar Dia (Meia-noite) button and calls devAdvanceDay', (tester) async {
    var dbChangedCount = 0;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.brutalist).toThemeData(Brightness.light),
        home: Scaffold(
          body: SingleChildScrollView(
            child: DbTestPanel(
              activeEntityId: 'yt',
              onDbChanged: () => dbChangedCount++,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    final btn = find.text('Avançar Dia (Meia-noite)');
    expect(btn, findsOneWidget);
    await tester.ensureVisible(btn);
    await tester.tap(btn);
    await tester.pumpAndSettle();

    expect(fakeApi.advanceDayCalls, 1);
    expect(dbChangedCount, 1);
    expect(
      find.textContaining('Dia avançado para 2026-12-03 00:01'),
      findsOneWidget,
    );
  });

  testWidgets('DbTestPanel has Voltar ao relógio real button and calls devResetClock', (tester) async {
    var dbChangedCount = 0;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.brutalist).toThemeData(Brightness.light),
        home: Scaffold(
          body: SingleChildScrollView(
            child: DbTestPanel(
              activeEntityId: 'yt',
              onDbChanged: () => dbChangedCount++,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    final btn = find.text('Voltar ao relógio real');
    expect(btn, findsOneWidget);
    await tester.ensureVisible(btn);
    await tester.tap(btn);
    await tester.pumpAndSettle();

    expect(fakeApi.resetClockCalls, 1);
    expect(dbChangedCount, 1);
    expect(
      find.textContaining('Relógio simulado restaurado para o relógio real.'),
      findsOneWidget,
    );
  });
}
