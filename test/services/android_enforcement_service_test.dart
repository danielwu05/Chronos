import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/platform/unsupported_platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/android.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/pomodoro.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _E3b4FakeRustApi extends FakeRustLibApi {
  @override
  Future<bool> crateApiSimpleHasLoadedRulesSnapshot() async => true;

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => const [
        SiteStatusDto(
          entityId: 'r_total_site',
          displayName: 'Site Total',
          targetType: 'SITE',
          pattern: 'blocked.example.com',
          dailyQuotaSeconds: 0,
          consumedSeconds: 0,
          remainingSeconds: 0,
          isBlocked: true,
          emergencyTokensRemaining: 0,
          isWeekend: false,
          weekendQuotaSeconds: null,
          breathSeconds: 0,
        ),
      ];

  @override
  Future<List<WhitelistGroupDto>> crateApiSimpleGetAllWhitelistGroups() async => const [];
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => appLocale.value = const Locale('pt'));

  const methodChannel = MethodChannel(AndroidPlatformServices.channelName);
  const eventChannelName = AndroidPlatformServices.eventChannelName;
  const siteEventChannelName = AndroidPlatformServices.siteEventChannelName;
  const systemEventChannelName = AndroidPlatformServices.systemEventChannelName;

  late List<MethodCall> methodCalls;
  late StreamController<String?> foregroundEventsController;
  late StreamController<String?> siteEventsController;
  late StreamController<Map<String, dynamic>> systemEventsController;
  late String? currentForegroundApp;
  late String? currentForegroundSite;
  late Map<String, bool> permissionsStatus;
  late bool dnsVpnRunning;
  late bool a11yReturnPenaltyPending;
  late List<Map<String, dynamic>> pendingTamperEvents;
  late bool pendingTimeChanged;
  late bool navigateBrowserResult;
  late Object? visibleApps;
  late Object? screenInUse;

  setUp(() {
    PlatformServices.setTestOverride(AndroidPlatformServices());
    methodCalls = <MethodCall>[];
    foregroundEventsController = StreamController<String?>.broadcast();
    siteEventsController = StreamController<String?>.broadcast();
    systemEventsController = StreamController<Map<String, dynamic>>.broadcast();
    currentForegroundApp = null;
    currentForegroundSite = null;
    dnsVpnRunning = false;
    a11yReturnPenaltyPending = false;
    pendingTamperEvents = <Map<String, dynamic>>[];
    pendingTimeChanged = false;
    navigateBrowserResult = false;
    visibleApps = <Map<String, dynamic>>[];
    screenInUse = true;
    permissionsStatus = <String, bool>{
      'usageStats': true,
      'notifications': true,
      'overlay': false,
      'batteryOptimizationIgnored': true,
      'accessibility': true,
      'vpn': false,
      'deviceAdmin': false,
      'deviceOwner': false,
    };

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, (MethodCall call) async {
      methodCalls.add(call);
      switch (call.method) {
        case 'getForegroundApp':
          return currentForegroundApp;
        case 'getForegroundSite':
          return currentForegroundSite;
        case 'getVisibleApps':
          if (visibleApps is Exception) throw visibleApps as Exception;
          return visibleApps;
        case 'isScreenInUse':
          if (screenInUse is Exception) throw screenInUse as Exception;
          return screenInUse;
        case 'getPermissionsStatus':
          return permissionsStatus;
        case 'openPermissionScreen':
          return true;
        case 'showBlockScreen':
          return true;
        case 'hideBlockScreen':
          return true;
        case 'navigateBrowserTo':
          return navigateBrowserResult;
        case 'startDnsVpn':
          dnsVpnRunning = true;
          return true;
        case 'stopDnsVpn':
          dnsVpnRunning = false;
          return true;
        case 'isDnsVpnRunning':
          return dnsVpnRunning;
        case 'setDnsBlockedDomains':
        case 'setDnsAdultListPath':
          return true;
        case 'setDnsAllowedDomains':
          return true;
        case 'setDnsUpstreamServers':
          return true;
        case 'getOrCreateLocalApiToken':
        case 'getLocalApiToken':
          return 'android_secret_token_hex';
        case 'isDeviceAdminActive':
          return permissionsStatus['deviceAdmin'] ?? false;
        case 'requestDeviceAdmin':
          permissionsStatus['deviceAdmin'] = true;
          return true;
        case 'isDeviceOwnerApp':
          return permissionsStatus['deviceOwner'] ?? false;
        case 'syncParentalDeviceOwnerPolicies':
          return permissionsStatus['deviceOwner'] ?? false;
        case 'setParentalModeActive':
          return true;
        case 'setAntiCheatProtectionState':
          return true;
        case 'showAccessibilityDisabledNotification':
          return true;
        case 'hideAccessibilityDisabledNotification':
          return true;
        case 'isAccessibilityReturnPenaltyPending':
          return a11yReturnPenaltyPending;
        case 'setAccessibilityReturnPenaltyPending':
          final args = Map<String, dynamic>.from(call.arguments as Map);
          a11yReturnPenaltyPending = args['pending'] == true;
          return true;
        case 'consumePendingTamperEvents':
          final out = List<Map<String, dynamic>>.from(pendingTamperEvents);
          pendingTamperEvents.clear();
          return out;
        case 'consumePendingTimeChanged':
          final was = pendingTimeChanged;
          pendingTimeChanged = false;
          return was;
        case 'getMonotonicClockInfo':
          return <String, dynamic>{
            'elapsedRealtimeMs': 120000,
            'wallNowSecs': 1750000000,
            'bootCount': 1,
          };
        case 'copyToClipboard':
          return true;
        case 'sendNotification':
          return true;
        case 'setSystemGrayscale':
          return 'daltonizer';
        case 'clearSystemGrayscale':
          return true;
        case 'syncPillConfig':
        case 'updatePillState':
        case 'showPillQuotaNotice':
        case 'hidePillOverlay':
        case 'setPillHideWhenAppOpen':
        case 'resetPillPosition':
          return true;
        case 'getPillHideWhenAppOpen':
          return false;
        default:
          return null;
      }
    });

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      const EventChannel(systemEventChannelName),
      MockStreamHandler.inline(
        onListen: (Object? arguments, MockStreamHandlerEventSink events) {
          systemEventsController.stream.listen(
            (ev) => events.success(ev),
            onError: (Object err) => events.error(code: 'ERR', message: '$err'),
          );
        },
      ),
    );

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      const EventChannel(eventChannelName),
      MockStreamHandler.inline(
        onListen: (Object? arguments, MockStreamHandlerEventSink events) {
          foregroundEventsController.stream.listen(
            (pkg) => events.success(pkg),
            onError: (Object err) => events.error(code: 'ERR', message: '$err'),
          );
        },
      ),
    );

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      const EventChannel(siteEventChannelName),
      MockStreamHandler.inline(
        onListen: (Object? arguments, MockStreamHandlerEventSink events) {
          siteEventsController.stream.listen(
            (site) => events.success(site),
            onError: (Object err) => events.error(code: 'ERR', message: '$err'),
          );
        },
      ),
    );
  });

  tearDown(() async {
    PlatformServices.setTestOverride(null);
    NotificationService().resetAll();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(const EventChannel(eventChannelName), null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(const EventChannel(siteEventChannelName), null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(const EventChannel(systemEventChannelName), null);
    await foregroundEventsController.close();
    await siteEventsController.close();
    await systemEventsController.close();
  });

  ForegroundDecisionDto makeDecision({
    required String identity,
    bool isBlocked = false,
    bool isWhitelisted = false,
    String? matchedEntityId,
    String? displayName,
    String reason = '',
    String? customReason,
    int? secondsUntilUnlock,
    int remainingSeconds = 0,
    int dailyQuotaSeconds = 0,
    int consumedSeconds = 0,
    int breathSeconds = 0,
    bool requiresBreath = false,
    int? breathGraceUntilUtc,
  }) {
    return ForegroundDecisionDto(
      identity: identity,
      isBlocked: isBlocked,
      isWhitelisted: isWhitelisted,
      matchedEntityId: matchedEntityId,
      displayName: displayName,
      reason: reason,
      customReason: customReason,
      secondsUntilUnlock: secondsUntilUnlock,
      remainingSeconds: remainingSeconds,
      dailyQuotaSeconds: dailyQuotaSeconds,
      consumedSeconds: consumedSeconds,
      breathSeconds: breathSeconds,
      requiresBreath: requiresBreath,
      breathGraceUntilUtc: breathGraceUntilUtc,
    );
  }

  test('encaminha decisão bloqueada do motor Rust para showBlockScreen com textos .arb', () async {
    final l10nPt = lookupAppLocalizations(const Locale('pt'));
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      localizations: () => l10nPt,
      evaluateForegroundFn: (pkg) async => makeDecision(
        identity: pkg,
        isBlocked: true,
        matchedEntityId: 'social_group',
        displayName: 'Redes Sociais',
        reason: 'quota',
        customReason: 'Estudar para a prova',
        secondsUntilUnlock: 14400,
        dailyQuotaSeconds: 1800,
        consumedSeconds: 1800,
      ),
    );

    await service.handleForegroundApp('com.instagram.android');

    final showCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
    expect(showCalls, hasLength(1));
    final args = Map<String, dynamic>.from(showCalls.single.arguments as Map);
    expect(args['groupName'], 'Redes Sociais');
    expect(args['packageName'], 'com.instagram.android');
    expect(args['goHome'], isTrue);
    expect(args['badgeText'], l10nPt.bloqueioBadge);
    expect(args['buttonText'], l10nPt.voltarParaInicio);
    expect(args['reason'], contains(l10nPt.motivoQuota));
    expect(args['reason'], contains('Estudar para a prova'));
    expect(args['timeUntilUnlock'], l10nPt.liberaEm('4h'));
  });

  test('localiza textos da tela de bloqueio em pt, en, zh e zh_Hant a partir das .arb', () async {
    final locales = [
      const Locale('pt'),
      const Locale('en'),
      const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hans'),
      const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'),
    ];

    for (final locale in locales) {
      methodCalls.clear();
      final l10n = lookupAppLocalizations(locale);
      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        localizations: () => l10n,
        evaluateForegroundFn: (pkg) async => makeDecision(
          identity: pkg,
          isBlocked: true,
          matchedEntityId: 'reddit',
          displayName: 'Reddit',
          reason: 'pomodoro',
          secondsUntilUnlock: 905,
        ),
      );

      await service.handleForegroundApp('com.reddit.frontpage');

      final args = Map<String, dynamic>.from(
        methodCalls.lastWhere((c) => c.method == 'showBlockScreen').arguments as Map,
      );
      expect(args['badgeText'], l10n.bloqueioBadge);
      expect(args['buttonText'], l10n.voltarParaInicio);
      expect(args['reason'], l10n.motivoPomodoro);
      expect(args['timeUntilUnlock'], l10n.liberaEm('15min 5s'));
    }
  });

  test('app permitido, na whitelist ou próprio Chronos não chama showBlockScreen', () async {
    final evaluated = <String>[];
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (pkg) async {
        evaluated.add(pkg);
        if (pkg == 'com.zhiliaoapp.musically') {
          return makeDecision(identity: pkg, isWhitelisted: true);
        }
        if (pkg == 'com.whatsapp') {
          return makeDecision(
            identity: pkg,
            matchedEntityId: 'wa',
            displayName: 'WhatsApp',
            remainingSeconds: 1500,
            dailyQuotaSeconds: 1800,
          );
        }
        return makeDecision(identity: pkg);
      },
    );

    await service.handleForegroundApp('com.android.settings');
    await service.handleForegroundApp('com.whatsapp');
    await service.handleForegroundApp('com.zhiliaoapp.musically');
    await service.handleForegroundApp(AndroidEnforcementService.chronosPackageName);

    expect(
      evaluated,
      ['com.android.settings', 'com.whatsapp', 'com.zhiliaoapp.musically'],
    );
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);
  });

  test('tick grava intervalo no motor Rust e bloqueia quando Rust retorna bloqueado', () async {
    var clock = DateTime(2026, 11, 23, 15, 0, 0);
    var consumed = 58;
    const quota = 60;
    final recorded = <String>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      localizations: () => lookupAppLocalizations(const Locale('en')),
      now: () => clock,
      evaluateForegroundFn: (pkg) async {
        final blocked = consumed >= quota;
        return makeDecision(
          identity: pkg,
          isBlocked: blocked,
          matchedEntityId: 'games',
          displayName: 'Jogos',
          reason: blocked ? 'quota' : '',
          secondsUntilUnlock: blocked ? 3600 : null,
          remainingSeconds: (quota - consumed).clamp(0, quota),
          dailyQuotaSeconds: quota,
          consumedSeconds: consumed,
        );
      },
      recordUsageIntervalFn: (identity, startUtc, endUtc) async {
        recorded.add('$identity:$startUtc->$endUtc');
        consumed += endUtc - startUtc;
        return true;
      },
    );

    await service.handleForegroundApp('com.supercell.clashroyale');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    clock = clock.add(const Duration(seconds: 1));
    await service.tick();
    expect(recorded, hasLength(1));
    expect(consumed, 59);
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    clock = clock.add(const Duration(seconds: 1));
    await service.tick();
    expect(recorded, hasLength(2));
    expect(consumed, 60);
    final showCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
    expect(showCalls, hasLength(1));
    final args = Map<String, dynamic>.from(showCalls.single.arguments as Map);
    expect(args['groupName'], 'Jogos');
    expect(args['reason'], lookupAppLocalizations(const Locale('en')).motivoQuota);

    // Enquanto bloqueado, novos ticks não continuam gravando uso
    clock = clock.add(const Duration(seconds: 1));
    await service.tick();
    expect(recorded, hasLength(2));
  });

  test('start escuta EventChannel de troca de app e trata launcher vs app permitido', () async {
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (pkg) async {
        if (pkg == 'com.instagram.android') {
          return makeDecision(
            identity: pkg,
            isBlocked: true,
            matchedEntityId: 'insta',
            displayName: 'Instagram',
            reason: 'forced',
          );
        }
        return makeDecision(identity: pkg);
      },
    );

    await service.start();
    foregroundEventsController.add('com.instagram.android');
    await pumpEventQueue();

    final showCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
    expect(showCalls, hasLength(1));
    final args = Map<String, dynamic>.from(showCalls.single.arguments as Map);
    expect(args['timeUntilUnlock'], lookupAppLocalizations(const Locale('pt')).bloqueioManualAtivo);

    // Ir para o launcher após GLOBAL_ACTION_HOME não esconde o overlay
    foregroundEventsController.add('com.google.android.apps.nexuslauncher');
    await pumpEventQueue();
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), isEmpty);

    // Abrir outro app permitido esconde o overlay
    foregroundEventsController.add('com.whatsapp');
    await pumpEventQueue();
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));

    await service.stop();
  });

  test('onboarding mínimo lê estado de Acessibilidade e abre tela de configuração', () async {
    permissionsStatus = <String, bool>{
      'usageStats': true,
      'notifications': true,
      'overlay': false,
      'batteryOptimizationIgnored': false,
      'accessibility': false,
    };

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (pkg) async => makeDecision(identity: pkg),
    );

    final summary = await service.getPermissionsSummary();
    expect(summary.usageStats, isTrue);
    expect(summary.accessibility, isFalse);
    expect(summary.canTrackUsage, isTrue);
    expect(summary.canBlockApps, isFalse);

    expect(await service.openAccessibilityOnboarding(), isTrue);
    final openCall = methodCalls.lastWhere((c) => c.method == 'openPermissionScreen');
    expect(openCall.arguments, {'permission': 'accessibility'});
  });

  test('extractHostFromUrl normaliza hosts de navegadores e rejeita URLs internas ou buscas', () {
    expect(
      AndroidEnforcementService.extractHostFromUrl('https://www.youtube.com/watch?v=dQw4w9WgXcQ'),
      'youtube.com',
    );
    expect(
      AndroidEnforcementService.extractHostFromUrl('http://m.youtube.com/shorts/abc'),
      'm.youtube.com',
    );
    expect(
      AndroidEnforcementService.extractHostFromUrl('www.reddit.com/r/rust/'),
      'reddit.com',
    );
    expect(
      AndroidEnforcementService.extractHostFromUrl('  HTTPS://WWW.X.COM./home  '),
      'x.com',
    );
    expect(
      AndroidEnforcementService.extractHostFromUrl('instagram.com:443/reels#top'),
      'instagram.com',
    );

    expect(AndroidEnforcementService.extractHostFromUrl(null), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('  '), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('about:blank'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('chrome://settings'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('edge://newtab'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('brave://rewards'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('moz-extension://id/popup.html'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('Search or type web address'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('v2.1'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('http://127.0.0.1:4545/blocked'), isNull);
    expect(AndroidEnforcementService.extractHostFromUrl('localhost:3000'), isNull);
  });

  test('site lido do navegador vai para evaluateForeground e recordUsageInterval e bloqueia ao estourar cota', () async {
    var clock = DateTime(2026, 11, 23, 18, 0, 0);
    var consumedSite = 59;
    const quota = 60;
    final recorded = <String>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      localizations: () => lookupAppLocalizations(const Locale('pt')),
      now: () => clock,
      tickInterval: const Duration(hours: 1),
      getDnsBlockedDomainsFn: () async => consumedSite >= quota ? ['youtube.com'] : const [],
      evaluateForegroundFn: (identity) async {
        if (identity == 'm.youtube.com' || identity == 'youtube.com') {
          final blocked = consumedSite >= quota;
          return makeDecision(
            identity: identity,
            isBlocked: blocked,
            matchedEntityId: 'yt_web',
            displayName: 'YouTube Web',
            reason: blocked ? 'quota' : '',
            secondsUntilUnlock: blocked ? 3600 : null,
            remainingSeconds: (quota - consumedSite).clamp(0, quota),
            dailyQuotaSeconds: quota,
            consumedSeconds: consumedSite,
          );
        }
        return makeDecision(identity: identity);
      },
      recordUsageIntervalFn: (identity, startUtc, endUtc) async {
        recorded.add('$identity:$startUtc->$endUtc');
        if (identity == 'm.youtube.com') {
          consumedSite += endUtc - startUtc;
        }
        return true;
      },
    );

    await service.start();
    foregroundEventsController.add('com.android.chrome');
    siteEventsController.add('https://m.youtube.com/watch?v=123');
    await pumpEventQueue();

    expect(service.currentPackageName, 'com.android.chrome');
    expect(service.currentSiteHost, 'm.youtube.com');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    clock = clock.add(const Duration(seconds: 1));
    await service.tick();

    expect(recorded, [startsWith('m.youtube.com:')]);
    expect(consumedSite, 60);
    final showCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
    expect(showCalls, hasLength(1));
    final args = Map<String, dynamic>.from(showCalls.single.arguments as Map);
    expect(args['groupName'], 'm.youtube.com');
    expect(args['packageName'], 'com.android.chrome');
    expect(args['goHome'], isFalse);
    expect(args['isSite'], isTrue);

    // Trocar de aba para site permitido esconde a tela de bloqueio
    siteEventsController.add('https://developer.android.com/guide');
    await pumpEventQueue();
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));

    await service.stop();
  });

  test('startDnsVpn sincroniza domínios bloqueados do motor e controla o serviço VPN', () async {
    permissionsStatus['vpn'] = true;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getDnsBlockedDomainsFn: () async => ['youtube.com', 'reddit.com'],
    );

    final perms = await service.getPermissionsSummary();
    expect(perms.vpn, isTrue);

    expect(await service.startDnsVpn(), isTrue);
    final syncCall = methodCalls.lastWhere((c) => c.method == 'setDnsBlockedDomains');
    expect(syncCall.arguments, {
      'domains': ['reddit.com', 'youtube.com'],
    });
    expect(methodCalls.any((c) => c.method == 'startDnsVpn'), isTrue);
    expect(await service.isDnsVpnRunning(), isTrue);

    expect(await service.stopDnsVpn(), isTrue);
    expect(await service.isDnsVpnRunning(), isFalse);
  });

  test('manifest da extensão Firefox declara browser_specific_settings.gecko_android', () {
    final raw = File('chronos_extension_firefox/manifest.json').readAsStringSync();
    final json = jsonDecode(raw) as Map<String, dynamic>;
    final bss = json['browser_specific_settings'] as Map<String, dynamic>;
    final geckoAndroid = bss['gecko_android'] as Map<String, dynamic>?;
    expect(geckoAndroid, isNotNull);
    expect(geckoAndroid!['strict_min_version'], isA<String>());
    expect((geckoAndroid['strict_min_version'] as String).isNotEmpty, isTrue);
  });

  test('WebBlockServer autenticado exige token secreto (sem token -> 401, com token -> 200)', () async {
    final token = WebBlockServer.generateSecretToken();
    expect(token.length, 64);

    final started = await WebBlockServer.start(
      port: 0,
      authToken: token,
      requireAuth: true,
    );
    expect(started, isTrue);

    final prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    final client = HttpClient();
    try {
      final base = 'http://127.0.0.1:${WebBlockServer.port}';

      Future<HttpClientResponse> sendReq(
        String path, {
        String method = 'GET',
        Map<String, String> headers = const {},
      }) async {
        final req = await client.openUrl(method, Uri.parse('$base$path'));
        headers.forEach(req.headers.set);
        return req.close();
      }

      // 1. Sem token -> 401
      final rNoToken = await sendReq('/api/ping');
      expect(rNoToken.statusCode, HttpStatus.unauthorized);
      await rNoToken.drain<void>();

      // 2. Token errado -> 401
      final rWrong = await sendReq('/api/ping', headers: {'Authorization': 'Bearer wrong_token'});
      expect(rWrong.statusCode, HttpStatus.unauthorized);
      await rWrong.drain<void>();

      // 3. Preflight OPTIONS -> 204
      final rOpt = await sendReq('/api/ping', method: 'OPTIONS');
      expect(rOpt.statusCode, HttpStatus.noContent);
      await rOpt.drain<void>();

      // 4. Bearer token válido -> 200
      final rBearer = await sendReq('/api/ping', headers: {'Authorization': 'Bearer $token'});
      expect(rBearer.statusCode, HttpStatus.ok);
      final bodyBearer = await utf8.decoder.bind(rBearer).join();
      expect(jsonDecode(bodyBearer)['pong'], isTrue);

      // 5. X-Chronos-Token válido -> 200
      final rHeader = await sendReq('/api/ping', headers: {'X-Chronos-Token': token});
      expect(rHeader.statusCode, HttpStatus.ok);
      await rHeader.drain<void>();

      // 6. Query param ?token= não deve autenticar (token nunca vai em URL) -> 401
      final rQuery = await sendReq('/api/ping?token=$token');
      expect(rQuery.statusCode, HttpStatus.unauthorized);
      await rQuery.drain<void>();
    } finally {
      client.close(force: true);
      HttpOverrides.global = prevOverrides;
      await WebBlockServer.stop();
      WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
    }
  });

  test('WebBlockServer serve página de bloqueio (/blocked) sem token em modo somente leitura', () async {
    final token = WebBlockServer.generateSecretToken();
    final started = await WebBlockServer.start(
      port: 0,
      authToken: token,
      requireAuth: true,
    );
    expect(started, isTrue);

    final prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    final client = HttpClient();
    try {
      final base = 'http://127.0.0.1:${WebBlockServer.port}';

      // 1. GET /blocked, / e /blocked.html sem token -> 200 HTML somente leitura
      for (final p in ['/blocked?entity=youtube&site=YouTube&url=https%3A%2F%2Fyoutube.com', '/', '/blocked.html?site=reddit.com']) {
        final req = await client.getUrl(Uri.parse('$base$p'));
        final res = await req.close();
        expect(res.statusCode, HttpStatus.ok, reason: 'Expected 200 for $p without token');
        final html = await utf8.decoder.bind(res).join();
        expect(html, contains('<!DOCTYPE html>'));
        expect(html, isNot(contains(token)));
        expect(html, isNot(contains('URLSearchParams(window.location.search).get(\'token\')')));
        expect(html, isNot(contains('id="btn-token"')));
      }

      // 2. POST /blocked ou chamadas de API sem token continuam bloqueadas (401)
      final postReq = await client.postUrl(Uri.parse('$base/blocked'));
      final postRes = await postReq.close();
      expect(postRes.statusCode, HttpStatus.unauthorized);
      await postRes.drain<void>();

      final apiReq = await client.postUrl(Uri.parse('$base/api/emergency-token?entityId=youtube'));
      final apiRes = await apiReq.close();
      expect(apiRes.statusCode, HttpStatus.unauthorized);
      await apiRes.drain<void>();
    } finally {
      client.close(force: true);
      HttpOverrides.global = prevOverrides;
      await WebBlockServer.stop();
      WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
    }
  });

  test('Device Admin no onboarding, token local e pareamento na extensão Firefox', () async {
    String? startedWithToken;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      startLocalApiServerWithTokenFn: (token) async {
        startedWithToken = token;
        return true;
      },
    );

    final summaryBefore = await service.getPermissionsSummary();
    expect(summaryBefore.deviceAdmin, isFalse);

    expect(await service.openDeviceAdminOnboarding(), isTrue);
    final summaryAfter = await service.getPermissionsSummary();
    expect(summaryAfter.deviceAdmin, isTrue);

    await service.start();
    expect(startedWithToken, 'android_secret_token_hex');
    expect(await service.copyLocalApiTokenForPairing(), isTrue);
    final copyCall = methodCalls.lastWhere((c) => c.method == 'copyToClipboard');
    expect(copyCall.arguments, {'text': 'android_secret_token_hex'});
    await service.stop();
  });

  test('Acessibilidade desligada com Anti-Burla ativo gera notificação persistente, tamper_log e penalidade na volta', () async {
    final recordedTampers = <Map<String, dynamic>>[];
    var penaltyAppliedCount = 0;

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: true,
        mode: 'CHALLENGE',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      recordTamperEventFn: ({
        required String kind,
        required String detail,
        required bool applyPenaltyIfConfigured,
      }) async {
        recordedTampers.add({
          'kind': kind,
          'detail': detail,
          'applyPenalty': applyPenaltyIfConfigured,
        });
        return true;
      },
      applyTamperPenaltyFn: () async {
        penaltyAppliedCount++;
        return true;
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    expect(recordedTampers, isEmpty);
    expect(penaltyAppliedCount, 0);

    // Acessibilidade é desligada com Anti-Burla ativo
    permissionsStatus['accessibility'] = false;
    systemEventsController.add({'type': 'accessibility_changed', 'enabled': false});
    await pumpEventQueue();
    await service.tick(); // 2o tick não deve duplicar registro de burla

    expect(
      methodCalls.where((c) => c.method == 'showAccessibilityDisabledNotification'),
      isNotEmpty,
    );
    expect(recordedTampers, hasLength(1));
    expect(recordedTampers.single['kind'], 'accessibility_disabled');
    expect(recordedTampers.single['applyPenalty'], isFalse);
    expect(a11yReturnPenaltyPending, isTrue);
    expect(penaltyAppliedCount, 0);

    // Na volta da Acessibilidade, cancela notificação e aplica penalidade do motor
    permissionsStatus['accessibility'] = true;
    systemEventsController.add({'type': 'accessibility_changed', 'enabled': true});
    await pumpEventQueue();

    expect(
      methodCalls.where((c) => c.method == 'hideAccessibilityDisabledNotification'),
      isNotEmpty,
    );
    expect(penaltyAppliedCount, 1);
    expect(a11yReturnPenaltyPending, isFalse);

    await service.stop();
  });

  test('time_changed notifica hora confiável do motor e reavalia app em primeiro plano', () async {
    final timeNotifications = <Map<String, dynamic>>[];
    final evaluated = <String>[];
    currentForegroundApp = 'com.instagram.android';

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async {
        evaluated.add(id);
        return makeDecision(identity: id);
      },
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: true,
        mode: 'NUKE',
        nukeRemainingSeconds: 3600,
        challengeText: '',
      ),
      syncTrustedClockFn: ({
        required int elapsedRealtimeMs,
        int? wallNowSecs,
        int? bootCount,
      }) async =>
          const AndroidClockSyncResult(
        trustedNowUtc: 1750000000,
        offsetSeconds: 0,
        clockTamperDetected: false,
      ),
      notifyTimeChangedFn: ({
        required int elapsedRealtimeMs,
        int? wallNowSecs,
        int? bootCount,
      }) async {
        timeNotifications.add({
          'elapsedRealtimeMs': elapsedRealtimeMs,
          'wallNowSecs': wallNowSecs,
          'bootCount': bootCount,
        });
        return const AndroidClockSyncResult(
          trustedNowUtc: 1750000010,
          offsetSeconds: 3600,
          clockTamperDetected: true,
          eventDetail: 'Relógio do sistema atrasado em 1 h',
        );
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    evaluated.clear();

    systemEventsController.add({
      'type': 'time_changed',
      'action': 'android.intent.action.TIME_SET',
      'elapsedRealtimeMs': 130000,
      'wallNowSecs': 1749996410,
      'bootCount': 1,
    });
    await pumpEventQueue();

    expect(timeNotifications, hasLength(1));
    expect(timeNotifications.single['elapsedRealtimeMs'], 130000);
    expect(timeNotifications.single['wallNowSecs'], 1749996410);
    expect(evaluated, contains('com.instagram.android'));

    await service.stop();
  });

  test('extensão Firefox trata 401 e envia Authorization Bearer após parear token', () async {
    final whichNode = await Process.run('which', ['node']);
    if (whichNode.exitCode != 0) return;

    const script = r'''
const fs = require("fs");
const vm = require("vm");
const assert = require("assert");

(async () => {
  const storageData = {};
  const msgListeners = [];
  const fetchCalls = [];
  const expectedToken = "secret_pair_token_123";

  const ctx = {
    console,
    URL,
    URLSearchParams,
    AbortController,
    setTimeout: () => 0,
    clearTimeout: () => {},
    setInterval: () => 0,
    ChronosFocusCore: { buildFocusCss: () => "", getRedirectTarget: () => null },
    fetch: async (url, opts = {}) => {
      const auth = (opts.headers && (opts.headers.Authorization || opts.headers.authorization)) || "";
      fetchCalls.push({ url: String(url), auth });
      if (auth !== `Bearer ${expectedToken}`) {
        return { ok: false, status: 401, json: async () => ({ error: "unauthorized" }) };
      }
      return {
        ok: true,
        status: 200,
        json: async () => ({
          online: true,
          antiCheatActive: false,
          antiCheatMode: "OFF",
          sites: [{ entityId: "yt", displayName: "YouTube", pattern: "youtube.com", isBlocked: true, remainingSeconds: 0 }],
          focusFilters: {},
        }),
      };
    },
    chrome: {
      runtime: {
        lastError: null,
        getManifest: () => ({ version: "1.1.0" }),
        onMessage: { addListener: (fn) => msgListeners.push(fn) },
        sendMessage: () => Promise.resolve(),
      },
      storage: {
        local: {
          get: (_k, cb) => cb({ ...storageData }),
          set: (obj, cb) => { Object.assign(storageData, obj); if (cb) cb(); },
          remove: () => {},
        },
      },
      windows: { getLastFocused: (_o, cb) => cb({ focused: false }), onRemoved: { addListener: () => {} } },
      tabs: {
        query: (_q, cb) => cb([]),
        update: () => {},
        sendMessage: async () => {},
        onUpdated: { addListener: () => {} },
        onActivated: { addListener: () => {} },
        onRemoved: { addListener: () => {} },
      },
      webNavigation: { onBeforeNavigate: { addListener: () => {} }, onHistoryStateUpdated: { addListener: () => {} } },
      alarms: { create: () => {}, onAlarm: { addListener: () => {} } },
      browserAction: { setBadgeText: () => {}, setBadgeBackgroundColor: () => {} },
    },
  };
  ctx.globalThis = ctx;
  vm.runInNewContext(fs.readFileSync("chronos_extension_firefox/background.js", "utf8"), ctx);

  await ctx.syncWithChronos();
  let st = null;
  msgListeners[0]({ type: "GET_STATUS" }, {}, (r) => { st = r; });
  assert.strictEqual(st.authRequired, true);
  assert.strictEqual(st.isConnected, false);

  let pairResp = null;
  await new Promise((resolve) => {
    msgListeners[0]({ type: "SET_API_TOKEN", token: expectedToken }, {}, (r) => {
      pairResp = r;
      resolve();
    });
  });
  assert.strictEqual(pairResp.success, true);
  assert.strictEqual(pairResp.authRequired, false);
  assert.strictEqual(pairResp.isConnected, true);
  assert.strictEqual(storageData.chronosApiToken, expectedToken);
  assert.ok(fetchCalls.some((c) => c.auth === `Bearer ${expectedToken}` && c.url.includes("/api/status")));

  // Verificar que redirecionamentos para /blocked não incluem ?token= na URL
  const updatedTabs = [];
  ctx.chrome.tabs.update = (_tabId, info) => updatedTabs.push(info.url);
  ctx.redirectToBlockPage(1, "https://youtube.com", { entityId: "yt", displayName: "YouTube" });
  ctx.redirectToLauncherBlockPage(1, "https://store.steampowered.com/app/1", "Jogo", "Filtro");
  ctx.applyServerVerdict(1, "https://adult.example", { blocked: true, targetType: "ADULT", reason: "Adulto" });
  assert.strictEqual(updatedTabs.length, 3);
  for (const u of updatedTabs) {
    assert.ok(u.includes("/blocked?"), "Expected /blocked URL: " + u);
    assert.ok(!u.includes("token="), "Token must never appear in URL: " + u);
    assert.ok(!u.includes(expectedToken), "Secret token leaked in URL: " + u);
  }
  console.log("FIREFOX_PAIRING_OK");
})();
''';
    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, 0, reason: '${res.stdout}\n${res.stderr}');
    expect(res.stdout.toString(), contains('FIREFOX_PAIRING_OK'));

    for (final bgPath in ['chronos_extension/background.js', 'chronos_extension_firefox/background.js']) {
      final bgContent = File(bgPath).readAsStringSync();
      expect(bgContent.contains('token='), isFalse, reason: '$bgPath must not put token= in URLs');
      expect(bgContent.contains('appendTokenParam'), isFalse, reason: '$bgPath must not keep appendTokenParam');
    }
  });

  test('Device Owner aplica restrições enquanto parental vale e remove ao terminar', () async {
    permissionsStatus['deviceOwner'] = true;
    var currentOnboarding = const OnboardingStateDto(
      isOnboarded: true,
      appMode: 'PARENTAL',
      deviceRole: 'CHILD',
      deviceId: 'child-1',
      pairingCode: 'CHR-1111',
      isPaired: true,
      pairingPayloadQr: '',
    );

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      getOnboardingStateFn: () async => currentOnboarding,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    final applyCall = methodCalls.lastWhere((c) => c.method == 'syncParentalDeviceOwnerPolicies');
    expect(applyCall.arguments, {'active': true});

    // Encerrar modo parental (reset onboarding ou troca para auto-controle)
    currentOnboarding = const OnboardingStateDto(
      isOnboarded: false,
      appMode: 'SELF_CONTROL',
      deviceRole: 'NONE',
      deviceId: 'child-1',
      pairingCode: 'CHR-1111',
      isPaired: false,
      pairingPayloadQr: '',
    );
    await service.tick();

    final clearCall = methodCalls.lastWhere((c) => c.method == 'syncParentalDeviceOwnerPolicies');
    expect(clearCall.arguments, {'active': false});

    await service.stop();
  });

  test('VPN de DNS inicia automaticamente quando há regra de site e para quando regras acabam', () async {
    permissionsStatus['vpn'] = true;
    var hasSiteRule = false;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getDnsBlockedDomainsFn: () async => const [],
      hasSiteRulesFn: () async => hasSiteRule,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    expect(dnsVpnRunning, isFalse);
    expect(methodCalls.where((c) => c.method == 'startDnsVpn'), isEmpty);

    // Regra de site criada (mesmo ainda dentro da cota): VPN de DNS deve iniciar
    hasSiteRule = true;
    await service.syncDnsBlockedDomains();
    expect(dnsVpnRunning, isTrue);
    expect(methodCalls.where((c) => c.method == 'startDnsVpn'), hasLength(1));

    // Chamadas seguintes não reiniciam a VPN já ativa
    await service.syncDnsBlockedDomains();
    expect(methodCalls.where((c) => c.method == 'startDnsVpn'), hasLength(1));

    // Ao remover todas as regras de site, VPN gerenciada para
    hasSiteRule = false;
    await service.syncDnsBlockedDomains();
    expect(dnsVpnRunning, isFalse);
    expect(methodCalls.where((c) => c.method == 'stopDnsVpn'), hasLength(1));

    await service.stop();
  });

  test('notificações de cota, fim de cota, Pomodoro e Anti-Burla passam por AndroidPlatformServices.sendNotification', () async {
    final androidPlatform = AndroidPlatformServices();
    PlatformServices.setTestOverride(androidPlatform);
    final notif = NotificationService()..resetAll();
    final l10nPt = lookupAppLocalizations(const Locale('pt'));
    setAppLanguageCode('pt-BR');

    var remaining = 900;
    var consumed = 900;
    const quota = 1800;
    var pomoPhase = 'OFF';
    var pomoCycle = 1;

    final service = AndroidEnforcementService(
      platform: androidPlatform,
      notificationService: notif,
      localizations: () => l10nPt,
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async {
        if (id == 'com.instagram.android') {
          final blocked = remaining <= 0;
          return makeDecision(
            identity: id,
            isBlocked: blocked,
            matchedEntityId: 'social',
            displayName: 'Instagram',
            reason: blocked ? 'quota' : '',
            remainingSeconds: remaining,
            dailyQuotaSeconds: quota,
            consumedSeconds: consumed,
          );
        }
        return makeDecision(identity: id);
      },
      getPomodoroStateFn: () async => PomodoroStateDto(
        phase: pomoPhase,
        remainingSeconds: 60,
        cycle: pomoCycle,
        totalCycles: 4,
        focusMinutes: 25,
        breakMinutes: 5,
      ),
      notifyTimeChangedFn: ({
        required int elapsedRealtimeMs,
        int? wallNowSecs,
        int? bootCount,
      }) async =>
          const AndroidClockSyncResult(
        trustedNowUtc: 1750000010,
        offsetSeconds: 3600,
        clockTamperDetected: true,
        eventDetail: 'Relógio atrasado em 1h',
      ),
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();

    // 1. Abertura de app monitorado + aviso de 15 min restantes
    await service.handleForegroundApp('com.instagram.android');
    var sendCalls = methodCalls.where((c) => c.method == 'sendNotification').toList();
    expect(sendCalls.length, greaterThanOrEqualTo(2));
    expect(
      sendCalls.any((c) => (c.arguments as Map)['urgency'] == 'low'),
      isTrue,
    );
    expect(
      sendCalls.any((c) => (c.arguments as Map)['title'] == l10nPt.chronosTempoDeTelaRestante),
      isTrue,
    );

    // 2. Fim de cota gera notificação crítica
    methodCalls.clear();
    remaining = 0;
    consumed = 1800;
    await service.handleForegroundApp('com.instagram.android');
    sendCalls = methodCalls.where((c) => c.method == 'sendNotification').toList();
    expect(
      sendCalls.any((c) =>
          (c.arguments as Map)['title'] == l10nPt.chronosTempoDeTelaEsgotado &&
          (c.arguments as Map)['urgency'] == 'critical'),
      isTrue,
    );

    // 3. Transição de Pomodoro em segundo plano notifica via AndroidPlatformServices
    methodCalls.clear();
    pomoPhase = 'FOCUS';
    await service.tick();
    sendCalls = methodCalls.where((c) => c.method == 'sendNotification').toList();
    expect(
      sendCalls.any((c) =>
          (c.arguments as Map)['title'] == l10nPt.pomodoroTitulo &&
          (c.arguments as Map)['body'] == l10nPt.pomodoroNotifFoco(1, 4)),
      isTrue,
    );

    // 4. Evento de Anti-Burla (relógio adulterado) notifica com urgência crítica
    methodCalls.clear();
    systemEventsController.add({
      'type': 'time_changed',
      'elapsedRealtimeMs': 130000,
      'wallNowSecs': 1749996410,
      'bootCount': 1,
    });
    await pumpEventQueue();
    sendCalls = methodCalls.where((c) => c.method == 'sendNotification').toList();
    expect(
      sendCalls.any((c) =>
          (c.arguments as Map)['title'] == 'Chronos Anti-Burla' &&
          (c.arguments as Map)['urgency'] == 'critical'),
      isTrue,
    );

    await service.stop();
  });

  test('escala de cinza no Android segue escopo system vs browser, horário e restaura ao parar', () async {
    var grayCfg = const GrayscaleConfigDto(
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

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getGrayscaleConfigFn: () async => grayCfg,
      getFocusFiltersFn: () async => null,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), isEmpty);

    // Escopo browser: só ativa quando um navegador está em primeiro plano
    grayCfg = const GrayscaleConfigDto(
      mode: 'scheduled',
      scope: 'browser',
      scheduleHour: 22,
      scheduleMinute: 0,
      transitionMinutes: 60,
      endHour: 6,
      endMinute: 0,
      systemSupported: true,
      currentIntensity: 0.5,
    );
    await service.handleForegroundApp('com.whatsapp');
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), isEmpty);

    await service.handleForegroundApp('com.android.chrome');
    final browserGray = methodCalls.lastWhere((c) => c.method == 'setSystemGrayscale');
    expect(browserGray.arguments, {'intensity': 0.5});

    // Sair do navegador limpa o filtro
    await service.handleForegroundApp('com.whatsapp');
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), isNotEmpty);

    // Escopo system: ativa em qualquer app (ex.: horário/manual) e restaura no stop()
    methodCalls.clear();
    grayCfg = const GrayscaleConfigDto(
      mode: 'manual',
      scope: 'system',
      scheduleHour: 22,
      scheduleMinute: 0,
      transitionMinutes: 60,
      endHour: 6,
      endMinute: 0,
      systemSupported: true,
      currentIntensity: 1.0,
    );
    await service.tick();
    final systemGray = methodCalls.lastWhere((c) => c.method == 'setSystemGrayscale');
    expect(systemGray.arguments, {'intensity': 1.0});

    await service.stop();
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), hasLength(1));
  });

  test('GRAY-R2: escopo browser no Android pula navegador com extensão conectada e aplica nos sem extensão', () async {
    var grayCfg = const GrayscaleConfigDto(
      mode: 'manual',
      scope: 'browser',
      scheduleHour: 22,
      scheduleMinute: 0,
      transitionMinutes: 60,
      endHour: 6,
      endMinute: 0,
      systemSupported: true,
      currentIntensity: 1.0,
    );
    var firefoxConnected = true;

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getGrayscaleConfigFn: () async => grayCfg,
      getFocusFiltersFn: () async => null,
      isBrowserExtensionConnectedFn: (browser) => browser == 'firefox' && firefoxConnected,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    methodCalls.clear();

    // Firefox WITH extension connected -> CSS applies grayscale, system overlay/daltonizer stays off
    await service.handleForegroundApp('org.mozilla.firefox');
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), isEmpty);

    // Chrome (no extension) -> applies system grayscale while focused, clears on exit
    await service.handleForegroundApp('com.android.chrome');
    expect(
      methodCalls.where((c) => c.method == 'setSystemGrayscale').map((c) => c.arguments).toList(),
      [{'intensity': 1.0}],
    );

    // Back to Firefox WITH extension connected -> clears system grayscale (no duplication)
    await service.handleForegroundApp('org.mozilla.firefox');
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), hasLength(1));

    // Firefox WITHOUT extension connected -> applies system grayscale, clears on leaving browser
    methodCalls.clear();
    firefoxConnected = false;
    await service.tick();
    expect(
      methodCalls.where((c) => c.method == 'setSystemGrayscale').map((c) => c.arguments).toList(),
      [{'intensity': 1.0}],
    );
    await service.handleForegroundApp('com.whatsapp');
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), hasLength(1));

    // Scope system applies even on Firefox with extension connected
    methodCalls.clear();
    firefoxConnected = true;
    grayCfg = const GrayscaleConfigDto(
      mode: 'manual',
      scope: 'system',
      scheduleHour: 22,
      scheduleMinute: 0,
      transitionMinutes: 60,
      endHour: 6,
      endMinute: 0,
      systemSupported: true,
      currentIntensity: 1.0,
    );
    await service.handleForegroundApp('org.mozilla.firefox');
    expect(
      methodCalls.where((c) => c.method == 'setSystemGrayscale').map((c) => c.arguments).toList(),
      [{'intensity': 1.0}],
    );

    await service.stop();
  });

  test('filtro +18 no Android bloqueia URL adulta no navegador e exibe tela de bloqueio', () async {
    final recordedAttempts = <Map<String, String>>[];
    var adultFilterState = const AdultFilterDto(
      enabled: true,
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
      screenThresholdPorn: 0.50,
      screenThresholdHentai: 0.50,
      screenThresholdSexy: 0.60,
      screenThresholdCombined: 0.70,
      parentalForced: false,
      domainListSize: 1000,
    );

    final service = AndroidEnforcementService(
      evaluateForegroundFn: (identity) async => const ForegroundDecisionDto(
        identity: 'pornhub.com',
        isBlocked: false,
        isWhitelisted: false,
        matchedEntityId: null,
        displayName: null,
        reason: '',
        customReason: null,
        secondsUntilUnlock: null,
        remainingSeconds: 0,
        dailyQuotaSeconds: 0,
        consumedSeconds: 0,
        breathSeconds: 0,
        requiresBreath: false,
        breathGraceUntilUtc: null,
      ),
      getAdultFilterFn: () => adultFilterState,
      recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async {
        recordedAttempts.add({'entity': entity, 'ruleId': ruleId, 'kind': kind});
        return true;
      },
    );

    await service.handleForegroundApp('com.android.chrome');
    methodCalls.clear();

    // 1. Acessa URL adulta -> detectada pelo filtro +18 e bloqueada com showBlockScreen
    await service.handleForegroundSite('https://www.pornhub.com/video/123');

    final blockCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
    expect(blockCalls, isNotEmpty, reason: 'Deveria exibir a tela de bloqueio para pornhub.com');
    expect(blockCalls.first.arguments['groupName'], contains('pornhub.com'));
    expect(blockCalls.first.arguments['isSite'], isTrue);
    expect(blockCalls.first.arguments['goHome'], isFalse);
    expect(recordedAttempts, isNotEmpty);
    expect(recordedAttempts.first['ruleId'], equals('adult_filter'));
    expect(recordedAttempts.first['entity'], equals('pornhub.com'));

    // 2. Com o domínio na allowlist de exceções -> não bloqueia
    methodCalls.clear();
    adultFilterState = const AdultFilterDto(
      enabled: true,
      useDomainList: true,
      safeSearch: false,
      logAttempts: true,
      allowlist: ['pornhub.com'],
      dnsProtection: false,
      dnsProvider: 'adguard',
      imageAi: false,
      screenAi: false,
      screenMode: 'cover',
      screenSensitivity: 'balanced',
      screenThresholdPorn: 0.50,
      screenThresholdHentai: 0.50,
      screenThresholdSexy: 0.60,
      screenThresholdCombined: 0.70,
      parentalForced: false,
      domainListSize: 1000,
    );

    await service.handleForegroundSite('https://www.pornhub.com/video/123');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);
  });

  test('syncDnsBlockedDomains sincroniza domínios +18, allowlist de exceções e DNS família', () async {
    var adultFilterState = const AdultFilterDto(
      enabled: true,
      useDomainList: true,
      safeSearch: true,
      logAttempts: true,
      allowlist: ['excecao.com'],
      dnsProtection: true,
      dnsProvider: 'adguard',
      imageAi: false,
      screenAi: false,
      screenMode: 'cover',
      screenSensitivity: 'balanced',
      screenThresholdPorn: 0.50,
      screenThresholdHentai: 0.50,
      screenThresholdSexy: 0.60,
      screenThresholdCombined: 0.70,
      parentalForced: false,
      domainListSize: 1000,
    );

    final service = AndroidEnforcementService(
      getDnsBlockedDomainsFn: () async => ['site-manual.com'],
      getAdultFilterFn: () => adultFilterState,
      hasSiteRulesFn: () async => false,
    );

    await service.syncDnsBlockedDomains(force: true);

    // 1. setDnsAllowedDomains recebe exceções da allowlist
    final allowedCalls = methodCalls.where((c) => c.method == 'setDnsAllowedDomains').toList();
    expect(allowedCalls, isNotEmpty);
    expect(allowedCalls.last.arguments['domains'], contains('excecao.com'));

    // 2. setDnsUpstreamServers recebe IPs do provedor AdGuard Família
    final upstreamCalls = methodCalls.where((c) => c.method == 'setDnsUpstreamServers').toList();
    expect(upstreamCalls, isNotEmpty);
    expect(upstreamCalls.last.arguments['servers'], equals(['94.140.14.15', '94.140.15.16']));

    // 3. setDnsBlockedDomains contém sites manuais e domínios da lista de adultos (ex.: pornhub.com)
    final blockedCalls = methodCalls.where((c) => c.method == 'setDnsBlockedDomains').toList();
    expect(blockedCalls, isNotEmpty);
    final blockedList = List<String>.from(blockedCalls.last.arguments['domains'] as List);
    expect(blockedList, contains('site-manual.com'));
    expect(blockedList, contains('pornhub.com'));
    // Domínio na allowlist NÃO deve estar na lista de bloqueados
    expect(blockedList.contains('excecao.com'), isFalse);

    // 4. VPN foi iniciada
    expect(methodCalls.where((c) => c.method == 'startDnsVpn'), isNotEmpty);

    // 5. Testando provedor Cloudflare Família
    methodCalls.clear();
    adultFilterState = const AdultFilterDto(
      enabled: true,
      useDomainList: true,
      safeSearch: true,
      logAttempts: true,
      allowlist: [],
      dnsProtection: true,
      dnsProvider: 'cloudflare',
      imageAi: false,
      screenAi: false,
      screenMode: 'cover',
      screenSensitivity: 'balanced',
      screenThresholdPorn: 0.50,
      screenThresholdHentai: 0.50,
      screenThresholdSexy: 0.60,
      screenThresholdCombined: 0.70,
      parentalForced: false,
      domainListSize: 1000,
    );

    await service.syncDnsBlockedDomains(force: true);
    final cfCalls = methodCalls.where((c) => c.method == 'setDnsUpstreamServers').toList();
    expect(cfCalls.last.arguments['servers'], equals(['1.1.1.3', '1.0.0.3']));
  });

  test('A-4/B-6: bloqueio de site e grupo usa nome do app/site e mantém navegador sem GLOBAL_ACTION_HOME', () async {
    final l10nEn = lookupAppLocalizations(const Locale('en'));
    setAppLanguageCode('en-US');
    final androidPlatform = AndroidPlatformServices();
    PlatformServices.setTestOverride(androidPlatform);

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, (MethodCall call) async {
      methodCalls.add(call);
      if (call.method == 'getAppLabel') {
        final args = Map<String, dynamic>.from(call.arguments as Map);
        if (args['packageName'] == 'com.google.android.deskclock') return 'Clock';
      }
      if (call.method == 'getPermissionsStatus') return permissionsStatus;
      if (call.method == 'showBlockScreen') return true;
      if (call.method == 'sendNotification') return true;
      if (call.method == 'syncForegroundNotificationTexts') return true;
      return null;
    });

    final service = AndroidEnforcementService(
      platform: androidPlatform,
      localizations: () => tr,
      notificationService: NotificationService()..resetAll(),
      getRulesFn: () async => [
        RuleItemDto(
          entityId: 'focus_session',
          displayName: 'Focus session',
          dailyQuotaSeconds: PlatformInt64Util.from(3600),
          isBlockedCompletely: false,
          mode: 'SELF_CONTROL',
          updatedAtUtc: PlatformInt64Util.from(1750000000),
          targetType: 'GROUP',
          breathSeconds: PlatformInt64Util.from(0),
          pattern: jsonEncode({
            'apps': [
              {'name': 'Clock', 'exec': 'com.google.android.deskclock'},
            ],
            'sites': ['example.com'],
          }),
        ),
      ],
      getTodayAttemptsCountFn: (_) async => 2,
      evaluateForegroundFn: (identity) async {
        if (identity == 'com.google.android.deskclock') {
          return makeDecision(
            identity: identity,
            isBlocked: false,
            matchedEntityId: 'focus_session',
            displayName: 'Focus session',
            remainingSeconds: 1800,
            dailyQuotaSeconds: 3600,
          );
        }
        if (identity == 'example.com') {
          return makeDecision(
            identity: identity,
            isBlocked: true,
            matchedEntityId: 'focus_session',
            displayName: 'Focus session',
            reason: 'forced',
          );
        }
        return makeDecision(identity: identity);
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();

    // A-5: foreground service notification starts in English and updates when locale switches to pt-BR
    var fgSyncs = methodCalls.where((c) => c.method == 'syncForegroundNotificationTexts').toList();
    expect(fgSyncs, isNotEmpty);
    expect((fgSyncs.last.arguments as Map)['title'], l10nEn.servicoNotificacaoTitulo);
    expect((fgSyncs.last.arguments as Map)['body'], l10nEn.servicoNotificacaoCorpo);

    setAppLanguageCode('pt-BR');
    await pumpEventQueue();
    fgSyncs = methodCalls.where((c) => c.method == 'syncForegroundNotificationTexts').toList();
    expect((fgSyncs.last.arguments as Map)['title'], 'Chronos ativo');
    setAppLanguageCode('en-US');
    await pumpEventQueue();

    // A-5: monitoring notification shows app name ("Clock") in session ("Focus session") with per-rule tag
    await service.handleForegroundApp('com.google.android.deskclock');
    final notifCall = methodCalls.lastWhere((c) => c.method == 'sendNotification');
    final notifArgs = Map<String, dynamic>.from(notifCall.arguments as Map);
    expect(notifArgs['body'], l10nEn.oAplicativoP0EstaSendoMonitorado('Clock', 'Focus session'));
    expect(notifArgs['tag'], 'monitor:focus_session');

    // A-4 + B-6: blocked site shows site name ("example.com"), site reason ("This site is fully blocked."),
    // site attempts count ("You tried to open example.com 2× today"), goHome=false, isSite=true
    methodCalls.clear();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://www.example.com/page');
    final blockCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
    final blockArgs = Map<String, dynamic>.from(blockCall.arguments as Map);
    expect(blockArgs['groupName'], 'example.com');
    expect(blockArgs['reason'], contains(l10nEn.motivoSiteForcado));
    expect(blockArgs['reason'], contains(l10nEn.tentativasAbrirHoje('example.com', 2)));
    expect(blockArgs['reason'], isNot(contains('This app is fully blocked')));
    expect(blockArgs['reason'], isNot(contains('Focus session')));
    expect(blockArgs['buttonText'], l10nEn.entendiVoltar);
    expect(blockArgs['goHome'], isFalse);
    expect(blockArgs['isSite'], isTrue);

    await service.stop();
  });

  test('A-12: overlay_dismissed de site bloqueado ativa cooldown de 5s sem reabrir nem contar tentativa', () async {
    final l10nEn = lookupAppLocalizations(const Locale('en'));
    setAppLanguageCode('en-US');

    var attemptCount = 0;
    var nowUtc = DateTime.utc(2026, 11, 27, 12, 0, 0);

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      localizations: () => l10nEn,
      now: () => nowUtc,
      evaluateForegroundFn: (id) async {
        if (id == 'example.com') {
          return const ForegroundDecisionDto(
            identity: 'example.com',
            isBlocked: true,
            isWhitelisted: false,
            matchedEntityId: 'rule_example',
            displayName: 'QA Site',
            reason: 'forced',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 0,
            dailyQuotaSeconds: 0,
            consumedSeconds: 0,
            breathSeconds: 0,
            requiresBreath: false,
            breathGraceUntilUtc: null,
          );
        }
        return ForegroundDecisionDto(
          identity: id,
          isBlocked: false,
          isWhitelisted: true,
          matchedEntityId: null,
          displayName: id,
          reason: 'normal',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 3600,
          dailyQuotaSeconds: 3600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        );
      },
      recordOpenAttemptFn: ({required String entity, required String ruleId, required String kind}) async {
        attemptCount++;
        return true;
      },
      getTodayAttemptsCountFn: (_) async => attemptCount,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://example.com');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));
    expect(attemptCount, 1);

    // Usuário toca "Got it, go back" ou Back -> overlay_dismissed
    systemEventsController.add({'type': 'overlay_dismissed', 'packageName': 'com.android.chrome'});
    await pumpEventQueue();

    // Chrome ainda envia eventos de example.com durante o fechamento/transição (< 5s)
    nowUtc = nowUtc.add(const Duration(seconds: 1));
    await service.handleForegroundSite('https://example.com');
    // Cooldown não deve ter reaberto o showBlockScreen nem incrementado o attemptCount
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));
    expect(attemptCount, 1);

    // Após 5 segundos, uma nova tentativa de abrir o site bloqueado deve ser permitida e contada
    nowUtc = nowUtc.add(const Duration(seconds: 5));
    await service.handleForegroundSite('https://example.com');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(2));
    expect(attemptCount, 2);

    await service.stop();
  });

  test('BLOCK-PAGE: site bloqueado leva a aba para /blocked sem tela do app; tentativa 1x por 10 s', () async {
    navigateBrowserResult = true;
    var attemptCount = 0;
    var nowUtc = DateTime.utc(2026, 11, 30, 12, 0, 0);
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      now: () => nowUtc,
      evaluateForegroundFn: (id) async {
        final blocked = id == 'example.com';
        return ForegroundDecisionDto(
          identity: id,
          isBlocked: blocked,
          isWhitelisted: !blocked,
          matchedEntityId: blocked ? 'rule_example' : null,
          displayName: blocked ? 'QA Site' : id,
          reason: blocked ? 'forced' : 'normal',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: blocked ? 0 : 3600,
          dailyQuotaSeconds: blocked ? 0 : 3600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        );
      },
      recordOpenAttemptFn: ({required String entity, required String ruleId, required String kind}) async {
        attemptCount++;
        return true;
      },
      getTodayAttemptsCountFn: (_) async => attemptCount,
    );
    Iterable<MethodCall> navs() => methodCalls.where((c) => c.method == 'navigateBrowserTo');

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://example.com/x');
    expect(navs(), hasLength(1));
    final args = Map<String, dynamic>.from(navs().first.arguments as Map);
    expect(args['packageName'], 'com.android.chrome');
    expect(args['url'], contains('/blocked?entity=rule_example&site=example.com&url=https%3A%2F%2Fexample.com'));
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);
    expect(attemptCount, 1);

    // Barra ainda no site enquanto a página carrega: não navega de novo.
    nowUtc = nowUtc.add(const Duration(milliseconds: 500));
    await service.handleForegroundSite('https://example.com/x');
    expect(navs(), hasLength(1));

    // Página /blocked aberta; usuário volta ao site em 1 s: navega de novo, sem contar tentativa.
    await service.handleForegroundSite('http://127.0.0.1:${ChronosProfile.apiPort}/blocked?entity=rule_example');
    nowUtc = nowUtc.add(const Duration(seconds: 1));
    await service.handleForegroundSite('https://example.com/x');
    expect(navs(), hasLength(2));
    expect(attemptCount, 1);

    // Foi para outro site e, mais de 10 s depois, voltou a digitar o site: tentativa nova.
    await service.handleForegroundSite('http://127.0.0.1:${ChronosProfile.apiPort}/blocked?entity=rule_example');
    await service.handleForegroundSite('https://wikipedia.org/');
    nowUtc = nowUtc.add(const Duration(seconds: 11));
    await service.handleForegroundSite('https://example.com/x');
    expect(navs(), hasLength(3));
    expect(attemptCount, 2);

    // Ficou 15 s lendo a página e voltou (Voltar passa pelo site): não é tentativa nova.
    // (na página o Android informa null)
    nowUtc = nowUtc.add(const Duration(seconds: 15));
    await service.handleForegroundSite(null);
    nowUtc = nowUtc.add(const Duration(seconds: 1));
    await service.handleForegroundSite('https://example.com/x');
    expect(navs(), hasLength(4));
    expect(attemptCount, 2);
    expect(Map<String, dynamic>.from(navs().last.arguments as Map)['url'], endsWith('&via=nav'));

    // Barra não encontrada: cai na tela de bloqueio.
    navigateBrowserResult = false;
    await service.handleForegroundSite('https://wikipedia.org/');
    nowUtc = nowUtc.add(const Duration(seconds: 11));
    await service.handleForegroundSite('https://example.com/x');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));

    await service.stop();
  });

  test('BP-FOCUS: Android passa reason=focus na URL de /blocked quando bloqueio vem do Pomodoro', () async {
    navigateBrowserResult = true;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async {
        final blocked = id == 'reddit.com';
        return ForegroundDecisionDto(
          identity: id,
          isBlocked: blocked,
          isWhitelisted: !blocked,
          matchedEntityId: blocked ? 'reddit' : null,
          displayName: blocked ? 'Reddit' : id,
          reason: blocked ? 'pomodoro' : 'normal',
          customReason: null,
          secondsUntilUnlock: blocked ? 900 : null,
          remainingSeconds: blocked ? 6600 : 0,
          dailyQuotaSeconds: 6600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        );
      },
      getTodayAttemptsCountFn: (_) async => 0,
      startLocalApiServerWithTokenFn: (_) async => true,
      getPomodoroStateFn: () async => null,
    );

    await service.start();
    methodCalls.clear();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://reddit.com/r/all');

    final navCalls = methodCalls.where((c) => c.method == 'navigateBrowserTo').toList();
    expect(navCalls, hasLength(1));
    final navUrl = Uri.parse(Map<String, dynamic>.from(navCalls.single.arguments as Map)['url'] as String);
    expect(navUrl.path, '/blocked');
    expect(navUrl.queryParameters['reason'], 'focus');
    expect(navUrl.queryParameters['via'], 'nav');

    await service.stop();
  });

  test('FX-A1: Firefox (org.mozilla.firefox) leva site bloqueado para /blocked sem tela do app', () async {
    navigateBrowserResult = true;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async {
        final blocked = id == 'example.com';
        return ForegroundDecisionDto(
          identity: id,
          isBlocked: blocked,
          isWhitelisted: !blocked,
          matchedEntityId: blocked ? 'rule_fx' : null,
          displayName: blocked ? 'FX Site' : id,
          reason: blocked ? 'forced' : 'normal',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: blocked ? 0 : 3600,
          dailyQuotaSeconds: blocked ? 0 : 3600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        );
      },
      recordOpenAttemptFn: ({required String entity, required String ruleId, required String kind}) async => true,
      getTodayAttemptsCountFn: (_) async => 1,
    );

    await service.start();
    await service.handleForegroundApp('org.mozilla.firefox');
    await service.handleForegroundSite('https://example.com/');

    final navs = methodCalls.where((c) => c.method == 'navigateBrowserTo').toList();
    expect(navs, hasLength(1));
    final args = Map<String, dynamic>.from(navs.first.arguments as Map);
    expect(args['packageName'], 'org.mozilla.firefox');
    expect(args['url'], contains('/blocked?entity=rule_fx&site=example.com'));
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    await service.stop();
  });

  group('travar e destravar o aparelho', () {
    test('respiro congela com a tela travada e continua de onde parou', () async {
      var nowUtc = DateTime.utc(2026, 12, 24, 12);
      var completed = 0;
      var started = 0;
      var gaveUp = 0;
      void Function()? breathTick;
      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        now: () => nowUtc,
        breathTimerFactory: (_, onTick) {
          breathTick = onTick;
          return Timer(const Duration(hours: 1), () {});
        },
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: false,
          isWhitelisted: false,
          matchedEntityId: 'r_clock',
          displayName: 'Clock',
          reason: '',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 3600,
          dailyQuotaSeconds: 3600,
          consumedSeconds: 0,
          breathSeconds: 10,
          requiresBreath: completed == 0,
          breathGraceUntilUtc: null,
        ),
        startBreathFn: (_) async => started++,
        completeBreathFn: (_, _) async => completed++,
        giveUpBreathFn: (_, _) async => gaveUp++,
        startLocalApiServerWithTokenFn: (_) async => true,
      );
      addTearDown(service.stop);
      await service.start();
      await service.handleForegroundApp('com.google.android.deskclock');
      nowUtc = nowUtc.add(const Duration(seconds: 4));

      // Trava com 6 s faltando; a CPU dorme e nenhum tick roda na hora.
      screenInUse = false;
      systemEventsController.add({'type': 'screen_locked'});
      await pumpEventQueue();
      nowUtc = nowUtc.add(const Duration(minutes: 5));
      breathTick!();
      await pumpEventQueue();
      await service.tick();
      expect(completed, 0, reason: 'esperar com a tela travada não conclui o respiro');

      screenInUse = true;
      systemEventsController.add({'type': 'screen_unlocked'});
      await pumpEventQueue();
      nowUtc = nowUtc.add(const Duration(seconds: 5));
      breathTick!();
      await pumpEventQueue();
      expect(completed, 0);
      nowUtc = nowUtc.add(const Duration(seconds: 1));
      breathTick!();
      await pumpEventQueue();
      expect(completed, 1);
      expect(started, 1);
      expect(gaveUp, 0);
    });

    test('destravar rebloqueia na hora, sem os 5 s de espera e sem tentativa em dobro', () async {
      var nowUtc = DateTime.utc(2026, 12, 24, 12);
      final attempts = <String>[];
      navigateBrowserResult = false;
      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        now: () => nowUtc,
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: id == 'example.com',
          isWhitelisted: id != 'example.com',
          matchedEntityId: id == 'example.com' ? 'rule_example' : null,
          displayName: id,
          reason: 'forced',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 0,
          dailyQuotaSeconds: 0,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        ),
        recordOpenAttemptFn: ({required String entity, required String ruleId, required String kind}) async {
          attempts.add(entity);
          return true;
        },
        getTodayAttemptsCountFn: (_) async => attempts.length,
        startLocalApiServerWithTokenFn: (_) async => true,
      );
      addTearDown(service.stop);
      await service.start();
      await service.handleForegroundApp('com.android.chrome');
      await service.handleForegroundSite('https://example.com');
      expect(attempts, ['example.com']);

      for (final navigates in [false, true]) {
        systemEventsController.add({'type': 'overlay_dismissed', 'packageName': 'com.android.chrome'});
        systemEventsController.add({'type': 'screen_locked'});
        await pumpEventQueue();
        nowUtc = nowUtc.add(const Duration(seconds: 1));
        navigateBrowserResult = navigates;
        methodCalls.clear();
        systemEventsController.add({'type': 'screen_unlocked'});
        await pumpEventQueue();
        expect(
          methodCalls.where((c) => c.method == (navigates ? 'navigateBrowserTo' : 'showBlockScreen')),
          hasLength(1),
        );
        expect(attempts, ['example.com']);
      }
    });

    test('bloqueio que venceu com o aparelho travado some ao destravar', () async {
      var blocked = true;
      var attempts = 0;
      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: blocked,
          isWhitelisted: false,
          matchedEntityId: 'r_clock',
          displayName: 'Clock',
          reason: 'forced',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 0,
          dailyQuotaSeconds: 0,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        ),
        recordOpenAttemptFn: ({required String entity, required String ruleId, required String kind}) async {
          attempts++;
          return true;
        },
        getTodayAttemptsCountFn: (_) async => attempts,
        startLocalApiServerWithTokenFn: (_) async => true,
      );
      addTearDown(service.stop);
      await service.start();
      await service.handleForegroundApp('com.google.android.deskclock');
      systemEventsController.add({'type': 'screen_locked'});
      systemEventsController.add({'type': 'screen_unlocked'});
      await pumpEventQueue();
      expect(attempts, 1, reason: 'travar e destravar não é tentativa nova');
      blocked = false;
      methodCalls.clear();
      systemEventsController.add({'type': 'screen_unlocked'});
      await pumpEventQueue();
      expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));
    });
  });

  test('B-2: overlay_dismissed cancela respiro imediatamente e grace externa limpa respiro pendente', () async {
    var breathRequired = true;
    var gaveUpCalls = 0;

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async {
        if (id == 'com.google.android.deskclock') {
          return ForegroundDecisionDto(
            identity: id,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'r_clock',
            displayName: 'Clock',
            reason: '',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 3600,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 5,
            requiresBreath: breathRequired,
            breathGraceUntilUtc: null,
          );
        }
        return makeDecision(identity: id);
      },
      completeBreathFn: (_, _) async => breathRequired = false,
      giveUpBreathFn: (_, _) async => gaveUpCalls++,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.google.android.deskclock');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));

    // User taps Give up on the overlay -> immediate gave_up via overlay_dismissed event
    systemEventsController.add({'type': 'overlay_dismissed', 'packageName': 'com.google.android.deskclock'});
    await pumpEventQueue();
    expect(gaveUpCalls, 1);

    // Re-open Clock -> breath starts again; if breathRequired flips false externally (grace active),
    // switching to launcher must NOT emit a spurious gave_up.
    await service.handleForegroundApp('com.google.android.deskclock');
    breathRequired = false;
    await service.tick();
    await service.handleForegroundApp('com.google.android.apps.nexuslauncher');
    expect(gaveUpCalls, 1);

    await service.stop();
  });

  test('B-4: durante Pomodoro em foco, app com regra exibe tela de bloqueio com motivo Pomodoro', () async {
    final l10nEn = lookupAppLocalizations(const Locale('en'));
    setAppLanguageCode('en-US');

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      localizations: () => l10nEn,
      evaluateForegroundFn: (id) async {
        if (id == 'com.google.android.deskclock') {
          return const ForegroundDecisionDto(
            identity: 'com.google.android.deskclock',
            isBlocked: true,
            isWhitelisted: false,
            matchedEntityId: 'r_clock',
            displayName: 'Focus session',
            reason: 'pomodoro',
            customReason: null,
            secondsUntilUnlock: 840,
            remainingSeconds: 0,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 5,
            requiresBreath: false,
            breathGraceUntilUtc: null,
          );
        }
        return makeDecision(identity: id);
      },
      getTodayAttemptsCountFn: (_) async => 1,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    methodCalls.clear();

    await service.handleForegroundApp('com.google.android.deskclock');
    final blockCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
    final args = Map<String, dynamic>.from(blockCall.arguments as Map);
    expect(args['goHome'], isTrue);
    expect(args['isSite'], isFalse);
    expect(args['reason'], contains(l10nEn.motivoPomodoro));
    expect(args['timeUntilUnlock'], l10nEn.liberaEm('14min'));

    await service.stop();
  });

  test('A-3: sincroniza config, mostra ícone + tempo restante da regra em foco, avisa limiar Q1 e esconde fora da regra', () async {
    var remainingApp = 1800;
    var remainingSite = 450;
    var emitReminder = false;

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      getDesktopPillEnabledFn: () async => true,
      getUiStyleFn: () async => 'aurora',
      getThemeModeFn: () async => 'light',
      getFocusFiltersFn: () async => const FocusFiltersDto(
        blockShorts: false,
        grayscaleMode: false,
        educationalOnly: false,
        blockFeed: false,
        blockComments: false,
        blockNotifications: false,
        ytBlockShorts: true,
        ytBlockPlayables: true,
        ytEducationalMode: false,
        ytBlockSidebar: false,
        ytBlockComments: false,
        ytShowOnlyEnabled: false,
        ytShowOnlyTypes: [],
        igBlockReels: true,
        igBlockFeed: false,
        igBlockComments: false,
        ttBlockFeed: true,
        rdBlockFeed: false,
        rdBlockComments: false,
        rdBlockNsfw: false,
        twBlockFeed: false,
        twBlockTrends: false,
        twBlockSensitive: false,
        liBlockFeed: false,
        globalGrayscale: false,
        globalBlockNotifications: false,
        hudAlpha: 0.85,
        hudHideToEye: true,
        hudScale: 1.2,
        launcherFilterEnabled: false,
        launcherBlockedTags: [],
        launcherBlockedNames: [],
      ),
      getRulesFn: () async => const [
        RuleItemDto(
          entityId: 'grp_social',
          displayName: 'Redes',
          dailyQuotaSeconds: 1800,
          isBlockedCompletely: false,
          mode: 'quota',
          updatedAtUtc: 1700000000,
          targetType: 'GROUP',
          pattern: '{"apps":[{"exec":"com.instagram.android","name":"Instagram"}],"sites":["youtube.com"]}',
          icon: 'camera',
          breathSeconds: 0,
        ),
        RuleItemDto(
          entityId: 'site_yt',
          displayName: 'YouTube',
          dailyQuotaSeconds: 900,
          isBlockedCompletely: false,
          mode: 'quota',
          updatedAtUtc: 1700000000,
          targetType: 'SITE',
          pattern: 'youtube.com',
          icon: 'youtubeLogo',
          breathSeconds: 0,
        ),
      ],
      evaluateForegroundFn: (id) async {
        if (id == 'com.instagram.android') {
          return ForegroundDecisionDto(
            identity: id,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'grp_social',
            displayName: 'Redes',
            reason: '',
            remainingSeconds: remainingApp,
            dailyQuotaSeconds: 1800,
            consumedSeconds: 1800 - remainingApp,
            breathSeconds: 0,
            requiresBreath: false,
          );
        }
        if (id == 'youtube.com') {
          return ForegroundDecisionDto(
            identity: id,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'site_yt',
            displayName: 'YouTube',
            reason: '',
            remainingSeconds: remainingSite,
            dailyQuotaSeconds: 900,
            consumedSeconds: 900 - remainingSite,
            breathSeconds: 0,
            requiresBreath: false,
          );
        }
        return makeDecision(identity: id);
      },
      evaluateQuotaRemindersFn: ({
        required entityId,
        required displayName,
        required dailyQuotaSeconds,
        required consumedSeconds,
        required remainingSeconds,
      }) async {
        if (!emitReminder) return const [];
        emitReminder = false;
        return [
          QuotaReminderEventDto(
            seq: 11,
            entityId: entityId,
            displayName: displayName,
            thresholdKey: 'pct:80',
            kind: 'percent',
            value: 80,
            level: 'warning',
            remainingSeconds: remainingSeconds,
            consumedSeconds: consumedSeconds,
            dailyQuotaSeconds: dailyQuotaSeconds,
            atMs: 1750000000000,
          ),
        ];
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    final syncCall = methodCalls.lastWhere((c) => c.method == 'syncPillConfig');
    final syncArgs = Map<String, dynamic>.from(syncCall.arguments as Map);
    expect(syncArgs['enabled'], isTrue);
    expect(syncArgs['alpha'], 0.85);
    expect(syncArgs['scale'], 1.2);
    expect(syncArgs['hideToEye'], isTrue);
    expect(syncArgs['uiStyle'], 'aurora');
    expect(syncArgs['themeMode'], 'light');

    // Open Instagram (rule grp_social with camera icon, 1800s)
    methodCalls.clear();
    await service.handleForegroundApp('com.instagram.android');
    final appPill = Map<String, dynamic>.from(
      methodCalls.lastWhere((c) => c.method == 'updatePillState').arguments as Map,
    );
    expect(appPill['active'], isTrue);
    expect(appPill['activityKey'], 'app:com.instagram.android');
    expect(appPill['iconName'], 'camera');
    expect(appPill['targetType'], 'GROUP');
    expect(appPill['remainingSeconds'], 1800);

    // Tick decrements remaining time and fires Q1 threshold notice
    remainingApp = 1799;
    emitReminder = true;
    await service.tick();
    await pumpEventQueue();
    final tickedPill = Map<String, dynamic>.from(
      methodCalls.lastWhere((c) => c.method == 'updatePillState').arguments as Map,
    );
    expect(tickedPill['remainingSeconds'], 1799);
    final noticeCall = methodCalls.lastWhere((c) => c.method == 'showPillQuotaNotice');
    final noticeArgs = Map<String, dynamic>.from(noticeCall.arguments as Map);
    expect(noticeArgs['displayName'], 'Redes');
    expect(noticeArgs['kind'], 'percent');
    expect(noticeArgs['value'], 80);
    expect(noticeArgs['level'], 'warning');

    // Switch to Chrome on youtube.com -> shows site rule
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://www.youtube.com/watch?v=123');
    final sitePill = Map<String, dynamic>.from(
      methodCalls.lastWhere((c) => c.method == 'updatePillState').arguments as Map,
    );
    expect(sitePill['activityKey'], 'site:youtube.com');
    expect(sitePill['iconName'], 'youtubeLogo');
    expect(sitePill['remainingSeconds'], 450);

    // Switch back to Chronos -> hides pill overlay
    methodCalls.clear();
    await service.handleForegroundApp(AndroidEnforcementService.chronosPackageName);
    expect(methodCalls.where((c) => c.method == 'hidePillOverlay'), isNotEmpty);

    await service.stop();
  });

  test('FILTER-GUARD blocks native app & unsupported browser with 0 attempts and releases on next tick', () async {
    var guardEnabled = true;
    var recordedAttempts = 0;
    navigateBrowserResult = true;

    final clock = DateTime(2026, 12, 2, 12, 0, 0);
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (id) async => ForegroundDecisionDto(
        identity: id,
        isBlocked: false,
        isWhitelisted: false,
        matchedEntityId: null,
        displayName: null,
        reason: 'allowed',
        customReason: null,
        secondsUntilUnlock: null,
        remainingSeconds: 0,
        dailyQuotaSeconds: 0,
        consumedSeconds: 0,
        breathSeconds: 0,
        requiresBreath: false,
        breathGraceUntilUtc: null,
      ),
      recordUsageIntervalFn: (_, _, _) async => true,
      getDnsBlockedDomainsFn: () async => const [],
      hasSiteRulesFn: () async => false,
      getRulesFn: () async => const [],
      getPomodoroStateFn: () async => null,
      getGrayscaleConfigFn: () async => null,
      getFocusFiltersFn: () async => null,
      getDesktopPillEnabledFn: () async => false,
      getUiStyleFn: () async => 'minimalSlate',
      getThemeModeFn: () async => 'dark',
      recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async {
        recordedAttempts++;
        return true;
      },
      getTodayAttemptsCountFn: (_) async => 0,
      completeBreathFn: (_, _) async {},
      giveUpBreathFn: (_, _) async {},
      evaluateQuotaRemindersFn: ({
        required entityId,
        required displayName,
        required int dailyQuotaSeconds,
        required int consumedSeconds,
        required int remainingSeconds,
      }) async =>
          const [],
      startLocalApiServerFn: () async => true,
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      getOnboardingStateFn: () async => const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PERSONAL',
        deviceRole: 'STANDALONE',
        deviceId: 'd1',
        pairingCode: '',
        isPaired: false,
        pairingPayloadQr: '',
      ),
      syncTrustedClockFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      notifyTimeChangedFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      recordTamperEventFn: ({required kind, required detail, required applyPenaltyIfConfigured}) async =>
          true,
      applyTamperPenaltyFn: () async => false,
      isBrowserExtensionConnectedFn: (browser) => browser == 'firefox',
      getActiveFilterGuardServicesFn: () => guardEnabled ? const ['youtube'] : const [],
      evaluateFilterGuardFn: ({
        required packageName,
        browserFamily,
        siteHost,
        browserExtensionConnected,
      }) async {
        if (!guardEnabled) {
          return const FilterGuardDecisionDto(
            action: 'allow',
            serviceId: '',
            serviceName: '',
            host: '',
            reason: '',
            blockedUrl: '',
          );
        }
        if (packageName == 'com.google.android.youtube') {
          return const FilterGuardDecisionDto(
            action: 'block_native_app',
            serviceId: 'youtube',
            serviceName: 'YouTube',
            host: '',
            reason: 'filter_unsupported',
            blockedUrl: '',
          );
        }
        if ((siteHost ?? '').contains('youtube.com') &&
            !(browserFamily == 'firefox' && browserExtensionConnected == true)) {
          return const FilterGuardDecisionDto(
            action: 'block_browser_site',
            serviceId: 'youtube',
            serviceName: 'YouTube',
            host: 'youtube.com',
            reason: 'filter_unsupported',
            blockedUrl: 'http://127.0.0.1:4545/blocked?entity=filter_guard&reason=filter_unsupported',
          );
        }
        return const FilterGuardDecisionDto(
          action: 'allow',
          serviceId: '',
          serviceName: '',
          host: '',
          reason: '',
          blockedUrl: '',
        );
      },
      now: () => clock,
      tickInterval: const Duration(hours: 1),
    );

    await service.start();
    expect(methodCalls.where((c) => c.method == 'syncFilterGuardState'), isNotEmpty);

    // 1. Native app blocked without attempt recorded and carries actionServiceId
    methodCalls.clear();
    await service.handleForegroundApp('com.google.android.youtube');
    final showCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
    final showArgs = Map<String, dynamic>.from(showCall.arguments as Map);
    expect(showArgs['actionServiceId'], 'youtube');
    expect(showArgs['groupName'], 'YouTube');
    expect(recordedAttempts, 0);

    // 2. Filter disabled -> next tick immediately hides block screen
    guardEnabled = false;
    methodCalls.clear();
    await service.tick();
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), isNotEmpty);

    // 3. Re-enable filter: Chrome without extension -> navigates to /blocked without attempt
    guardEnabled = true;
    methodCalls.clear();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://www.youtube.com/shorts/abc');
    final navCall = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
    final navArgs = Map<String, dynamic>.from(navCall.arguments as Map);
    expect(navArgs['url'], contains('entity=filter_guard'));
    expect(navArgs['url'], contains('reason=filter_unsupported'));
    expect(recordedAttempts, 0);

    // 4. Firefox Android WITH connected extension -> allowed (no block/nav)
    methodCalls.clear();
    await service.handleForegroundApp('org.mozilla.firefox');
    await service.handleForegroundSite('https://www.youtube.com/watch?v=123');
    expect(methodCalls.where((c) => c.method == 'navigateBrowserTo'), isEmpty);
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    await service.stop();
  });

  test('FILTER-GUARD accepts Rust block_native/redirect_browser actions and syncs extension state', () async {
    bool firefoxConnected = false;
    navigateBrowserResult = true;
    final clock = DateTime(2026, 12, 2, 12, 0, 0);

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (id) async => ForegroundDecisionDto(
        identity: id,
        isBlocked: false,
        isWhitelisted: false,
        matchedEntityId: null,
        displayName: null,
        reason: 'allowed',
        customReason: null,
        secondsUntilUnlock: null,
        remainingSeconds: 0,
        dailyQuotaSeconds: 0,
        consumedSeconds: 0,
        breathSeconds: 0,
        requiresBreath: false,
        breathGraceUntilUtc: null,
      ),
      recordUsageIntervalFn: (_, _, _) async => true,
      getDnsBlockedDomainsFn: () async => const [],
      hasSiteRulesFn: () async => false,
      getRulesFn: () async => const [],
      getPomodoroStateFn: () async => null,
      getGrayscaleConfigFn: () async => null,
      getFocusFiltersFn: () async => null,
      getDesktopPillEnabledFn: () async => false,
      getUiStyleFn: () async => 'minimalSlate',
      getThemeModeFn: () async => 'dark',
      recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async => true,
      getTodayAttemptsCountFn: (_) async => 0,
      completeBreathFn: (_, _) async {},
      giveUpBreathFn: (_, _) async {},
      evaluateQuotaRemindersFn: ({
        required entityId,
        required displayName,
        required dailyQuotaSeconds,
        required int consumedSeconds,
        required int remainingSeconds,
      }) async =>
          const [],
      startLocalApiServerFn: () async => true,
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      getOnboardingStateFn: () async => const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PERSONAL',
        deviceRole: 'STANDALONE',
        deviceId: 'd1',
        pairingCode: '',
        isPaired: false,
        pairingPayloadQr: '',
      ),
      syncTrustedClockFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      notifyTimeChangedFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      recordTamperEventFn: ({required kind, required detail, required applyPenaltyIfConfigured}) async =>
          true,
      applyTamperPenaltyFn: () async => false,
      isBrowserExtensionConnectedFn: (browser) => browser == 'firefox' && firefoxConnected,
      getActiveFilterGuardServicesFn: () => const ['youtube'],
      evaluateFilterGuardFn: ({
        required packageName,
        browserFamily,
        siteHost,
        browserExtensionConnected,
      }) async {
        if (packageName == 'com.google.android.youtube') {
          return const FilterGuardDecisionDto(
            action: 'block_native',
            serviceId: 'youtube',
            serviceName: 'YouTube',
            host: 'youtube.com',
            reason: 'filter_unsupported',
            blockedUrl: '',
          );
        }
        if ((siteHost ?? '').contains('youtube.com') &&
            !(browserFamily == 'firefox' && browserExtensionConnected == true)) {
          return const FilterGuardDecisionDto(
            action: 'redirect_browser',
            serviceId: 'youtube',
            serviceName: 'YouTube',
            host: 'm.youtube.com',
            reason: 'filter_unsupported',
            blockedUrl: 'http://127.0.0.1:4545/blocked?entity=filter_guard&service=youtube&reason=filter_unsupported',
          );
        }
        return const FilterGuardDecisionDto(
          action: 'allow',
          serviceId: '',
          serviceName: '',
          host: '',
          reason: '',
          blockedUrl: '',
        );
      },
      now: () => clock,
      tickInterval: const Duration(hours: 1),
    );

    await service.start();
    final initialSync = methodCalls.lastWhere((c) => c.method == 'syncFilterGuardState');
    final initialSyncArgs = Map<String, dynamic>.from(initialSync.arguments as Map);
    expect(initialSyncArgs['connectedExtensionBrowsers'], isEmpty);
    expect(initialSyncArgs['apiPort'], isA<int>());

    // Rust 'block_native' blocks native YouTube app
    methodCalls.clear();
    await service.handleForegroundApp('com.google.android.youtube');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isNotEmpty);

    // Rust 'redirect_browser' navigates Chrome on m.youtube.com to /blocked
    methodCalls.clear();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('m.youtube.com');
    final navCall = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
    final navArgs = Map<String, dynamic>.from(navCall.arguments as Map);
    expect(navArgs['url'], contains('entity=filter_guard'));
    expect(navArgs['url'], contains('reason=filter_unsupported'));

    // When Firefox extension connects, next tick syncs connectedExtensionBrowsers=['firefox']
    firefoxConnected = true;
    methodCalls.clear();
    await service.tick();
    final updatedSync = methodCalls.lastWhere((c) => c.method == 'syncFilterGuardState');
    final updatedSyncArgs = Map<String, dynamic>.from(updatedSync.arguments as Map);
    expect(updatedSyncArgs['connectedExtensionBrowsers'], ['firefox']);

    await service.stop();
  });

  test('FG-8: failed navigation does not retry in loop or flicker/hide overlay across 15s ticks', () async {
    navigateBrowserResult = false;
    var clock = DateTime(2026, 12, 2, 12, 0, 0);

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      recordUsageIntervalFn: (_, _, _) async => true,
      getDnsBlockedDomainsFn: () async => const [],
      hasSiteRulesFn: () async => false,
      getRulesFn: () async => const [],
      getPomodoroStateFn: () async => null,
      getGrayscaleConfigFn: () async => null,
      getFocusFiltersFn: () async => null,
      getDesktopPillEnabledFn: () async => false,
      getUiStyleFn: () async => 'minimalSlate',
      getThemeModeFn: () async => 'dark',
      recordOpenAttemptFn: ({required entity, required ruleId, required kind}) async => true,
      getTodayAttemptsCountFn: (_) async => 0,
      completeBreathFn: (_, _) async {},
      giveUpBreathFn: (_, _) async {},
      evaluateQuotaRemindersFn: ({
        required entityId,
        required displayName,
        required dailyQuotaSeconds,
        required int consumedSeconds,
        required int remainingSeconds,
      }) async =>
          const [],
      startLocalApiServerFn: () async => true,
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: false,
        mode: 'OFF',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      getOnboardingStateFn: () async => const OnboardingStateDto(
        isOnboarded: true,
        appMode: 'PERSONAL',
        deviceRole: 'STANDALONE',
        deviceId: 'd1',
        pairingCode: '',
        isPaired: false,
        pairingPayloadQr: '',
      ),
      syncTrustedClockFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      notifyTimeChangedFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async =>
          const AndroidClockSyncResult(
            trustedNowUtc: 0,
            offsetSeconds: 0,
            clockTamperDetected: false,
          ),
      recordTamperEventFn: ({required kind, required detail, required applyPenaltyIfConfigured}) async =>
          true,
      applyTamperPenaltyFn: () async => false,
      isBrowserExtensionConnectedFn: (_) => false,
      getActiveFilterGuardServicesFn: () => const ['youtube'],
      evaluateFilterGuardFn: ({
        required packageName,
        browserFamily,
        siteHost,
        browserExtensionConnected,
      }) async {
        if ((siteHost ?? '').contains('youtube.com')) {
          return const FilterGuardDecisionDto(
            action: 'redirect_browser',
            serviceId: 'youtube',
            serviceName: 'YouTube',
            host: 'm.youtube.com',
            reason: 'filter_unsupported',
            blockedUrl: 'http://127.0.0.1:5545/blocked?entity=filter_guard&service=youtube&reason=filter_unsupported',
          );
        }
        return const FilterGuardDecisionDto(
          action: 'allow',
          serviceId: '',
          serviceName: '',
          host: '',
          reason: '',
          blockedUrl: '',
        );
      },
      now: () => clock,
      tickInterval: const Duration(hours: 1),
    );

    await service.start();
    methodCalls.clear();

    // 1. First failure on Firefox m.youtube.com -> 1 nav attempt, 1 showBlockScreen, 0 hideBlockScreen
    await service.handleForegroundApp('org.mozilla.firefox');
    await service.handleForegroundSite('m.youtube.com');
    expect(methodCalls.where((c) => c.method == 'navigateBrowserTo'), hasLength(1));
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), isEmpty);

    // 2. 15 consecutive 1-second ticks while staying on m.youtube.com -> NO retry loop, NO hide, NO re-show
    for (var i = 0; i < 15; i++) {
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
    }
    expect(methodCalls.where((c) => c.method == 'navigateBrowserTo'), hasLength(1));
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), isEmpty);

    // 3. Switching to another host hides overlay and resets failed nav state
    await service.handleForegroundSite('https://wikipedia.org/');
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));

    // 4. Returning to m.youtube.com gets 1 fresh attempt; when nav succeeds, no showBlockScreen
    navigateBrowserResult = true;
    await service.handleForegroundSite('m.youtube.com');
    expect(methodCalls.where((c) => c.method == 'navigateBrowserTo'), hasLength(2));
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));

    await service.stop();
  });

  test('ADULT-1b: syncDnsBlockedDomains envia caminho da lista só quando ativo + useDomainList e reenvia apenas se caminho ou mtime mudarem', () async {
    final tempDir = await Directory.systemTemp.createTemp('chronos_adult1b_dart_');
    addTearDown(() async {
      if (await tempDir.exists()) {
        await tempDir.delete(recursive: true);
      }
    });

    final listFile = File('${tempDir.path}/adult_domains.txt');
    await listFile.writeAsString('0.0.0.0 some-adult-site.example\n');
    await listFile.setLastModified(DateTime.utc(2026, 12, 1, 10, 0, 0));

    AdultFilterDto makeAf({required bool enabled, required bool useDomainList}) =>
        AdultFilterDto(
          enabled: enabled,
          useDomainList: useDomainList,
          safeSearch: true,
          logAttempts: false,
          allowlist: const [],
          dnsProtection: false,
          dnsProvider: 'adguard',
          imageAi: false,
          screenAi: false,
          screenMode: 'cover',
          screenSensitivity: 'balanced',
          screenThresholdPorn: 0.50,
          screenThresholdHentai: 0.50,
          screenThresholdSexy: 0.60,
          screenThresholdCombined: 0.70,
          parentalForced: false,
          domainListSize: 76000,
        );

    var adultFilterState = makeAf(enabled: true, useDomainList: true);
    String? currentPath = listFile.path;

    final service = AndroidEnforcementService(
      getDnsBlockedDomainsFn: () async => const [],
      getAdultFilterFn: () => adultFilterState,
      getAdultDomainListPathFn: () => currentPath,
      hasSiteRulesFn: () async => false,
    );

    // 1. Ativo + useDomainList -> envia caminho
    await service.syncDnsBlockedDomains();
    var pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, hasLength(1));
    expect(pathCalls.single.arguments, {'path': listFile.path});

    // 2. Mesmo caminho e mesma data de modificação -> NÃO reenvia
    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, isEmpty);

    // 3. Atualização semanal (Rust reescreve o arquivo com novo mtime) -> reenvia sem reiniciar
    await listFile.writeAsString('0.0.0.0 some-adult-site.example\n0.0.0.0 new-weekly.example\n');
    await listFile.setLastModified(DateTime.utc(2026, 12, 8, 10, 0, 0));
    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, hasLength(1));
    expect(pathCalls.single.arguments, {'path': listFile.path});

    // 4. useDomainList desligado -> envia null (e não reenvia se já está null)
    adultFilterState = makeAf(enabled: true, useDomainList: false);
    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, hasLength(1));
    expect(pathCalls.single.arguments, {'path': null});

    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    expect(methodCalls.where((c) => c.method == 'setDnsAdultListPath'), isEmpty);

    // 5. Liga de volta -> envia caminho; depois filtro desligado -> envia null
    adultFilterState = makeAf(enabled: true, useDomainList: true);
    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, hasLength(1));
    expect(pathCalls.single.arguments, {'path': listFile.path});

    adultFilterState = makeAf(enabled: false, useDomainList: true);
    methodCalls.clear();
    await service.syncDnsBlockedDomains();
    pathCalls = methodCalls.where((c) => c.method == 'setDnsAdultListPath').toList();
    expect(pathCalls, hasLength(1));
    expect(pathCalls.single.arguments, {'path': null});
  });

  test('ADULT-1b: setDnsAdultListPath é no-op sem exceção fora do Android', () async {
    expect(await LinuxPlatformServices().setDnsAdultListPath('/tmp/adult_domains.txt'), isFalse);
    expect(await LinuxPlatformServices().setDnsAdultListPath(null), isFalse);
    expect(await WindowsPlatformServices().setDnsAdultListPath(r'C:\adult_domains.txt'), isFalse);
    expect(await WindowsPlatformServices().setDnsAdultListPath(null), isFalse);
    expect(await UnsupportedPlatformServices('macos').setDnsAdultListPath('/tmp/a.txt'), isFalse);
    expect(await UnsupportedPlatformServices('macos').setDnsAdultListPath(null), isFalse);
  });

  test('BREATH-A1 (1): sem eventos, respiro de 10s atualiza contagem, conclui e esconde a tela', () async {
    var nowUtc = DateTime.utc(2026, 12, 4, 12, 0, 0);
    var completeCalls = 0;
    var breathRequired = true;
    final timers = <_FakeBreathTimer>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      now: () => nowUtc,
      breathTimerFactory: (interval, onTick) {
        final t = _FakeBreathTimer(interval, onTick);
        timers.add(t);
        return t;
      },
      evaluateForegroundFn: (id) async {
        if (id == 'gnu.org') {
          return ForegroundDecisionDto(
            identity: id,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'r_gnu',
            displayName: 'Respiro QA',
            reason: '',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 3600,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 10,
            requiresBreath: breathRequired,
            breathGraceUntilUtc: null,
          );
        }
        return makeDecision(identity: id);
      },
      completeBreathFn: (_, _) async {
        completeCalls++;
        breathRequired = false;
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://gnu.org/');
    expect(timers, hasLength(1));
    expect(timers.single.isActive, isTrue);
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), hasLength(1));

    // Sem nenhum evento de app/site depois: 9 ticks de 1s atualizam timeUntilUnlock
    for (var s = 1; s <= 9; s++) {
      nowUtc = nowUtc.add(const Duration(seconds: 1));
      timers.single.fire();
      await pumpEventQueue();
      final lastShow = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
      final args = Map<String, dynamic>.from(lastShow.arguments as Map);
      expect(args['timeUntilUnlock'], contains('${10 - s}'));
      expect(completeCalls, 0);
    }

    // 10º segundo: conclui e esconde a tela, cancelando o temporizador
    nowUtc = nowUtc.add(const Duration(seconds: 1));
    timers.single.fire();
    await pumpEventQueue();

    expect(completeCalls, 1);
    expect(timers.single.isActive, isFalse);
    expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));

    await service.stop();
  });

  test('BREATH-A1 (2): desistir no meio cancela temporizador e nada conclui depois', () async {
    var nowUtc = DateTime.utc(2026, 12, 4, 12, 0, 0);
    var completeCalls = 0;
    var gaveUpCalls = 0;
    final timers = <_FakeBreathTimer>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      now: () => nowUtc,
      breathTimerFactory: (interval, onTick) {
        final t = _FakeBreathTimer(interval, onTick);
        timers.add(t);
        return t;
      },
      evaluateForegroundFn: (id) async {
        if (id == 'gnu.org') {
          return const ForegroundDecisionDto(
            identity: 'gnu.org',
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'r_gnu',
            displayName: 'Respiro QA',
            reason: '',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 3600,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 10,
            requiresBreath: true,
            breathGraceUntilUtc: null,
          );
        }
        return makeDecision(identity: id);
      },
      completeBreathFn: (_, _) async => completeCalls++,
      giveUpBreathFn: (_, _) async => gaveUpCalls++,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://gnu.org/');
    expect(timers, hasLength(1));
    expect(timers.single.isActive, isTrue);

    nowUtc = nowUtc.add(const Duration(seconds: 3));
    timers.single.fire();
    await pumpEventQueue();

    systemEventsController.add({'type': 'overlay_dismissed', 'packageName': 'com.android.chrome'});
    await pumpEventQueue();

    expect(gaveUpCalls, 1);
    expect(timers.single.isActive, isFalse);

    nowUtc = nowUtc.add(const Duration(seconds: 10));
    timers.single.fire();
    await pumpEventQueue();
    expect(completeCalls, 0);

    await service.stop();
  });

  test('BREATH-A1 (3): trocar de app no meio cancela respiro e temporizador sem tick perdido', () async {
    var nowUtc = DateTime.utc(2026, 12, 4, 12, 0, 0);
    var completeCalls = 0;
    var gaveUpCalls = 0;
    final timers = <_FakeBreathTimer>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      now: () => nowUtc,
      breathTimerFactory: (interval, onTick) {
        final t = _FakeBreathTimer(interval, onTick);
        timers.add(t);
        return t;
      },
      evaluateForegroundFn: (id) async {
        if (id == 'gnu.org') {
          return const ForegroundDecisionDto(
            identity: 'gnu.org',
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'r_gnu',
            displayName: 'Respiro QA',
            reason: '',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 3600,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 10,
            requiresBreath: true,
            breathGraceUntilUtc: null,
          );
        }
        return makeDecision(identity: id);
      },
      completeBreathFn: (_, _) async => completeCalls++,
      giveUpBreathFn: (_, _) async => gaveUpCalls++,
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://gnu.org/');
    expect(timers, hasLength(1));
    expect(timers.single.isActive, isTrue);

    nowUtc = nowUtc.add(const Duration(seconds: 4));
    timers.single.fire();
    await pumpEventQueue();

    await service.handleForegroundApp('com.google.android.apps.nexuslauncher');
    expect(gaveUpCalls, 1);
    expect(timers.single.isActive, isFalse);

    nowUtc = nowUtc.add(const Duration(seconds: 10));
    timers.single.fire();
    await pumpEventQueue();
    expect(completeCalls, 0);

    await service.stop();
  });

  test('BREATH-A1 (4): após respiro concluído, mesma regra não pergunta de novo por 10 min', () async {
    var nowUtc = DateTime.utc(2026, 12, 4, 12, 0, 0);
    DateTime? graceUntilUtc;
    var completeCalls = 0;
    final timers = <_FakeBreathTimer>[];

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      now: () => nowUtc,
      breathTimerFactory: (interval, onTick) {
        final t = _FakeBreathTimer(interval, onTick);
        timers.add(t);
        return t;
      },
      evaluateForegroundFn: (id) async {
        if (id == 'gnu.org') {
          final inGrace = graceUntilUtc != null && nowUtc.isBefore(graceUntilUtc!);
          return ForegroundDecisionDto(
            identity: id,
            isBlocked: false,
            isWhitelisted: false,
            matchedEntityId: 'r_gnu',
            displayName: 'Respiro QA',
            reason: '',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 3600,
            dailyQuotaSeconds: 3600,
            consumedSeconds: 0,
            breathSeconds: 10,
            requiresBreath: !inGrace,
            breathGraceUntilUtc:
                graceUntilUtc == null ? null : PlatformInt64Util.from(graceUntilUtc!.millisecondsSinceEpoch ~/ 1000),
          );
        }
        return makeDecision(identity: id);
      },
      completeBreathFn: (_, _) async {
        completeCalls++;
        graceUntilUtc = nowUtc.add(const Duration(minutes: 10));
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );

    await service.start();
    await service.handleForegroundApp('com.android.chrome');
    await service.handleForegroundSite('https://gnu.org/');
    expect(timers, hasLength(1));

    nowUtc = nowUtc.add(const Duration(seconds: 10));
    timers.single.fire();
    await pumpEventQueue();
    expect(completeCalls, 1);

    methodCalls.clear();
    nowUtc = nowUtc.add(const Duration(minutes: 9));
    await service.handleForegroundSite('https://gnu.org/software/');
    await service.tick();

    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);
    expect(timers, hasLength(1));

    await service.stop();
  });

  test(
    'BREATH-A1 r2: eventos repetidos do mesmo site (gnu.org, www.gnu.org) e alternância Chrome <-> site não reiniciam respiro',
    () async {
      var nowUtc = DateTime.utc(2026, 12, 4, 12, 0, 0);
      var startBreathCalls = 0;
      var completeCalls = 0;
      var breathRequired = true;
      final timers = <_FakeBreathTimer>[];

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        now: () => nowUtc,
        breathTimerFactory: (interval, onTick) {
          final t = _FakeBreathTimer(interval, onTick);
          timers.add(t);
          return t;
        },
        evaluateForegroundFn: (id) async {
          if (id == 'gnu.org' || id == 'www.gnu.org') {
            return ForegroundDecisionDto(
              identity: id,
              isBlocked: false,
              isWhitelisted: false,
              matchedEntityId: 'r_gnu',
              displayName: 'Respiro QA',
              reason: '',
              customReason: null,
              secondsUntilUnlock: null,
              remainingSeconds: 3600,
              dailyQuotaSeconds: 3600,
              consumedSeconds: 0,
              breathSeconds: 10,
              requiresBreath: breathRequired,
              breathGraceUntilUtc: null,
            );
          }
          return makeDecision(identity: id);
        },
        startBreathFn: (_) async {
          startBreathCalls++;
        },
        completeBreathFn: (_, _) async {
          completeCalls++;
          breathRequired = false;
        },
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      await service.start();
      await service.handleForegroundApp('com.android.chrome');
      await service.handleForegroundSite('https://gnu.org/');
      expect(startBreathCalls, 1);
      expect(timers, hasLength(1));

      nowUtc = nowUtc.add(const Duration(seconds: 3));
      await service.handleForegroundSite('https://www.gnu.org/philosophy/');
      await service.handleForegroundApp('com.android.chrome');
      await service.handleForegroundSite('https://gnu.org/software/');
      await service.handleForegroundApp('com.android.chrome');

      nowUtc = nowUtc.add(const Duration(seconds: 7));
      timers.last.fire();
      await pumpEventQueue();

      expect(startBreathCalls, 1);
      expect(timers, hasLength(1));
      expect(completeCalls, 1);
      expect(methodCalls.where((c) => c.method == 'hideBlockScreen'), hasLength(1));

      await service.stop();
    },
  );

  test(
    'FG-A2 (a+b): filtro Shorts ligado no Chrome redireciona m.youtube.com para /blocked (filter_unsupported) sem regra e com regra de cota sobrando',
    () async {
      navigateBrowserResult = true;
      var withQuotaRule = false;
      var clock = DateTime(2026, 12, 4, 12, 0, 0);

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => clock,
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async {
          if (withQuotaRule && (id == 'm.youtube.com' || id == 'youtube.com')) {
            return ForegroundDecisionDto(
              identity: id,
              isBlocked: false,
              isWhitelisted: false,
              matchedEntityId: 'r_pos_reset',
              displayName: 'Pos Reset',
              reason: '',
              customReason: null,
              secondsUntilUnlock: null,
              remainingSeconds: 600,
              dailyQuotaSeconds: 900,
              consumedSeconds: 300,
              breathSeconds: 0,
              requiresBreath: false,
              breathGraceUntilUtc: null,
            );
          }
          return makeDecision(identity: id);
        },
        getActiveFilterGuardServicesFn: () => const ['youtube'],
        evaluateFilterGuardFn: ({
          required packageName,
          browserFamily,
          siteHost,
          browserExtensionConnected,
        }) async {
          if ((siteHost ?? '').contains('youtube.com') &&
              !(browserFamily == 'firefox' && browserExtensionConnected == true)) {
            return const FilterGuardDecisionDto(
              action: 'redirect_browser',
              serviceId: 'youtube',
              serviceName: 'YouTube',
              host: 'm.youtube.com',
              reason: 'filter_unsupported',
              blockedUrl:
                  'http://127.0.0.1:4545/blocked?entity=filter_guard&service=youtube&reason=filter_unsupported',
            );
          }
          return const FilterGuardDecisionDto(
            action: 'allow',
            serviceId: '',
            serviceName: '',
            host: '',
            reason: '',
            blockedUrl: '',
          );
        },
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      await service.start();
      await service.handleForegroundApp('com.android.chrome');

      // (a) Sem regra de cota
      methodCalls.clear();
      await service.handleForegroundSite('https://m.youtube.com/');
      final navA = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
      final argsA = Map<String, dynamic>.from(navA.arguments as Map);
      expect(argsA['packageName'], 'com.android.chrome');
      expect(argsA['url'], contains('entity=filter_guard'));
      expect(argsA['url'], contains('reason=filter_unsupported'));

      // (b) Com regra de cota ("Pos Reset") e tempo sobrando
      withQuotaRule = true;
      await service.handleForegroundSite('https://example.org/');
      clock = clock.add(const Duration(seconds: 3));
      methodCalls.clear();
      await service.handleForegroundSite('https://m.youtube.com/shorts/abc');
      final navB = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
      final argsB = Map<String, dynamic>.from(navB.arguments as Map);
      expect(argsB['url'], contains('entity=filter_guard'));
      expect(argsB['url'], contains('reason=filter_unsupported'));

      // Fallback para showBlockScreen se navigateBrowserTo falhar
      navigateBrowserResult = false;
      await service.handleForegroundSite('https://example.org/');
      clock = clock.add(const Duration(seconds: 3));
      methodCalls.clear();
      await service.handleForegroundSite('https://m.youtube.com/');
      final showCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
      final showArgs = Map<String, dynamic>.from(showCall.arguments as Map);
      expect(showArgs['actionServiceId'], 'youtube');
      expect(showArgs['isSite'], true);

      await service.stop();
    },
  );

  test(
    'FG-A2 (c): site de regra com cota esgotada (example.net) vai para /blocked mesmo com barra presa no host (cache / erro de DNS)',
    () async {
      navigateBrowserResult = true;
      var clock = DateTime(2026, 12, 4, 12, 0, 0);

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => clock,
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async {
          if (id == 'example.net') {
            return ForegroundDecisionDto(
              identity: id,
              isBlocked: true,
              isWhitelisted: false,
              matchedEntityId: 'r_lembrete2',
              displayName: 'Lembrete2',
              reason: 'quota_exhausted',
              customReason: null,
              secondsUntilUnlock: 3600,
              remainingSeconds: 0,
              dailyQuotaSeconds: 600,
              consumedSeconds: 600,
              breathSeconds: 0,
              requiresBreath: false,
              breathGraceUntilUtc: null,
            );
          }
          return makeDecision(identity: id);
        },
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      await service.start();
      await service.handleForegroundApp('com.android.chrome');

      methodCalls.clear();
      await service.handleForegroundSite('https://example.net/');
      final nav1 = methodCalls.lastWhere((c) => c.method == 'navigateBrowserTo');
      final args1 = Map<String, dynamic>.from(nav1.arguments as Map);
      expect(args1['url'], contains('/blocked'));
      expect(args1['url'], contains('entity=r_lembrete2'));
      expect(args1['url'], contains('site=example.net'));

      // Após > 2s com a barra ainda em example.net (ex.: erro NXDOMAIN da VPN), tenta navegar de novo
      clock = clock.add(const Duration(seconds: 3));
      methodCalls.clear();
      await service.handleForegroundSite('example.net');
      expect(methodCalls.where((c) => c.method == 'navigateBrowserTo'), hasLength(1));

      // Se navigateBrowserTo falhar, cai para showBlockScreen
      navigateBrowserResult = false;
      clock = clock.add(const Duration(seconds: 3));
      methodCalls.clear();
      await service.handleForegroundSite('example.net');
      final showCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
      final showArgs = Map<String, dynamic>.from(showCall.arguments as Map);
      expect(showArgs['groupName'], 'example.net');
      expect(showArgs['isSite'], true);

      await service.stop();
    },
  );

  test(
    'CLOCK-BACK-E3: AndroidEnforcementService para de gravar quando relógio volta de D+2 para D com mesmo app em foco',
    () async {
      var clock = DateTime.utc(2026, 12, 8, 13, 56, 0); // D+2
      final recorded = <(String, int, int)>[];

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => clock,
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: false,
          isWhitelisted: false,
          matchedEntityId: 'r_notes',
          displayName: 'Notas QA',
          reason: '',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 3600,
          dailyQuotaSeconds: 3600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        ),
        recordUsageIntervalFn: (id, start, end) async {
          recorded.add((id, start, end));
          return true;
        },
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      await service.start();
      await service.handleForegroundApp('com.example.notes');

      // 1. Grava em D+2
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded.length, 1);

      // 2. Relógio volta -2 dias para D com o mesmo app ainda em foco
      clock = DateTime.utc(2026, 12, 6, 13, 57, 0);
      await service.tick();

      await service.stop();
      expect(
        recorded.length,
        2,
        reason: 'CLOCK-BACK-E3: _lastTickSec em D+2 impede gravar em D enquanto o app permanecer aberto',
      );
    },
  );

  test(
    'CLOCK-BACK-E4: AndroidEnforcementService grava novo intervalo quando relógio volta 30 s sem duplicar trecho já gravado',
    () async {
      var clock = DateTime.utc(2026, 12, 6, 14, 0, 0);
      final recorded = <(String, int, int)>[];

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => clock,
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async => ForegroundDecisionDto(
          identity: id,
          isBlocked: false,
          isWhitelisted: false,
          matchedEntityId: 'r_notes',
          displayName: 'Notas QA',
          reason: '',
          customReason: null,
          secondsUntilUnlock: null,
          remainingSeconds: 3600,
          dailyQuotaSeconds: 3600,
          consumedSeconds: 0,
          breathSeconds: 0,
          requiresBreath: false,
          breathGraceUntilUtc: null,
        ),
        recordUsageIntervalFn: (id, start, end) async {
          recorded.add((id, start, end));
          return true;
        },
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      await service.start();
      await service.handleForegroundApp('com.example.notes');

      // 3 ticks normais (14:00:01, 14:00:02, 14:00:03)
      for (var i = 0; i < 3; i++) {
        clock = clock.add(const Duration(seconds: 1));
        await service.tick();
      }
      expect(recorded.length, 3);
      final baseSec = DateTime.utc(2026, 12, 6, 14, 0, 0).millisecondsSinceEpoch ~/ 1000;
      expect(recorded[0], ('com.example.notes', baseSec, baseSec + 1));
      expect(recorded[1], ('com.example.notes', baseSec + 1, baseSec + 2));
      expect(recorded[2], ('com.example.notes', baseSec + 2, baseSec + 3));

      // Relógio volta 30 s para 13:59:33
      clock = clock.subtract(const Duration(seconds: 30));
      await service.tick();
      expect(recorded.length, 4);
      final backSec = baseSec + 3 - 30;
      expect(recorded[3], ('com.example.notes', backSec - 1, backSec));

      // Próximo tick avança normalmente a partir de backSec sem regravar o trecho antigo
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded.length, 5);
      expect(recorded[4], ('com.example.notes', backSec, backSec + 1));

      await service.stop();
    },
  );

  test(
    'E3b4-3: serviço com !isDbReady e cópia bloqueia app de regra total e site em /api/check',
    () async {
      RustLib.initMock(api: _E3b4FakeRustApi());
      final token = WebBlockServer.generateSecretToken();
      final started = await WebBlockServer.start(
        port: 0,
        authToken: token,
        requireAuth: true,
      );
      expect(started, isTrue);

      final prevOverrides = HttpOverrides.current;
      HttpOverrides.global = null;
      final client = HttpClient();

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        localizations: () => lookupAppLocalizations(const Locale('pt')),
        tickInterval: const Duration(hours: 1),
        isDbReady: false,
        hasLoadedRulesSnapshotFn: () async => true,
        evaluateForegroundFn: (id) async {
          if (id == 'com.blocked.app') {
            return makeDecision(
              identity: id,
              isBlocked: true,
              matchedEntityId: 'r_total_app',
              displayName: 'App Total',
              reason: 'forced',
            );
          }
          return makeDecision(identity: id);
        },
        getDnsBlockedDomainsFn: () async => ['blocked.example.com'],
        hasSiteRulesFn: () async => true,
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      try {
        await service.start();
        await service.handleForegroundApp('com.blocked.app');

        final showCalls = methodCalls.where((c) => c.method == 'showBlockScreen').toList();
        expect(showCalls, isNotEmpty);
        final args = Map<String, dynamic>.from(showCalls.last.arguments as Map);
        expect(args['packageName'], 'com.blocked.app');

        // /api/check responds using the snapshot status (without DB)
        final base = 'http://127.0.0.1:${WebBlockServer.port}';
        final req = await client.getUrl(
          Uri.parse('$base/api/check?url=${Uri.encodeQueryComponent('https://blocked.example.com')}'),
        );
        req.headers.set('Authorization', 'Bearer $token');
        final res = await req.close();
        expect(res.statusCode, HttpStatus.ok);
        final body = jsonDecode(await utf8.decoder.bind(res).join()) as Map<String, dynamic>;
        expect(body['blocked'], isTrue);
      } finally {
        await service.stop();
        client.close(force: true);
        HttpOverrides.global = prevOverrides;
        await WebBlockServer.stop();
        WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
      }
    },
  );

  test(
    'E3b4-4: VPN continua ligada com !isDbReady (não chama stopDnsVpn)',
    () async {
      permissionsStatus['vpn'] = true;
      var dbReady = true;

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        isDbReadyFn: () => dbReady,
        hasLoadedRulesSnapshotFn: () async => false,
        evaluateForegroundFn: (id) async => makeDecision(identity: id),
        getDnsBlockedDomainsFn: () async => dbReady ? ['youtube.com'] : const [],
        hasSiteRulesFn: () async => dbReady,
        startLocalApiServerWithTokenFn: (_) async => true,
      );

      // Start VPN while DB was healthy (_managedDnsVpnStarted = true), then DB becomes unreadable.
      await service.start();
      expect(dnsVpnRunning, isTrue);

      dbReady = false;
      methodCalls.clear();
      await service.syncDnsBlockedDomains(force: true);
      await service.tick();
      expect(methodCalls.where((c) => c.method == 'stopDnsVpn'), isEmpty);
      expect(dnsVpnRunning, isTrue);

      await service.stop();
    },
  );

  test(
    'tz_lock_e6: time_changed event and startup sync forward timeZoneId to Rust before checking tz change',
    () async {
      final calls = <String>[];
      var currentTzId = 'America/Sao_Paulo';
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(methodChannel, (call) async {
        methodCalls.add(call);
        if (call.method == 'getMonotonicClockInfo') {
          return <String, dynamic>{
            'elapsedRealtimeMs': 50000,
            'wallNowSecs': 1750000000,
            'bootCount': 1,
            'timeZoneId': currentTzId,
          };
        }
        return null;
      });

      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        tickInterval: const Duration(hours: 1),
        evaluateForegroundFn: (id) async => makeDecision(identity: id),
        getDnsBlockedDomainsFn: () async => const [],
        hasSiteRulesFn: () async => false,
        startLocalApiServerWithTokenFn: (_) async => true,
        setAndroidSystemTimezoneFn: (iana) => calls.add('tz:$iana'),
        syncTrustedClockFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async {
          calls.add('sync:$elapsedRealtimeMs');
          return const AndroidClockSyncResult(
            trustedNowUtc: 1750000000,
            offsetSeconds: 0,
            clockTamperDetected: false,
          );
        },
        notifyTimeChangedFn: ({required elapsedRealtimeMs, wallNowSecs, bootCount}) async {
          calls.add('notify:$elapsedRealtimeMs');
          return const AndroidClockSyncResult(
            trustedNowUtc: 1750000060,
            offsetSeconds: 0,
            clockTamperDetected: false,
          );
        },
      );

      await service.start();
      expect(calls, containsAllInOrder(['tz:America/Sao_Paulo', 'sync:50000']));

      calls.clear();
      currentTzId = 'Asia/Tokyo';
      systemEventsController.add({
        'type': 'time_changed',
        'action': 'android.intent.action.TIMEZONE_CHANGED',
        'elapsedRealtimeMs': 60000,
        'wallNowSecs': 1750000060,
        'bootCount': 1,
        'timeZoneId': 'Asia/Tokyo',
      });
      await pumpEventQueue();
      expect(calls, ['tz:Asia/Tokyo', 'notify:60000']);

      await service.stop();
    },
  );
  // ---- VISIBLE-COUNT (EC-U6; gabarito docs/gabarito/visible-count.md 15) ----
  group('tela apagada ou bloqueada', () {
    test('app e site em primeiro plano não gastam cota; ao voltar, não cobra o intervalo apagado', () async {
      var clock = DateTime(2026, 12, 23, 23, 0, 0);
      final recorded = <String>[];
      final service = AndroidEnforcementService(
        platform: AndroidPlatformServices(),
        now: () => clock,
        evaluateForegroundFn: (id) async => makeDecision(
          identity: id,
          matchedEntityId: 'r_$id',
          displayName: id,
          remainingSeconds: 600,
          dailyQuotaSeconds: 600,
        ),
        recordUsageIntervalFn: (identity, startUtc, endUtc) async {
          recorded.add('$identity:${endUtc - startUtc}');
          return true;
        },
      );
      await service.handleForegroundApp('com.android.chrome');
      await service.handleForegroundSite('example.org');
      Future<void> second() {
        clock = clock.add(const Duration(seconds: 1));
        return service.tick();
      }

      await second();
      expect(recorded, ['com.android.chrome:1', 'example.org:1']);

      recorded.clear();
      screenInUse = false;
      for (var i = 0; i < 30; i++) {
        await second();
      }
      expect(recorded, isEmpty, reason: 'tela apagada (carregando ou com música) não é uso');

      clock = clock.add(const Duration(hours: 2));
      screenInUse = true;
      await second();
      await second();
      expect(recorded, ['com.android.chrome:1', 'example.org:1', 'com.android.chrome:1', 'example.org:1']);

      // Canal antigo ou com erro: conta como sempre (nunca deixa de contar por falha).
      for (final failure in <Object?>[null, PlatformException(code: 'x')]) {
        recorded.clear();
        screenInUse = failure;
        await second();
        expect(recorded, hasLength(2));
      }
    });
  });

  test('Acessibilidade desligada já registrada pelo Kotlin não vira segunda burla no Dart', () async {
    final tampers = <String>[];
    var penalties = 0;
    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => makeDecision(identity: id),
      getAntiCheatStateFn: () async => const AntiCheatStateDto(
        isActive: true,
        mode: 'CHALLENGE',
        nukeRemainingSeconds: 0,
        challengeText: '',
      ),
      recordTamperEventFn: ({
        required String kind,
        required String detail,
        required bool applyPenaltyIfConfigured,
      }) async {
        tampers.add(kind);
        return true;
      },
      applyTamperPenaltyFn: () async {
        penalties++;
        return true;
      },
      startLocalApiServerWithTokenFn: (_) async => true,
    );
    await service.start();

    // Ordem real do serviço Kotlin: marca a pendência, manda o tamper e depois avisa a mudança.
    permissionsStatus['accessibility'] = false;
    a11yReturnPenaltyPending = true;
    systemEventsController.add({
      'type': 'tamper',
      'kind': 'accessibility_disabled',
      'detail': 'Acessibilidade do Chronos desligada com Anti-Burla ativo',
      'applyPenaltyIfConfigured': false,
    });
    systemEventsController.add({'type': 'accessibility_changed', 'enabled': false});
    await pumpEventQueue();
    await service.tick();
    expect(tampers, ['accessibility_disabled']);

    // A penalidade da volta continua valendo, uma vez.
    permissionsStatus['accessibility'] = true;
    systemEventsController.add({'type': 'accessibility_changed', 'enabled': true});
    await pumpEventQueue();
    await service.tick();
    expect(penalties, 1);
    expect(a11yReturnPenaltyPending, isFalse);
    await service.stop();
  });

  test('exceção do filtro +18 não libera no DNS um site bloqueado por regra', () async {
    final service = AndroidEnforcementService(
      getDnsBlockedDomainsFn: () async => ['reddit.com'],
      getAdultFilterFn: () => const AdultFilterDto(
        enabled: true,
        useDomainList: false,
        safeSearch: true,
        logAttempts: true,
        allowlist: ['reddit.com', 'old.reddit.com', 'notreddit.com', 'excecao.com'],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 0,
      ),
      hasSiteRulesFn: () async => true,
    );
    await service.syncDnsBlockedDomains(force: true);
    final allowed = methodCalls.lastWhere((c) => c.method == 'setDnsAllowedDomains');
    expect(allowed.arguments['domains'], unorderedEquals(['notreddit.com', 'excecao.com']));
  });

  group('VISIBLE-COUNT', () {
    late DateTime clock;
    late List<String> recorded;

    AndroidEnforcementService build() => AndroidEnforcementService(
          platform: AndroidPlatformServices(),
          localizations: () => lookupAppLocalizations(const Locale('en')),
          now: () => clock,
          evaluateForegroundFn: (id) async => makeDecision(
            identity: id,
            matchedEntityId: 'r_$id',
            displayName: id,
            remainingSeconds: 600,
            dailyQuotaSeconds: 600,
          ),
          recordUsageIntervalFn: (identity, startUtc, endUtc) async {
            recorded.add('$identity:$startUtc->$endUtc');
            return true;
          },
        );

    setUp(() {
      clock = DateTime(2026, 12, 16, 15, 0, 0);
      recorded = <String>[];
    });

    int sec(DateTime t) => t.millisecondsSinceEpoch ~/ 1000;

    test('EC-U6: Chronos em foco + Chrome visível na tela dividida → site e app do Chrome contam', () async {
      final service = build();
      await service.handleForegroundApp(AndroidEnforcementService.chronosPackageName);
      visibleApps = [
        {'package': 'com.android.chrome', 'host': 'example.org'},
      ];
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      final now = sec(clock);
      expect(recorded, containsAll(['com.android.chrome:${now - 1}->$now', 'example.org:${now - 1}->$now']));
      expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty,
          reason: 'janela visível sem foco só gasta cota');
    });

    test('2 apps de regras diferentes na tela dividida: os 2 contam, cada um 1x por segundo', () async {
      final service = build();
      await service.handleForegroundApp('com.instagram.android');
      visibleApps = [
        {'package': 'com.google.android.youtube', 'host': null},
      ];
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      await service.tick(); // mesmo segundo: nada a mais
      final now = sec(clock);
      expect(recorded.where((r) => r.startsWith('com.instagram.android:')), hasLength(1));
      expect(recorded.where((r) => r.startsWith('com.google.android.youtube:')).toList(),
          ['com.google.android.youtube:${now - 1}->$now']);
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      final now2 = sec(clock);
      expect(recorded.last, anyOf('com.google.android.youtube:$now->$now2', 'com.instagram.android:$now->$now2'));
      expect(recorded.where((r) => r.startsWith('com.google.android.youtube:')), hasLength(2));
    });

    test('o app/site do foco não é gravado de novo pela lista de visíveis', () async {
      final service = build();
      await service.handleForegroundApp('com.instagram.android');
      visibleApps = [
        {'package': 'com.instagram.android', 'host': null},
      ];
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded.where((r) => r.startsWith('com.instagram.android:')), hasLength(1));
    });

    test('launcher, o próprio Chronos e entradas vazias na lista de visíveis não contam', () async {
      final service = build();
      await service.handleForegroundApp('com.whatsapp');
      visibleApps = [
        {'package': 'com.google.android.apps.nexuslauncher', 'host': null},
        {'package': AndroidEnforcementService.chronosPackageName, 'host': null},
        {'package': '', 'host': ''},
        {'host': 'x.com'},
        'lixo',
      ];
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded.where((r) => !r.startsWith('com.whatsapp:')), isEmpty);
    });

    test('canal sem suporte/erro → só o foco conta, sem quebrar o tick', () async {
      final service = build();
      await service.handleForegroundApp('com.whatsapp');
      visibleApps = PlatformException(code: 'x');
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded, hasLength(1));
      visibleApps = null;
      clock = clock.add(const Duration(seconds: 1));
      await service.tick();
      expect(recorded, hasLength(2));
    });
  });
}

class _FakeBreathTimer implements Timer {
  _FakeBreathTimer(this.interval, this._onTick);

  final Duration interval;
  final void Function() _onTick;
  bool _active = true;
  int _tick = 0;

  @override
  bool get isActive => _active;

  @override
  int get tick => _tick;

  @override
  void cancel() {
    _active = false;
  }

  void fire() {
    if (!_active) return;
    _tick++;
    _onTick();
  }
}
