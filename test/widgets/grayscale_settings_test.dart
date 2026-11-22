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
  bool rejectWithAntiCheat = false;
  FocusFiltersDto? _filtersOverride;

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async =>
      _filtersOverride ?? await super.crateApiSimpleGetFocusFilters();

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async {
    _filtersOverride = filters;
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
      await Future<void>.delayed(const Duration(milliseconds: 300));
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
}
