import 'package:chronos_app/main.dart' show homeTabNotifier;
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/tamper.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/tamper_log_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _TzFakeRustApi extends FakeRustLibApi {
  TzStatusDto tzStatus;
  ActionFeedback nextSetLockedTzResult;
  final List<String> setLockedTzCalls = [];
  final List<String> androidSystemTzCalls = [];
  List<TamperEventDto> tamperEvents;

  _TzFakeRustApi({
    required this.tzStatus,
    this.nextSetLockedTzResult = const ActionFeedback(success: true, message: 'ok'),
    this.tamperEvents = const [],
  });

  @override
  void crateApiAndroidSetAndroidSystemTimezone({required String iana}) {
    androidSystemTzCalls.add(iana);
  }

  @override
  Future<TzStatusDto> crateApiSimpleGetTzStatus() async => tzStatus;

  @override
  Future<ActionFeedback> crateApiSimpleSetLockedTz({required String name}) async {
    setLockedTzCalls.add(name);
    if (nextSetLockedTzResult.success) {
      tzStatus = TzStatusDto(locked: name, system: tzStatus.system, differs: false);
    }
    return nextSetLockedTzResult;
  }

  @override
  List<TamperEventDto> crateApiTamperGetTamperEvents({required int limit}) =>
      tamperEvents;

  @override
  String crateApiSimpleFormatLockedTs({required int utcSecs, required String fmt}) =>
      switch (fmt) {
        '%d/%m %H:%M' => '08/12 20:32',
        '%d/%m/%Y %H:%M' => '08/12/2026 20:32',
        '%H:%M' => '20:32',
        _ => '',
      };
}

class _FakeTzAndroidPlatform extends AndroidPlatformServices {
  String timeZoneId;

  _FakeTzAndroidPlatform(this.timeZoneId);

  @override
  Future<String?> getOrCreateLocalApiToken() async => 'test-token';

  @override
  Future<bool> getPillHideWhenAppOpen() async => false;

  @override
  Future<AndroidGrayscaleStatus?> getGrayscaleStatus() async => const AndroidGrayscaleStatus(
        mode: 'daltonizer',
        isApproximation: false,
        hasWriteSecureSettings: true,
        isDeviceOwner: false,
        accessibilityActive: true,
      );

  @override
  Future<({int elapsedRealtimeMs, int wallNowSecs, int? bootCount, String? timeZoneId})?>
      getMonotonicClockInfo() async => (
            elapsedRealtimeMs: 1000,
            wallNowSecs: 1700000000,
            bootCount: 1,
            timeZoneId: timeZoneId,
          );
}

Future<void> _pumpSettings(
  WidgetTester tester, {
  bool? isAndroidOverride,
  AndroidPlatformServices? androidPlatformOverride,
}) async {
  tester.view.physicalSize = const Size(1366, 2400);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(() async {
    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  await tester.runAsync(() async {
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: GeneralSettingsView(
            onResetOnboarding: () {},
            onSettingsChanged: () {},
            isAndroidOverride: isAndroidOverride,
            androidPlatformOverride: androidPlatformOverride,
          ),
        ),
      ),
    );
    for (var i = 0; i < 30; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 50));
      await tester.pump();
      if (find.byType(TamperLogCard).evaluate().isNotEmpty) break;
    }
  });
  await tester.pump();
  tester.takeException();
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  tearDown(RustLib.dispose);

  testWidgets('1) differs=false shows locked tz only, without system text or button', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'America/Sao_Paulo',
        differs: false,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    expect(find.text('Fuso horário'), findsOneWidget);
    expect(find.text('O Chronos usa o fuso America/Sao_Paulo'), findsOneWidget);
    expect(find.textContaining('O sistema está em'), findsNothing);
    expect(find.textContaining('Usar o fuso do sistema'), findsNothing);
  });

  testWidgets('2) differs=true shows system tz and button; tap calls setLockedTz(system)', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'Europe/Lisbon',
        differs: true,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    expect(find.text('O Chronos usa o fuso America/Sao_Paulo'), findsOneWidget);
    expect(find.text('O sistema está em Europe/Lisbon'), findsOneWidget);
    final btn = find.text('Usar o fuso do sistema (Europe/Lisbon)');
    expect(btn, findsOneWidget);

    await tester.ensureVisible(btn);
    await tester.tap(btn);
    await tester.pumpAndSettle();

    expect(api.setLockedTzCalls, ['Europe/Lisbon']);
    expect(find.text('O Chronos usa o fuso Europe/Lisbon'), findsOneWidget);
    expect(find.textContaining('Usar o fuso do sistema'), findsNothing);
  });

  testWidgets('3) rejected setLockedTz shows Rust message in SnackBar', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'Europe/Lisbon',
        differs: true,
      ),
      nextSetLockedTzResult: const ActionFeedback(
        success: false,
        message: 'Desative o Anti-Burla para trocar o fuso',
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    final btn = find.text('Usar o fuso do sistema (Europe/Lisbon)');
    await tester.ensureVisible(btn);
    await tester.tap(btn);
    await tester.pump();

    expect(api.setLockedTzCalls, ['Europe/Lisbon']);
    expect(find.byType(SnackBar), findsOneWidget);
    expect(find.text('Desative o Anti-Burla para trocar o fuso'), findsOneWidget);
  });

  testWidgets('4) tz_changed event in TamperLogCard renders as Fuso horário alterado', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'America/Sao_Paulo',
        differs: false,
      ),
      tamperEvents: const [
        TamperEventDto(
          atUtc: 1700000000,
          kind: 'tz_changed',
          detail: 'Fuso do sistema mudou de America/Sao_Paulo para Europe/Lisbon; o Chronos continua em America/Sao_Paulo',
        ),
      ],
    );
    RustLib.initMock(api: api);

    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: const Scaffold(body: SingleChildScrollView(child: TamperLogCard())),
      ),
    );
    await tester.pump();

    expect(find.textContaining('Fuso horário alterado'), findsOneWidget);
  });

  testWidgets('5) settings search finds timezone card by "fuso"', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'America/Sao_Paulo',
        differs: false,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    await tester.enterText(find.byType(TextField).first, 'fuso');
    await tester.pump();

    expect(find.text('Fuso horário'), findsOneWidget);
    expect(find.text('O Chronos usa o fuso America/Sao_Paulo'), findsOneWidget);
  });

  testWidgets('6) daemon revision refresh reloads timezone card when system tz changes', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'Brazil/East',
        system: 'Brazil/East',
        differs: false,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    expect(find.text('O Chronos usa o fuso Brazil/East'), findsOneWidget);
    expect(find.textContaining('O sistema está em'), findsNothing);

    api.tzStatus = const TzStatusDto(
      locked: 'Brazil/East',
      system: 'Asia/Tokyo',
      differs: true,
    );
    await tester.runAsync(() async {
      ChronosDaemonEvents.instance.notifyExternalChange();
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await tester.pump();

    expect(find.text('O sistema está em Asia/Tokyo'), findsOneWidget);
    expect(find.text('Usar o fuso do sistema (Asia/Tokyo)'), findsOneWidget);
  });

  testWidgets('7) Android resume syncs system timezone and reloads timezone card', (tester) async {
    final platform = _FakeTzAndroidPlatform('Brazil/East');
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'Brazil/East',
        system: 'Brazil/East',
        differs: false,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(
      tester,
      isAndroidOverride: true,
      androidPlatformOverride: platform,
    );

    expect(api.androidSystemTzCalls, ['Brazil/East']);
    expect(find.textContaining('O sistema está em'), findsNothing);

    platform.timeZoneId = 'Asia/Tokyo';
    api.tzStatus = const TzStatusDto(
      locked: 'Brazil/East',
      system: 'Asia/Tokyo',
      differs: true,
    );
    await tester.runAsync(() async {
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await tester.pump();

    expect(api.androidSystemTzCalls, ['Brazil/East', 'Asia/Tokyo']);
    expect(find.text('O sistema está em Asia/Tokyo'), findsOneWidget);
    expect(find.text('Usar o fuso do sistema (Asia/Tokyo)'), findsOneWidget);
  });

  testWidgets('8) switching to Ajustes tab reloads timezone card', (tester) async {
    homeTabNotifier.value = 0;
    addTearDown(() => homeTabNotifier.value = 0);
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'Brazil/East',
        system: 'Brazil/East',
        differs: false,
      ),
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    expect(find.textContaining('O sistema está em'), findsNothing);

    api.tzStatus = const TzStatusDto(
      locked: 'Brazil/East',
      system: 'Asia/Tokyo',
      differs: true,
    );
    await tester.runAsync(() async {
      homeTabNotifier.value = 3;
      await Future<void>.delayed(const Duration(milliseconds: 100));
    });
    await tester.pump();

    expect(find.text('O sistema está em Asia/Tokyo'), findsOneWidget);
  });

  testWidgets('9) TamperLogCard and history dialog display dates from locked_time_format helper', (tester) async {
    final api = _TzFakeRustApi(
      tzStatus: const TzStatusDto(
        locked: 'America/Sao_Paulo',
        system: 'Asia/Tokyo',
        differs: true,
      ),
      tamperEvents: const [
        TamperEventDto(
          atUtc: 1700000000,
          kind: 'tz_changed',
          detail: 'SP -> Tokyo',
        ),
      ],
    );
    RustLib.initMock(api: api);
    await _pumpSettings(tester);

    expect(find.textContaining('08/12 20:32 — Fuso horário alterado: SP -> Tokyo'), findsOneWidget);

    await tester.ensureVisible(find.text('Ver histórico completo'));
    await tester.tap(find.text('Ver histórico completo'));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Tudo'));
    await tester.pumpAndSettle();

    expect(find.text('08/12/2026 20:32 • SP -> Tokyo'), findsOneWidget);
  });
}
