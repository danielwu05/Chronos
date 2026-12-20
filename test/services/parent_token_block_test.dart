import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/main.dart' show HomeScreen, homeTabNotifier;
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focus_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _ParentTokenFakeApi extends FakeRustLibApi {
  List<String> guardianManagedIds = const ['yt_parent'];
  LiveEngineTick nextTick = const LiveEngineTick(
    entityId: 'yt_parent',
    displayName: 'YouTube Pai',
    remainingSeconds: 0,
    dailyQuotaSeconds: 1800,
    consumedSeconds: 1800,
    isActiveNow: true,
    isBackgroundPlayback: false,
    isBlocked: true,
    detectedActivityLabel: 'youtube',
    ratchetLockedUntilUtc: null,
    emergencyTokensRemaining: 2,
    leisureLockedUntilUtc: 0,
    targetType: 'APP',
    isWeekend: false,
    weekendQuotaSeconds: null,
    activeSessionsJson: '[]',
  );

  @override
  Future<PomodoroStateDto> crateApiPomodoroGetPomodoroState() async => PomodoroStateDto(
        phase: 'OFF',
        cycle: 0,
        totalCycles: 4,
        remainingSeconds: PlatformInt64Util.from(0),
        focusMinutes: 25,
        breakMinutes: 5,
      );

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.5,
        screenThresholdHentai: 0.5,
        screenThresholdSexy: 0.6,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<OnboardingStateDto> crateApiSimpleGetOnboardingState() async =>
      const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PARENTAL',
        deviceRole: 'CHILD',
        deviceId: 'DEV-FILHO',
        pairingCode: '123456',
        isPaired: true,
        pairingPayloadQr: '',
      );

  @override
  Future<List<String>> crateApiSyncGetGuardianManagedRuleIds() async =>
      guardianManagedIds;

  @override
  Future<List<RuleItemDto>> crateApiSimpleGetAllRules() async => const [
        RuleItemDto(
          entityId: 'yt_parent',
          displayName: 'YouTube Pai',
          dailyQuotaSeconds: 1800,
          isBlockedCompletely: false,
          mode: 'PARENTAL',
          ratchetLockedUntilUtc: null,
          updatedAtUtc: 1700000000,
          targetType: 'SITE',
          pattern: 'youtube.com',
          weekendQuotaSeconds: null,
          scheduleJson: null,
          breathSeconds: 0,
        ),
        RuleItemDto(
          entityId: 'ig_own',
          displayName: 'Instagram',
          dailyQuotaSeconds: 1800,
          isBlockedCompletely: false,
          mode: 'SELF_CONTROL',
          ratchetLockedUntilUtc: null,
          updatedAtUtc: 1700000000,
          targetType: 'SITE',
          pattern: 'instagram.com',
          weekendQuotaSeconds: null,
          scheduleJson: null,
          breathSeconds: 0,
        ),
      ];

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async =>
      const [
        SiteStatusDto(
          entityId: 'yt_parent',
          displayName: 'YouTube Pai',
          targetType: 'SITE',
          pattern: 'youtube.com',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 1800,
          remainingSeconds: 0,
          isBlocked: true,
          emergencyTokensRemaining: 2,
          isWeekend: false,
          breathSeconds: 0,
        ),
        SiteStatusDto(
          entityId: 'ig_own',
          displayName: 'Instagram',
          targetType: 'SITE',
          pattern: 'instagram.com',
          dailyQuotaSeconds: 1800,
          consumedSeconds: 1800,
          remainingSeconds: 0,
          isBlocked: true,
          emergencyTokensRemaining: 2,
          isWeekend: false,
          breathSeconds: 0,
        ),
      ];

  @override
  Future<ActionFeedback> crateApiSimpleConsumeEmergencyToken({
    required String entityId,
  }) async {
    if (guardianManagedIds.contains(entityId)) {
      return const ActionFeedback(
        success: false,
        message: 'Regras do responsável não aceitam token de emergência.',
      );
    }
    return const ActionFeedback(
      success: true,
      message: 'Token consumido!',
    );
  }

  @override
  Stream<LiveEngineTick> crateApiSimpleStartTrackingStream({
    required String entityId,
  }) =>
      Stream.value(nextTick);
}

Widget _wrapApp(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
    home: child,
  );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  TestWidgetsFlutterBinding.ensureInitialized();

  late _ParentTokenFakeApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = _ParentTokenFakeApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
    fakeApi.guardianManagedIds = const ['yt_parent'];
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    PlatformServices.setTestOverride(null);
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    ChronosProfile.isDevOverride = null;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(
      clearToken: true,
      requireAuth: Platform.isAndroid,
    );
  });

  Future<({int status, String body})> getOrPost(
    String method,
    String url, {
    String? jsonBody,
    String? origin,
  }) async {
    final req = await client.openUrl(method, Uri.parse(url));
    if (origin != null) req.headers.set('Origin', origin);
    if (jsonBody != null) {
      req.headers.contentType = ContentType.json;
      req.write(jsonBody);
    }
    final resp = await req.close();
    final body = await utf8.decodeStream(resp);
    return (status: resp.statusCode, body: body);
  }

  test('WebBlockServer /blocked e /api/emergency-token recusam regra do responsável e mantêm regra própria', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final blockedParent = await getOrPost(
      'GET',
      '$baseUrl/blocked?entity=yt_parent&url=https%3A%2F%2Fyoutube.com',
    );
    expect(blockedParent.status, 200);
    expect(blockedParent.body, isNot(contains('id="btn-token"')));
    expect(
      blockedParent.body,
      contains('Regras do responsável não aceitam token de emergência.'),
    );

    final blockedOwn = await getOrPost(
      'GET',
      '$baseUrl/blocked?entity=ig_own&url=https%3A%2F%2Finstagram.com',
    );
    expect(blockedOwn.status, 200);
    expect(blockedOwn.body, contains('id="btn-token"'));

    final apiRes = await getOrPost(
      'POST',
      '$baseUrl/api/emergency-token?entityId=yt_parent',
      jsonBody: '{"entityId":"yt_parent"}',
      origin: baseUrl,
    );
    expect(apiRes.status, 200);
    final decoded = jsonDecode(apiRes.body) as Map<String, dynamic>;
    expect(decoded['success'], false);
    expect(
      decoded['message'],
      'Regras do responsável não aceitam token de emergência.',
    );
  });

  testWidgets('FocusOverlay e HomeScreen escondem botão de token em regra do responsável e exibem mensagem', (tester) async {
    tester.view.physicalSize = const Size(1280, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    ChronosProfile.isDevOverride = true;
    homeTabNotifier.value = 0;

    // 1. APP bloqueado por regra do responsável -> FocusOverlay sem botão e com frase
    fakeApi.nextTick = const LiveEngineTick(
      entityId: 'yt_parent',
      displayName: 'YouTube Pai',
      remainingSeconds: 0,
      dailyQuotaSeconds: 1800,
      consumedSeconds: 1800,
      isActiveNow: true,
      isBackgroundPlayback: false,
      isBlocked: true,
      detectedActivityLabel: 'youtube',
      ratchetLockedUntilUtc: null,
      emergencyTokensRemaining: 2,
      leisureLockedUntilUtc: 0,
      targetType: 'APP',
      isWeekend: false,
      weekendQuotaSeconds: null,
      activeSessionsJson: '[]',
    );

    await tester.pumpWidget(
      _wrapApp(
        HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'PARENTAL',
            deviceRole: 'CHILD',
            deviceId: 'DEV-FILHO',
            pairingCode: '123456',
            isPaired: true,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.byType(FocusOverlay), findsOneWidget);
    expect(find.textContaining('Usar Token de Emergência'), findsNothing);
    expect(
      find.text('Regras do responsável não aceitam token de emergência.'),
      findsWidgets,
    );

    // 2. SITE bloqueado por regra do responsável -> _QuotaControlsCard (dev) sem botão e com frase
    fakeApi.nextTick = const LiveEngineTick(
      entityId: 'yt_parent',
      displayName: 'YouTube Pai',
      remainingSeconds: 0,
      dailyQuotaSeconds: 1800,
      consumedSeconds: 1800,
      isActiveNow: true,
      isBackgroundPlayback: false,
      isBlocked: true,
      detectedActivityLabel: 'youtube.com',
      ratchetLockedUntilUtc: null,
      emergencyTokensRemaining: 2,
      leisureLockedUntilUtc: 0,
      targetType: 'SITE',
      isWeekend: false,
      weekendQuotaSeconds: null,
      activeSessionsJson: '[]',
    );

    await tester.pumpWidget(
      _wrapApp(
        HomeScreen(
          key: const ValueKey('site_parent_case'),
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'PARENTAL',
            deviceRole: 'CHILD',
            deviceId: 'DEV-FILHO',
            pairingCode: '123456',
            isPaired: true,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.byType(FocusOverlay), findsNothing);
    expect(find.textContaining('Usar Token de Emergência'), findsNothing);
    expect(
      find.text('Regras do responsável não aceitam token de emergência.'),
      findsOneWidget,
    );

    // 3. Regra própria bloqueada -> FocusOverlay continua exibindo botão de token (regressão)
    fakeApi.nextTick = const LiveEngineTick(
      entityId: 'ig_own',
      displayName: 'Instagram',
      remainingSeconds: 0,
      dailyQuotaSeconds: 1800,
      consumedSeconds: 1800,
      isActiveNow: true,
      isBackgroundPlayback: false,
      isBlocked: true,
      detectedActivityLabel: 'instagram',
      ratchetLockedUntilUtc: null,
      emergencyTokensRemaining: 2,
      leisureLockedUntilUtc: 0,
      targetType: 'APP',
      isWeekend: false,
      weekendQuotaSeconds: null,
      activeSessionsJson: '[]',
    );

    await tester.pumpWidget(
      _wrapApp(
        HomeScreen(
          key: const ValueKey('app_own_case'),
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'PARENTAL',
            deviceRole: 'CHILD',
            deviceId: 'DEV-FILHO',
            pairingCode: '123456',
            isPaired: true,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 100));

    expect(find.byType(FocusOverlay), findsOneWidget);
    expect(find.text('Usar Token de Emergência (+1h) [2/2]'), findsOneWidget);
  });

  test('WebBlockServer.generateBlockedHtmlForTest oculta botão e mostra frase para Windows/Android', () {
    for (final isAndroid in [false, true]) {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'youtube.com',
        entityId: 'yt_parent',
        site: 'youtube.com',
        originalUrl: 'https://youtube.com/',
        dailyQuotaText: '30m',
        emergencyTokens: 2,
        isCompletelyBlocked: false,
        isGuardianManaged: true,
        isAndroid: isAndroid,
      );
      expect(html, isNot(contains('id="btn-token"')));
      expect(
        html,
        contains('Regras do responsável não aceitam token de emergência.'),
      );
    }
  });
}
