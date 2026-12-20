import 'dart:convert';

import 'package:chronos_app/l10n/app_localizations_pt.dart';
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/android.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const methodChannel = MethodChannel('chronos/platform');
  const eventChannel = EventChannel('chronos/platform/events');
  const siteEventChannel = EventChannel('chronos/platform/site_events');

  late List<MethodCall> methodCalls;
  late Set<String> unknownBrowsers;

  setUp(() {
    methodCalls = <MethodCall>[];
    unknownBrowsers = <String>{'com.duckduckgo.mobile.android'};

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, (call) async {
      methodCalls.add(call);
      switch (call.method) {
        case 'getForegroundApp':
          return null;
        case 'getForegroundSite':
          return null;
        case 'isUnknownBrowserPackage':
          final args = Map<String, dynamic>.from(call.arguments as Map);
          return unknownBrowsers.contains(args['packageName']);
        case 'showBlockScreen':
        case 'hideBlockScreen':
        case 'setAntiCheatProtectionState':
        case 'setParentalModeActive':
        case 'syncFilterGuardState':
        case 'setDnsBlockedDomains':
        case 'setDnsAllowedDomains':
        case 'updateGrayscaleConfig':
        case 'updatePillState':
        case 'updatePillConfig':
        case 'syncParentalDeviceOwnerPolicies':
          return true;
        case 'isDeviceOwnerApp':
          return false;
        default:
          return null;
      }
    });

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      eventChannel,
      MockStreamHandler.inline(onListen: (_, _) {}, onCancel: (_) {}),
    );
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      siteEventChannel,
      MockStreamHandler.inline(onListen: (_, _) {}, onCancel: (_) {}),
    );
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, null);
  });

  AndroidEnforcementService buildService({
    required bool Function() isAntiCheatOn,
    required Set<String> whitelistedPackages,
  }) {
    final clock = DateTime(2026, 12, 3, 15, 0, 0);
    return AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      localizations: () => AppLocalizationsPt(),
      evaluateForegroundFn: (identity) async => ForegroundDecisionDto(
        identity: identity,
        isBlocked: false,
        isWhitelisted: whitelistedPackages.contains(identity),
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
        required int dailyQuotaSeconds,
        required int consumedSeconds,
        required int remainingSeconds,
      }) async =>
          const [],
      startLocalApiServerFn: () async => true,
      getAntiCheatStateFn: () async => AntiCheatStateDto(
        isActive: isAntiCheatOn(),
        mode: isAntiCheatOn() ? 'STRICT' : 'OFF',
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
      getActiveFilterGuardServicesFn: () => const [],
      evaluateFilterGuardFn: ({
        required packageName,
        browserFamily,
        siteHost,
        browserExtensionConnected,
      }) async =>
          const FilterGuardDecisionDto(
        action: 'allow',
        serviceId: '',
        serviceName: '',
        host: '',
        reason: '',
        blockedUrl: '',
      ),
      getAdultFilterFn: () => const AdultFilterDto(
        enabled: false,
        useDomainList: false,
        safeSearch: false,
        logAttempts: false,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'cleanbrowsing',
        imageAi: false,
        screenAi: false,
        screenMode: 'fast',
        screenSensitivity: 'medium',
        screenThresholdPorn: 0.6,
        screenThresholdHentai: 0.6,
        screenThresholdSexy: 0.85,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 0,
      ),
      getWhitelistGroupsFn: () async => whitelistedPackages
          .map(
            (pkg) => WhitelistGroupDto(
              groupId: 'wl_main',
              displayName: 'Permitidos',
              items: jsonEncode({
                'apps': [
                  {'name': pkg, 'exec': pkg}
                ],
                'sites': <String>[],
              }),
              createdAtUtc: 0,
            ),
          )
          .toList(),
      now: () => clock,
      tickInterval: const Duration(hours: 1),
    );
  }

  test('unknown browser blocks with filter guard warning when Anti-Cheat is active', () async {
    bool antiCheatOn = true;
    final service = buildService(
      isAntiCheatOn: () => antiCheatOn,
      whitelistedPackages: const {},
    );

    await service.start();
    final syncCall = methodCalls.lastWhere((c) => c.method == 'syncFilterGuardState');
    final syncArgs = Map<String, dynamic>.from(syncCall.arguments as Map);
    expect(
      syncArgs['unsupportedBrowserReason'],
      'Navegador sem suporte. Use Chrome, Firefox, Edge, Brave ou o Navegador focado.',
    );

    methodCalls.clear();
    await service.handleForegroundApp('com.duckduckgo.mobile.android');

    final showCall = methodCalls.lastWhere((c) => c.method == 'showBlockScreen');
    final showArgs = Map<String, dynamic>.from(showCall.arguments as Map);
    expect(showArgs['actionServiceId'], 'unsupported_browser');
    expect(
      showArgs['reason'],
      'Navegador sem suporte. Use Chrome, Firefox, Edge, Brave ou o Navegador focado.',
    );
    expect(showArgs['buttonText'], 'Abrir no Navegador focado');

    await service.stop();
  });

  test('unknown browser does not block when Anti-Cheat is off', () async {
    bool antiCheatOn = false;
    final service = buildService(
      isAntiCheatOn: () => antiCheatOn,
      whitelistedPackages: const {},
    );

    await service.start();
    methodCalls.clear();
    await service.handleForegroundApp('com.duckduckgo.mobile.android');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    await service.stop();
  });

  test('whitelisted unknown browser is not blocked even with Anti-Cheat on', () async {
    bool antiCheatOn = true;
    final service = buildService(
      isAntiCheatOn: () => antiCheatOn,
      whitelistedPackages: const {'com.duckduckgo.mobile.android'},
    );

    await service.start();
    final syncCall = methodCalls.lastWhere((c) => c.method == 'syncFilterGuardState');
    final syncArgs = Map<String, dynamic>.from(syncCall.arguments as Map);
    expect(syncArgs['allowedPackages'], contains('com.duckduckgo.mobile.android'));

    methodCalls.clear();
    await service.handleForegroundApp('com.duckduckgo.mobile.android');
    expect(methodCalls.where((c) => c.method == 'showBlockScreen'), isEmpty);

    await service.stop();
  });
}
