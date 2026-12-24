import 'package:chronos_app/main.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:chronos_app/widgets/chronos_scaffold.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _TrackingFakeRustLibApi extends FakeRustLibApi {
  FocusFiltersDto? _customFilters;
  int setFocusFiltersCalls = 0;

  void reset() {
    _customFilters = null;
    setFocusFiltersCalls = 0;
  }

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async {
    return _customFilters ?? await super.crateApiSimpleGetFocusFilters();
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async {
    setFocusFiltersCalls++;
    _customFilters = filters;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<DatabaseStatsDto> crateApiSimpleGetDatabaseStats() async =>
      const DatabaseStatsDto(
        totalRules: 3,
        totalIntervals: 10,
        totalQuarantineItems: 0,
        emergencyTokens: 2,
      );

  @override
  ScreenAlertDto crateApiAdultGetScreenAlert() => const ScreenAlertDto(
        seq: 0,
        atMs: 0,
        kind: '',
        name: '',
        reason: '',
        address: '',
        entityId: '',
        breathSeconds: 0,
      );
}

void main() {
  final fakeApi = _TrackingFakeRustLibApi();

  setUpAll(() {
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    fakeApi.reset();
    homeTabNotifier.value = 0;
    themeModeNotifier.value = ThemeMode.dark;
    activeStyle.value = ChronosStyleId.minimalSlate;
    appLocale.value = const Locale('pt');
    AppearanceSectionState.resetSessionState();
  });

  tearDown(() {
    homeTabNotifier.value = 0;
    themeModeNotifier.value = ThemeMode.dark;
    activeStyle.value = ChronosStyleId.minimalSlate;
    appLocale.value = const Locale('pt');
    AppearanceSectionState.resetSessionState();
  });

  Future<void> drainPendingTimers(WidgetTester tester) async {
    await tester.pumpWidget(const SizedBox.shrink());
    for (var i = 0; i < 6; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
  }

  int selectedTabIndex(WidgetTester tester) {
    final scaffold = tester.widget<ChronosScaffold>(find.byType(ChronosScaffold));
    return scaffold.selectedIndex;
  }

  Future<void> pumpUntilFound(WidgetTester tester, Finder finder) async {
    final sw = Stopwatch()..start();
    while (sw.elapsed < const Duration(seconds: 10)) {
      if (finder.evaluate().isNotEmpty) return;
      await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 50)));
      await tester.pump();
    }
    final hasSpinner = find.byType(CircularProgressIndicator).evaluate().isNotEmpty;
    fail('Timeout waiting for $finder (CircularProgressIndicator present: $hasSpinner)');
  }

  Future<void> pumpAppAndSettleIo(WidgetTester tester, {Widget? app}) async {
    await tester.runAsync(() async {
      if (app != null) {
        await tester.pumpWidget(app);
      }
      await Future<void>.delayed(const Duration(milliseconds: 50));
      await tester.pump();
      await Future<void>.delayed(const Duration(milliseconds: 250));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));
  }

  testWidgets('changing settings keeps Configurações tab selected', (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await pumpAppAndSettleIo(tester, app: const ChronosApp(isDbReady: true));
    expect(find.byType(HomeScreen), findsOneWidget, reason: 'HomeScreen should load');

    // Navigate to Configurações tab (index 3).
    await tester.tap(find.text(tr.configuracoes).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(selectedTabIndex(tester), 3, reason: 'Should be on Configurações tab');
    expect(find.byType(GeneralSettingsView), findsOneWidget);
    await pumpUntilFound(tester, find.text(tr.aparencia));
    expect(find.text(tr.aparencia), findsWidgets, reason: 'GeneralSettingsView should finish loading');

    // 1. Appearance starts expanded; change light/dark mode.
    await tester.ensureVisible(find.text(tr.modoClaro).first);
    await tester.tap(find.text(tr.modoClaro).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(themeModeNotifier.value, ThemeMode.light);
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after switching to light mode');

    // 2. Change UI style in Appearance.
    final auroraLabel = styleName(tr, ChronosStyleId.aurora);
    await tester.ensureVisible(find.text(auroraLabel).first);
    await tester.pump(const Duration(milliseconds: 100));
    await tester.tap(find.text(auroraLabel).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(activeStyle.value, ChronosStyleId.aurora);
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after changing UI style');

    // 3. Change language.
    final langDropdown = find.byType(DropdownButtonFormField<String>);
    await tester.ensureVisible(langDropdown);
    await tester.pump(const Duration(milliseconds: 50));
    await tester.tap(langDropdown);
    await tester.pump(const Duration(milliseconds: 100));
    await tester.runAsync(() async {
      await tester.tap(find.text('English').last);
      await tester.pump();
      await Future<void>.delayed(const Duration(milliseconds: 50));
      await tester.pump();
      await Future<void>.delayed(const Duration(milliseconds: 250));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 200));
    expect(appLocale.value, const Locale('en'));
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after changing language');

    // 4. Toggle a focus filter switch (e.g. Global Detox switch).
    final detoxTitle = find.text(tr.detoxGlobalTodosOsSites);
    await pumpUntilFound(tester, detoxTitle);
    await tester.ensureVisible(detoxTitle);
    await tester.pump(const Duration(milliseconds: 50));
    final detoxRow = find.ancestor(of: detoxTitle, matching: find.byType(Row)).first;
    final detoxSwitch = find.descendant(of: detoxRow, matching: find.byType(Switch));
    await tester.tap(detoxSwitch);
    await tester.pump(const Duration(milliseconds: 100));
    expect(fakeApi.setFocusFiltersCalls, greaterThan(0));
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after toggling focus filter');

    // 5. Trigger onSettingsChanged (both directly and via switching theme back to dark).
    final settingsWidget = tester.widget<GeneralSettingsView>(find.byType(GeneralSettingsView));
    settingsWidget.onSettingsChanged();
    await tester.pump(const Duration(milliseconds: 100));
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after onSettingsChanged');

    await tester.ensureVisible(find.text(tr.modoEscuro).first);
    await tester.pump(const Duration(milliseconds: 50));
    await tester.tap(find.text(tr.modoEscuro).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(themeModeNotifier.value, ThemeMode.dark);
    expect(selectedTabIndex(tester), 3, reason: 'Stay on Configurações after switching back to dark mode');

    await drainPendingTimers(tester);
  });

  testWidgets('sidebar quick theme toggle keeps Configurações selected and clamps out-of-range tab', (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await pumpAppAndSettleIo(tester, app: const ChronosApp(isDbReady: true));

    // Navigate to Configurações (index 3).
    await tester.tap(find.text(tr.configuracoes).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(selectedTabIndex(tester), 3);
    await pumpUntilFound(tester, find.text(tr.aparencia));

    // Toggle quick theme from sidebar footer.
    await tester.tap(find.text(tr.modoClaro).first);
    await tester.pump(const Duration(milliseconds: 100));
    expect(themeModeNotifier.value, ThemeMode.light);
    expect(selectedTabIndex(tester), 3);

    // Out-of-range tab index safely clamps to 0 instead of throwing RangeError.
    homeTabNotifier.value = 99;
    await tester.pump();
    expect(selectedTabIndex(tester), 0);

    await drainPendingTimers(tester);
  });
}
