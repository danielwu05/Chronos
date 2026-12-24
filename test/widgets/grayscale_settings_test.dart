import 'dart:ui' show PointerDeviceKind;

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _GrayscaleTrackingFakeApi extends FakeRustLibApi {
  final List<GrayscaleConfigDto> savedConfigs = [];
  final List<FocusFiltersDto> savedFocusFilters = [];
  bool rejectWithAntiCheat = false;
  bool rejectFocusFiltersWithAntiCheat = false;
  FocusFiltersDto? _filtersOverride;

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async =>
      _filtersOverride ?? await super.crateApiSimpleGetFocusFilters();

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async {
    if (rejectFocusFiltersWithAntiCheat) {
      return const ActionFeedback(
        success: false,
        message: 'Modo Anti-Burla está ativo! Não é possível enfraquecer os filtros.',
      );
    }
    _filtersOverride = filters;
    savedFocusFilters.add(filters);
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<ActionFeedback> crateApiGrayscaleSetGrayscaleConfig({
    required GrayscaleConfigDto config,
  }) async {
    if (rejectWithAntiCheat) {
      return const ActionFeedback(
        success: false,
        message: 'Modo Anti-Burla está ativo! Não é possível desligar os tons de cinza.',
      );
    }
    savedConfigs.add(config);
    return super.crateApiGrayscaleSetGrayscaleConfig(config: config);
  }
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  testWidgets('wind-down time uses wheel picker; drag saves, Anti-Burla refusal keeps time', (tester) async {
    final api = _GrayscaleTrackingFakeApi();
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);
    tester.view.physicalSize = const Size(1280, 1400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(onResetOnboarding: () {}, onSettingsChanged: () {}),
          ),
        ),
      );
      for (var i = 0; i < 100 && find.byType(TextField).evaluate().isEmpty; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await tester.pump();
      }
    });
    await tester.pump();
    tester.takeException();

    await tester.enterText(find.byType(TextField).first, 'cinza');
    await tester.pump();

    Future<void> openAndDragHourBack() async {
      await tester.tap(find.byKey(const Key('grayscale_time_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('grayscale_hour_wheel')), findsOneWidget);
      expect(find.byKey(const Key('grayscale_minute_wheel')), findsOneWidget);
      expect(find.byType(Scrollbar), findsNothing);
      await tester.drag(
        find.byKey(const Key('grayscale_hour_wheel')),
        const Offset(0, 80),
        kind: PointerDeviceKind.mouse,
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('grayscale_time_ok')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
    }

    // Dragging the hour wheel changes the saved time.
    await openAndDragHourBack();
    expect(api.savedConfigs, isNotEmpty);
    final savedHour = api.grayscaleConfig.scheduleHour;
    expect(savedHour, isNot(22));
    expect(api.savedConfigs.last.scheduleMinute, 0);

    // With Anti-Burla active the backend refuses; the saved time stays.
    ScaffoldMessenger.of(tester.element(find.byType(GeneralSettingsView))).clearSnackBars();
    await tester.pump();
    api.rejectWithAntiCheat = true;
    await openAndDragHourBack();
    expect(api.grayscaleConfig.scheduleHour, savedHour);
    expect(find.textContaining('Anti-Burla'), findsWidgets);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('grayscale section updates manual, scope, scheduled, and handles Anti-Burla error', (tester) async {
    final api = _GrayscaleTrackingFakeApi();
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);
    tester.view.physicalSize = const Size(1280, 1400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(onResetOnboarding: () {}, onSettingsChanged: () {}),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 300));
    });
    await tester.pump();
    tester.takeException();

    // Filter down to the grayscale section via search
    await tester.enterText(find.byType(TextField).first, 'cinza');
    await tester.pump();

    expect(find.text('Tons de cinza'), findsOneWidget);
    // Unified inside "Detox Global (Todos os Sites)" — no duplicate grayscale switch
    expect(find.text(tr.detoxGlobalTodosOsSites), findsOneWidget);
    expect(find.text(tr.modoPretoEBrancoGrayscaleDetox), findsOneWidget);
    expect(find.byKey(const Key('grayscale_manual_switch')), findsOneWidget);
    expect(find.byKey(const Key('grayscale_scheduled_switch')), findsOneWidget);
    expect(find.byKey(const Key('grayscale_scope_browser')), findsOneWidget);
    expect(find.byKey(const Key('grayscale_scope_system')), findsOneWidget);
    expect(find.byKey(const Key('grayscale_scope_both')), findsNothing);
    expect(find.byKey(const Key('grayscale_time_button')), findsOneWidget);

    // 1. Toggle manual ON
    await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.mode, 'manual');

    // 2. Switch scope to "system" (PC inteiro)
    await tester.tap(find.byKey(const Key('grayscale_scope_system')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.scope, 'system');

    // 3. Switch to scheduled mode
    await tester.tap(find.byKey(const Key('grayscale_scheduled_switch')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.mode, 'scheduled');

    // 4. Anti-Burla refusal keeps state and shows snackbar
    ScaffoldMessenger.of(tester.element(find.byType(GeneralSettingsView))).clearSnackBars();
    await tester.pump();
    api.rejectWithAntiCheat = true;
    await tester.tap(find.byKey(const Key('grayscale_scheduled_switch')));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(api.grayscaleConfig.mode, 'scheduled');
    expect(find.textContaining('Anti-Burla'), findsWidgets);

    // 5. Detox Global master switch also respects Anti-Burla without hiding error
    final detoxTitle = find.text(tr.detoxGlobalTodosOsSites);
    final detoxRow = find.ancestor(of: detoxTitle, matching: find.byType(Row)).first;
    final detoxMasterSwitch = find.descendant(of: detoxRow, matching: find.byType(Switch));
    await tester.tap(detoxMasterSwitch);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(api.grayscaleConfig.mode, 'scheduled');
    expect(find.textContaining('Anti-Burla'), findsWidgets);

    // 6. Without Anti-Burla, Detox Global master switch turns grayscale off
    api.rejectWithAntiCheat = false;
    await tester.tap(detoxMasterSwitch);
    await tester.pumpAndSettle();
    expect(api.grayscaleConfig.mode, 'off');

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('B-3: turning manual ON preserves wind-down and Android normalizes scope to system', (tester) async {
    final api = _GrayscaleTrackingFakeApi();
    RustLib.initMock(api: api);
    addTearDown(RustLib.dispose);
    tester.view.physicalSize = const Size(1280, 1400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(
              isAndroidOverride: true,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 300));
    });
    await tester.pump();
    tester.takeException();

    await tester.enterText(find.byType(TextField).first, 'cinza');
    await tester.pump();

    // 1. Enable Wind-down first (default Rust scope starts as 'browser')
    await tester.tap(find.byKey(const Key('grayscale_scheduled_switch')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.mode, 'scheduled');
    expect(api.savedConfigs.last.scope, 'system');

    // 2. Turn Manual ON -> Wind-down switch stays ON and scope remains 'system'
    await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.mode, 'manual');
    expect(api.savedConfigs.last.scope, 'system');
    final scheduledSwitch = tester.widget<SwitchListTile>(
      find.byKey(const Key('grayscale_scheduled_switch')),
    );
    expect(scheduledSwitch.value, isTrue);

    // 3. Turn Manual OFF -> restores Wind-down ('scheduled') instead of turning everything off
    await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
    await tester.pumpAndSettle();
    expect(api.savedConfigs.last.mode, 'scheduled');
    expect(api.savedConfigs.last.scope, 'system');

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  Future<void> pumpGrayscaleSettings(
    WidgetTester tester, {
    bool isAndroid = false,
  }) async {
    tester.view.physicalSize = const Size(1280, 1400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(
              key: UniqueKey(),
              isAndroidOverride: isAndroid,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 300));
    });
    await tester.pump();
    tester.takeException();

    await tester.enterText(find.byType(TextField).first, 'cinza');
    await tester.pump();
  }

  SwitchListTile manualSwitchWidget(WidgetTester tester) =>
      tester.widget<SwitchListTile>(find.byKey(const Key('grayscale_manual_switch')));

  FocusFiltersDto filtersWithGlobalGrayscale(FocusFiltersDto base, bool value) => FocusFiltersDto(
        blockShorts: base.blockShorts,
        grayscaleMode: base.grayscaleMode,
        educationalOnly: base.educationalOnly,
        blockFeed: base.blockFeed,
        blockComments: base.blockComments,
        blockNotifications: base.blockNotifications,
        ytBlockShorts: base.ytBlockShorts,
        ytBlockPlayables: base.ytBlockPlayables,
        ytEducationalMode: base.ytEducationalMode,
        ytBlockSidebar: base.ytBlockSidebar,
        ytBlockComments: base.ytBlockComments,
        ytShowOnlyEnabled: base.ytShowOnlyEnabled,
        ytShowOnlyTypes: base.ytShowOnlyTypes,
        igBlockReels: base.igBlockReels,
        igBlockFeed: base.igBlockFeed,
        igBlockComments: base.igBlockComments,
        ttBlockFeed: base.ttBlockFeed,
        rdBlockFeed: base.rdBlockFeed,
        rdBlockComments: base.rdBlockComments,
        twBlockFeed: base.twBlockFeed,
        twBlockTrends: base.twBlockTrends,
        twBlockSensitive: base.twBlockSensitive,
        rdBlockNsfw: base.rdBlockNsfw,
        liBlockFeed: base.liBlockFeed,
        globalGrayscale: value,
        globalBlockNotifications: base.globalBlockNotifications,
        hudAlpha: base.hudAlpha,
        hudHideToEye: base.hudHideToEye,
        hudScale: base.hudScale,
        launcherFilterEnabled: base.launcherFilterEnabled,
        launcherBlockedTags: base.launcherBlockedTags,
        launcherBlockedNames: base.launcherBlockedNames,
      );

  testWidgets(
    'GRAY-W1 r3 (a-d): incoherent off+globalGrayscale turns off cleanly, toggles manual<->off/scheduled, and reverts on Anti-Burla',
    (tester) async {
      final api = _GrayscaleTrackingFakeApi();
      final baseFilters = await api.crateApiSimpleGetFocusFilters();
      api._filtersOverride = filtersWithGlobalGrayscale(baseFilters, true);
      RustLib.initMock(api: api);
      addTearDown(RustLib.dispose);

      await pumpGrayscaleSettings(tester);

      // (a) Incoherent DB state (mode=off, globalGrayscale=true): switch shows ON,
      // 1 tap turns BOTH off coherently so switch becomes OFF.
      expect(manualSwitchWidget(tester).value, isTrue);
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.grayscaleConfig.mode, 'off');
      expect((await api.crateApiSimpleGetFocusFilters()).globalGrayscale, isFalse);
      expect(api.savedFocusFilters.last.globalGrayscale, isFalse);
      expect(manualSwitchWidget(tester).value, isFalse);

      // (b) From off -> tap -> manual sent and switch becomes ON.
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.savedConfigs.last.mode, 'manual');
      expect(manualSwitchWidget(tester).value, isTrue);

      // (d1) Rust refuses disabling manual (Anti-Burla) -> switch reverts to ON + snackbar.
      ScaffoldMessenger.of(tester.element(find.byType(GeneralSettingsView))).clearSnackBars();
      await tester.pump();
      api.rejectWithAntiCheat = true;
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(api.grayscaleConfig.mode, 'manual');
      expect(manualSwitchWidget(tester).value, isTrue);
      expect(find.textContaining('Anti-Burla'), findsWidgets);

      // (c1) Without Anti-Burla, manual -> tap -> off.
      api.rejectWithAntiCheat = false;
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.savedConfigs.last.mode, 'off');
      expect(manualSwitchWidget(tester).value, isFalse);

      // (c2) With wind-down remembered: scheduled -> manual -> tap -> scheduled.
      await tester.tap(find.byKey(const Key('grayscale_scheduled_switch')));
      await tester.pumpAndSettle();
      expect(api.grayscaleConfig.mode, 'scheduled');
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.grayscaleConfig.mode, 'manual');
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.savedConfigs.last.mode, 'scheduled');
      expect(manualSwitchWidget(tester).value, isFalse);

      // (d2) Incoherent state (mode=off, globalGrayscale=true) when Rust refuses setFocusFilters:
      // switch stays ON and shows Anti-Burla snackbar.
      api.grayscaleConfig = const GrayscaleConfigDto(
        mode: 'off',
        scope: 'browser',
        scheduleHour: 22,
        scheduleMinute: 0,
        transitionMinutes: 60,
        endHour: 6,
        endMinute: 0,
        systemSupported: true,
        currentIntensity: 0.0,
      );
      api._filtersOverride = filtersWithGlobalGrayscale(baseFilters, true);
      api.rejectFocusFiltersWithAntiCheat = true;
      await pumpGrayscaleSettings(tester);
      expect(manualSwitchWidget(tester).value, isTrue);
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect((await api.crateApiSimpleGetFocusFilters()).globalGrayscale, isTrue);
      expect(manualSwitchWidget(tester).value, isTrue);
      expect(find.textContaining('Anti-Burla'), findsWidgets);

      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(seconds: 10));
    },
  );

  testWidgets(
    'GRAY-W1 r3 (e): Android scope stays system and behaves identically for incoherent state, toggle, and Anti-Burla',
    (tester) async {
      final api = _GrayscaleTrackingFakeApi();
      final baseFilters = await api.crateApiSimpleGetFocusFilters();
      api._filtersOverride = filtersWithGlobalGrayscale(baseFilters, true);
      RustLib.initMock(api: api);
      addTearDown(RustLib.dispose);

      await pumpGrayscaleSettings(tester, isAndroid: true);

      // Incoherent state -> 1 tap turns both off with scope='system'
      expect(manualSwitchWidget(tester).value, isTrue);
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.savedConfigs.last.mode, 'off');
      expect(api.savedConfigs.last.scope, 'system');
      expect((await api.crateApiSimpleGetFocusFilters()).globalGrayscale, isFalse);
      expect(manualSwitchWidget(tester).value, isFalse);

      // off -> manual (scope='system')
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pumpAndSettle();
      expect(api.savedConfigs.last.mode, 'manual');
      expect(api.savedConfigs.last.scope, 'system');
      expect(manualSwitchWidget(tester).value, isTrue);

      // Anti-Burla refusal -> stays manual + snackbar
      ScaffoldMessenger.of(tester.element(find.byType(GeneralSettingsView))).clearSnackBars();
      await tester.pump();
      api.rejectWithAntiCheat = true;
      await tester.tap(find.byKey(const Key('grayscale_manual_switch')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(api.grayscaleConfig.mode, 'manual');
      expect(manualSwitchWidget(tester).value, isTrue);
      expect(find.textContaining('Anti-Burla'), findsWidgets);

      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(seconds: 10));
    },
  );
}
