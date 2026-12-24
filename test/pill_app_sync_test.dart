import 'dart:async';

import 'package:chronos_app/main.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/tamper_log_card.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _SyncFakeRustLibApi extends FakeRustLibApi {
  String uiStyle = 'minimalSlate';
  String themeMode = 'dark';
  String primaryLanguage = 'pt-BR';
  bool pillEnabled = true;
  bool pillAutohide = false;
  String tamperReaction = 'restore';
  bool antiCheatActive = false;

  FocusFiltersDto focusFilters = const FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: false,
    ytBlockPlayables: false,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: false,
    ytShowOnlyTypes: [],
    igBlockReels: false,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: false,
    rdBlockFeed: false,
    rdBlockComments: false,
    rdBlockNsfw: false,
    twBlockFeed: false,
    twBlockTrends: false,
    twBlockSensitive: false,
    liBlockFeed: false,
    globalGrayscale: false,
    globalBlockNotifications: false,
    hudAlpha: 0.94,
    hudHideToEye: false,
    hudScale: 1.0,
    launcherFilterEnabled: false,
    launcherBlockedTags: [],
    launcherBlockedNames: [],
  );

  AdultFilterDto adultFilter = const AdultFilterDto(
    enabled: false,
    useDomainList: true,
    safeSearch: true,
    logAttempts: false,
    allowlist: [],
    dnsProtection: false,
    dnsProvider: 'cleanbrowsing',
    imageAi: false,
    screenAi: true,
    screenMode: 'cover',
    screenSensitivity: 'balanced',
    screenThresholdPorn: 0.50,
    screenThresholdHentai: 0.50,
    screenThresholdSexy: 0.60,
    screenThresholdCombined: 0.70,
    parentalForced: false,
    domainListSize: 1000,
  );

  void reset() {
    uiStyle = 'minimalSlate';
    themeMode = 'dark';
    primaryLanguage = 'pt-BR';
    pillEnabled = true;
    pillAutohide = false;
    tamperReaction = 'restore';
    antiCheatActive = false;
  }

  String appMode = 'SELF_CONTROL';
  String deviceRole = 'NONE';

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async => OnboardingStateDto(
        isOnboarded: true,
        appMode: appMode,
        deviceRole: deviceRole,
        isPaired: appMode == 'PARENTAL',
        deviceId: 'DEV-FILHO',
        pairingCode: '',
        pairingPayloadQr: '',
      );

  @override
  Future<String> crateApiSimpleGetUiStyle() async => uiStyle;

  @override
  Future<String> crateApiSimpleGetThemeMode() async => themeMode;

  @override
  Future<String> crateApiSimpleGetPrimaryLanguage() async => primaryLanguage;

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async => focusFilters;

  @override
  bool crateApiSimpleGetDesktopPillEnabled() => pillEnabled;

  @override
  bool crateApiSimpleGetDesktopPillAutohide() => pillAutohide;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => adultFilter;

  @override
  bool crateApiAdultScreenAiSupported() => true;

  @override
  String crateApiTamperGetTamperReaction() => tamperReaction;

  @override
  Future<AntiCheatStateDto> crateApiSimpleGetAntiCheatState() async => AntiCheatStateDto(
        isActive: antiCheatActive,
        mode: antiCheatActive ? 'CHALLENGE' : 'NONE',
        nukeRemainingSeconds: 0,
        challengeText: '',
      );

  @override
  Future<DatabaseStatsDto> crateApiSimpleGetDatabaseStats() async => const DatabaseStatsDto(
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
  final fakeApi = _SyncFakeRustLibApi();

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

  tearDown(() async {
    await ChronosDaemonEvents.instance.stop();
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

  test('ChronosDaemonEvents skips initial SSE snapshot and notifies on subsequent updates', () async {
    final events = ChronosDaemonEvents.forTesting();
    final lineController = StreamController<String>();

    addTearDown(() async {
      await events.stop();
      await lineController.close();
    });

    events.start(lineStreamOverride: () async => lineController.stream);

    // Initial SSE payload should not trigger a reload.
    lineController.add('event: chronos_update');
    lineController.add('data: {"stateRevision":1}');
    lineController.add('');
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 0);

    // Subsequent SSE event from pill/daemon triggers revision bump.
    lineController.add('event: chronos_update');
    lineController.add('data: {"stateRevision":2}');
    lineController.add('');
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 1);

    lineController.add('data: {"stateRevision":3}');
    await Future<void>.delayed(const Duration(milliseconds: 20));
    expect(events.revision.value, 2);
  });

  testWidgets('child freed by the last guardian leaves parental mode without restart', (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(() {
      fakeApi.appMode = 'SELF_CONTROL';
      fakeApi.deviceRole = 'NONE';
    });
    String? shownMode() => tester.widget<HomeScreen>(find.byType(HomeScreen)).onboardingState?.appMode;

    fakeApi.appMode = 'PARENTAL';
    fakeApi.deviceRole = 'CHILD';
    await tester.runAsync(() async {
      await tester.pumpWidget(const ChronosApp(isDbReady: true));
      await Future<void>.delayed(const Duration(milliseconds: 120));
      await tester.pump();
    });
    await tester.pump();
    expect(shownMode(), 'PARENTAL');

    fakeApi.appMode = 'SELF_CONTROL';
    fakeApi.deviceRole = 'NONE';
    await tester.runAsync(() async {
      ChronosDaemonEvents.instance.notifyExternalChange();
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    expect(shownMode(), 'SELF_CONTROL');
    await drainPendingTimers(tester);
  });

  testWidgets('ChronosApp updates style, themeMode and language on daemon change event without restart',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(const ChronosApp(isDbReady: true));
      await Future<void>.delayed(const Duration(milliseconds: 120));
      await tester.pump();
    });
    await tester.pump();

    expect(activeStyle.value, ChronosStyleId.minimalSlate);
    expect(themeModeNotifier.value, ThemeMode.dark);
    expect(appLocale.value, const Locale('pt'));
    expect(homeTabNotifier.value, 0);

    // Simulate the pill changing style, theme mode, and language while user stays on Dashboard.
    fakeApi.uiStyle = 'aurora';
    fakeApi.themeMode = 'light';
    fakeApi.primaryLanguage = 'en-US';

    await tester.runAsync(() async {
      ChronosDaemonEvents.instance.notifyExternalChange();
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(activeStyle.value, ChronosStyleId.aurora);
    expect(themeModeNotifier.value, ThemeMode.light);
    expect(appLocale.value, const Locale('en'));

    final matApp = tester.widget<MaterialApp>(find.byType(MaterialApp));
    expect(matApp.themeMode, ThemeMode.light);
    expect(matApp.locale, const Locale('en'));
    expect(matApp.theme?.scaffoldBackgroundColor, styleSpecFor(ChronosStyleId.aurora).light.background);

    await drainPendingTimers(tester);
  });

  testWidgets('GeneralSettingsView, AdultFilterCard and TamperLogCard reload on daemon change event',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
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
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        ),
      );
      for (var i = 0; i < 20; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 100));
        await tester.pump();
        if (find.byType(AdultFilterCard).evaluate().isNotEmpty) break;
      }
    });
    await tester.pump();

    // Verify initial TamperLogCard radio is 'restore' and AdultFilterCard switch is false.
    expect(find.byType(AdultFilterCard), findsOneWidget);
    expect(find.byType(TamperLogCard), findsOneWidget);
    expect(tester.widget<RadioGroup<String>>(find.byType(RadioGroup<String>)).groupValue, 'restore');

    // Simulate pill changing focus filters, adult filter, tamper reaction, and pill enabled/autohide.
    fakeApi.focusFilters = const FocusFiltersDto(
      blockShorts: false,
      grayscaleMode: false,
      educationalOnly: false,
      blockFeed: false,
      blockComments: false,
      blockNotifications: false,
      ytBlockShorts: true,
      ytBlockPlayables: false,
      ytEducationalMode: false,
      ytBlockSidebar: false,
      ytBlockComments: false,
      ytShowOnlyEnabled: false,
      ytShowOnlyTypes: [],
      igBlockReels: false,
      igBlockFeed: false,
      igBlockComments: false,
      ttBlockFeed: false,
      rdBlockFeed: false,
      rdBlockComments: false,
      rdBlockNsfw: false,
      twBlockFeed: false,
      twBlockTrends: false,
      twBlockSensitive: false,
      liBlockFeed: false,
      globalGrayscale: false,
      globalBlockNotifications: false,
      hudAlpha: 0.75,
      hudHideToEye: true,
      hudScale: 1.25,
      launcherFilterEnabled: false,
      launcherBlockedTags: [],
      launcherBlockedNames: [],
    );
    fakeApi.adultFilter = const AdultFilterDto(
      enabled: true,
      useDomainList: true,
      safeSearch: true,
      logAttempts: true,
      allowlist: [],
      dnsProtection: false,
      dnsProvider: 'cleanbrowsing',
      imageAi: true,
      screenAi: true,
      screenMode: 'censor',
      screenSensitivity: 'strict',
      screenThresholdPorn: 0.50,
      screenThresholdHentai: 0.50,
      screenThresholdSexy: 0.40,
      screenThresholdCombined: 0.55,
      parentalForced: false,
      domainListSize: 1000,
    );
    fakeApi.tamperReaction = 'restore_penalty';
    fakeApi.pillAutohide = true;

    await tester.runAsync(() async {
      ChronosDaemonEvents.instance.notifyExternalChange();
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    // TamperLogCard updated to 'restore_penalty'.
    expect(tester.widget<RadioGroup<String>>(find.byType(RadioGroup<String>)).groupValue, 'restore_penalty');
    // AdultFilterCard expanded with new sensitivity ('Rigoroso') visible when adult enabled.
    expect(find.textContaining('Rigoroso'), findsWidgets);
    // Pill opacity/scale labels updated in GeneralSettingsView.
    expect(find.text('75%'), findsWidgets);
    expect(find.text('125%'), findsWidgets);

    await drainPendingTimers(tester);
  });
}
