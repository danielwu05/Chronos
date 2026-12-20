import 'dart:async';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(AndroidPlatformServices.channelName);
  const siteEventChannel = EventChannel(AndroidPlatformServices.siteEventChannelName);
  const systemEventChannel = EventChannel(AndroidPlatformServices.systemEventChannelName);
  late AndroidPlatformServices services;
  late List<MethodCall> recordedCalls;
  late StreamController<String?> siteEventsController;
  late StreamController<Map<String, dynamic>> systemEventsController;

  setUp(() {
    services = AndroidPlatformServices();
    recordedCalls = <MethodCall>[];
    siteEventsController = StreamController<String?>.broadcast();
    systemEventsController = StreamController<Map<String, dynamic>>.broadcast();

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      recordedCalls.add(call);
      switch (call.method) {
        case 'sendNotification':
          return true;
        case 'isDoNotDisturbOn':
          return true;
        case 'openUrl':
          final args = Map<String, dynamic>.from(call.arguments as Map);
          return (args['url'] as String).startsWith('https://');
        case 'openFile':
          final args = Map<String, dynamic>.from(call.arguments as Map);
          return (args['path'] as String).isNotEmpty;
        case 'detectInstalledBrowsers':
          return [
            {
              'id': 'chrome',
              'name': 'Google Chrome',
              'family': 'chromium',
              'packageName': 'com.android.chrome',
              'executable': 'com.android.chrome',
              'configDir': '',
              'isConfigured': true,
            },
            'org.mozilla.firefox',
          ];
        case 'isAutostartEnabled':
          return true;
        case 'enableAutostart':
          return true;
        case 'disableAutostart':
          return true;
        case 'getForegroundApp':
          return 'com.android.chrome';
        case 'getForegroundSite':
          return 'youtube.com';
        case 'startDnsVpn':
          return true;
        case 'stopDnsVpn':
          return true;
        case 'isDnsVpnRunning':
          return true;
        case 'setDnsBlockedDomains':
          return true;
        case 'setDnsAdultListPath':
          return true;
        case 'getDailyUsage':
          return <String, int>{
            'com.android.chrome': 180000,
            'org.mozilla.firefox': 60000,
          };
        case 'getPermissionsStatus':
          return <String, bool>{
            'usageStats': true,
            'notifications': true,
            'overlay': false,
            'batteryOptimizationIgnored': false,
            'accessibility': false,
            'vpn': true,
          };
        case 'openPermissionScreen':
          return true;
        case 'startForegroundService':
          return true;
        case 'stopForegroundService':
          return true;
        case 'showBlockScreen':
          return true;
        case 'hideBlockScreen':
          return true;
        case 'shareOrSaveExport':
          return 'Download/Chronos/test.csv';
        case 'getOrCreateLocalApiToken':
          return 'secret_token_hex_abc123';
        case 'getLocalApiToken':
          return 'secret_token_hex_abc123';
        case 'isDeviceAdminActive':
          return true;
        case 'requestDeviceAdmin':
          return true;
        case 'deactivateDeviceAdmin':
          return true;
        case 'isDeviceOwnerApp':
          return true;
        case 'syncParentalDeviceOwnerPolicies':
          return true;
        case 'setParentalModeActive':
          return true;
        case 'setAntiCheatProtectionState':
          return true;
        case 'showAccessibilityDisabledNotification':
          return true;
        case 'hideAccessibilityDisabledNotification':
          return true;
        case 'isAccessibilityReturnPenaltyPending':
          return false;
        case 'setAccessibilityReturnPenaltyPending':
          return true;
        case 'consumePendingTamperEvents':
          return <Map<String, dynamic>>[];
        case 'consumePendingTimeChanged':
          return false;
        case 'getMonotonicClockInfo':
          return <String, dynamic>{
            'elapsedRealtimeMs': 987654,
            'wallNowSecs': 1750000000,
            'bootCount': 3,
            'timeZoneId': 'Asia/Tokyo',
          };
        case 'copyToClipboard':
          return true;
        case 'getInstalledApps':
          return [
            {
              'name': 'YouTube',
              'packageName': 'com.google.android.youtube',
              'icon': Uint8List.fromList([137, 80, 78, 71]),
            },
            {
              'name': '',
              'packageName': 'com.instagram.android',
              'icon': [1, 2, 3],
            },
            {
              'name': 'Invalid',
              'packageName': '',
            },
          ];
        case 'getAppIcon':
          final pkg = (call.arguments as Map?)?['packageName'];
          if (pkg == 'error.package') {
            throw PlatformException(code: 'ERROR', message: 'Failed to load icon');
          }
          if (pkg == 'com.google.android.youtube') {
            return Uint8List.fromList([137, 80, 78, 71]);
          }
          return null;
        case 'getGrayscaleStatus':
          return {
            'mode': 'daltonizer',
            'isApproximation': false,
            'hasWriteSecureSettings': true,
            'isDeviceOwner': false,
            'accessibilityActive': true,
          };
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
          return true;
        default:
          return null;
      }
    });

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(
      systemEventChannel,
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
      siteEventChannel,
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
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(siteEventChannel, null);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockStreamHandler(systemEventChannel, null);
    await siteEventsController.close();
    await systemEventsController.close();
  });

  test('AndroidPlatformServices reports android name and delegates notifications/DND', () async {
    expect(services.name, 'android');

    final notified = await services.sendNotification(
      title: 'Foco ativo',
      body: 'Restam 10 minutos',
      urgency: 'critical',
      expireTimeMs: 4000,
    );
    expect(notified, isTrue);
    expect(recordedCalls.last.method, 'sendNotification');
    expect(recordedCalls.last.arguments, {
      'title': 'Foco ativo',
      'body': 'Restam 10 minutos',
      'urgency': 'critical',
      'expireTimeMs': 4000,
      'appName': 'Chronos Focus',
    });

    expect(await services.isDoNotDisturbOn(), isTrue);
  });

  test('AndroidPlatformServices opens URLs and files and rejects empty targets', () async {
    expect(await services.openUrl('   '), isFalse);
    expect(await services.openFile(''), isFalse);
    expect(recordedCalls, isEmpty);

    expect(await services.openUrl('https://github.com/danielwu05/chronos'), isTrue);
    expect(recordedCalls.last.method, 'openUrl');

    expect(await services.openFile('/storage/emulated/0/Download/backup.json'), isTrue);
    expect(recordedCalls.last.method, 'openFile');
  });

  test('AndroidPlatformServices detects installed browsers from maps and package strings', () async {
    final browsers = await services.detectInstalledBrowsers();
    expect(browsers, hasLength(2));

    expect(browsers[0].id, 'chrome');
    expect(browsers[0].name, 'Google Chrome');
    expect(browsers[0].family, 'chromium');
    expect(browsers[0].executable, 'com.android.chrome');

    expect(browsers[1].id, 'firefox');
    expect(browsers[1].name, 'Firefox');
    expect(browsers[1].family, 'firefox');
    expect(browsers[1].executable, 'org.mozilla.firefox');
  });

  test('AndroidPlatformServices delegates boot autostart to channel', () async {
    expect(services.autostartFilePath(), isNull);
    expect(await services.isAutostartEnabled(), isTrue);
    expect(await services.enableAutostart(executablePath: 'chronos'), isTrue);
    expect(await services.disableAutostart(), isTrue);

    expect(
      recordedCalls.map((c) => c.method).toList(),
      ['isAutostartEnabled', 'enableAutostart', 'disableAutostart'],
    );
  });

  test('AndroidPlatformServices exposes UsageStats, permissions and foreground service controls', () async {
    expect(await services.getForegroundApp(), 'com.android.chrome');

    final usage = await services.getDailyUsageByPackage();
    expect(usage, {
      'com.android.chrome': 180000,
      'org.mozilla.firefox': 60000,
    });

    final perms = await services.getPermissionsStatus();
    expect(perms['usageStats'], isTrue);
    expect(perms['accessibility'], isFalse);

    expect(await services.openPermissionScreen('usageStats'), isTrue);
    expect(recordedCalls.last.method, 'openPermissionScreen');
    expect(recordedCalls.last.arguments, {'permission': 'usageStats'});

    expect(await services.startForegroundService(), isTrue);
    expect(await services.stopForegroundService(), isTrue);
  });

  test('AndroidPlatformServices exposes Accessibility onboarding and block overlay controls', () async {
    expect(await services.isAccessibilityEnabled(), isFalse);
    expect(await services.openAccessibilitySettings(), isTrue);
    expect(recordedCalls.last.method, 'openPermissionScreen');
    expect(recordedCalls.last.arguments, {'permission': 'accessibility'});

    final shown = await services.showBlockScreen(
      groupName: 'Redes Sociais',
      reason: 'O limite de tempo de hoje acabou.',
      timeUntilUnlock: 'Libera em 2h',
      badgeText: 'CHRONOS • BLOQUEADO',
      buttonText: 'Voltar para o início',
      packageName: 'com.instagram.android',
      goHome: true,
    );
    expect(shown, isTrue);
    expect(recordedCalls.last.method, 'showBlockScreen');
    expect(recordedCalls.last.arguments, {
      'groupName': 'Redes Sociais',
      'reason': 'O limite de tempo de hoje acabou.',
      'timeUntilUnlock': 'Libera em 2h',
      'badgeText': 'CHRONOS • BLOQUEADO',
      'buttonText': 'Voltar para o início',
      'packageName': 'com.instagram.android',
      'goHome': true,
      'isSite': false,
    });

    expect(await services.hideBlockScreen(), isTrue);
    expect(recordedCalls.last.method, 'hideBlockScreen');
  });

  test('AndroidPlatformServices exposes foreground browser site and DNS VPN controls', () async {
    expect(await services.getForegroundSite(), 'youtube.com');

    final receivedSites = <String?>[];
    final sub = services.watchForegroundSite().listen(receivedSites.add);
    siteEventsController.add('m.youtube.com');
    siteEventsController.add(null);
    await pumpEventQueue();
    await sub.cancel();
    expect(receivedSites, ['m.youtube.com', null]);

    expect(
      await services.setDnsBlockedDomains(['youtube.com', 'reddit.com']),
      isTrue,
    );
    expect(recordedCalls.last.method, 'setDnsBlockedDomains');
    expect(recordedCalls.last.arguments, {
      'domains': ['youtube.com', 'reddit.com'],
    });

    expect(
      await services.setDnsAdultListPath('/data/user/0/io.github.danielwu05.chronos/app_flutter/adult_domains.txt'),
      isTrue,
    );
    expect(recordedCalls.last.method, 'setDnsAdultListPath');
    expect(recordedCalls.last.arguments, {
      'path': '/data/user/0/io.github.danielwu05.chronos/app_flutter/adult_domains.txt',
    });

    expect(await services.setDnsAdultListPath(null), isTrue);
    expect(recordedCalls.last.method, 'setDnsAdultListPath');
    expect(recordedCalls.last.arguments, {'path': null});

    expect(await services.startDnsVpn(), isTrue);
    expect(await services.isDnsVpnRunning(), isTrue);
    expect(await services.stopDnsVpn(), isTrue);

    final perms = await services.getPermissionsStatus();
    expect(perms['vpn'], isTrue);
  });

  test('AndroidPlatformServices exposes Device Admin, API token, monotonic clock, and system events', () async {
    expect(await services.getOrCreateLocalApiToken(), 'secret_token_hex_abc123');
    expect(await services.getLocalApiToken(), 'secret_token_hex_abc123');
    expect(await services.isDeviceAdminActive(), isTrue);
    expect(await services.requestDeviceAdmin(), isTrue);
    expect(await services.deactivateDeviceAdmin(), isTrue);
    expect(await services.isDeviceOwnerApp(), isTrue);
    expect(await services.setParentalModeActive(true), isTrue);
    expect(recordedCalls.last.method, 'setParentalModeActive');
    expect(recordedCalls.last.arguments, {'active': true});
    expect(await services.syncParentalDeviceOwnerPolicies(true), isTrue);
    expect(recordedCalls.last.method, 'syncParentalDeviceOwnerPolicies');
    expect(recordedCalls.last.arguments, {'active': true});
    expect(
      await services.syncParentalDeviceOwnerPolicies(false, guardianAuthorized: true),
      isTrue,
    );
    expect(recordedCalls.last.arguments, {'active': false, 'guardianAuthorized': true});
    expect(
      await services.setAntiCheatProtectionState(
        antiCheatActive: true,
        blockTitle: 'Chronos',
      ),
      isTrue,
    );
    expect(await services.showAccessibilityDisabledNotification(), isTrue);
    expect(await services.hideAccessibilityDisabledNotification(), isTrue);
    expect(await services.copyToClipboard('secret_token_hex_abc123'), isTrue);

    final clock = await services.getMonotonicClockInfo();
    expect(clock, isNotNull);
    expect(clock!.elapsedRealtimeMs, 987654);
    expect(clock.wallNowSecs, 1750000000);
    expect(clock.bootCount, 3);
    expect(clock.timeZoneId, 'Asia/Tokyo');

    final events = <Map<String, dynamic>>[];
    final sub = services.watchSystemEvents().listen(events.add);
    systemEventsController.add({'type': 'time_changed', 'elapsedRealtimeMs': 988000});
    await pumpEventQueue();
    await sub.cancel();
    expect(events, [
      {'type': 'time_changed', 'elapsedRealtimeMs': 988000},
    ]);
  });

  test('AndroidPlatformServices exposes getInstalledApps and grayscale controls', () async {
    final apps = await services.getInstalledApps();
    expect(apps, hasLength(2));
    expect(apps[0].name, 'YouTube');
    expect(apps[0].packageName, 'com.google.android.youtube');
    expect(apps[0].iconBytes, Uint8List.fromList([137, 80, 78, 71]));
    expect(apps[1].name, 'com.instagram.android');
    expect(apps[1].packageName, 'com.instagram.android');
    expect(apps[1].iconBytes, Uint8List.fromList([1, 2, 3]));

    final status = await services.getGrayscaleStatus();
    expect(status, isNotNull);
    expect(status!.mode, 'daltonizer');
    expect(status.isApproximation, isFalse);
    expect(status.hasWriteSecureSettings, isTrue);
    expect(status.accessibilityActive, isTrue);

    expect(await services.setSystemGrayscale(0.8), 'daltonizer');
    expect(recordedCalls.last.method, 'setSystemGrayscale');
    expect(recordedCalls.last.arguments, {'intensity': 0.8});

    expect(await services.clearSystemGrayscale(), isTrue);
    expect(recordedCalls.last.method, 'clearSystemGrayscale');
  });

  test('AndroidPlatformServices exposes native pill overlay controls', () async {
    expect(
      await services.syncPillConfig(
        enabled: true,
        alpha: 0.75,
        scale: 1.15,
        hideToEye: false,
        hideWhenAppOpen: true,
        uiStyle: 'techOps',
        themeMode: 'dark',
      ),
      isTrue,
    );
    expect(recordedCalls.last.method, 'syncPillConfig');
    expect(recordedCalls.last.arguments, {
      'enabled': true,
      'alpha': 0.75,
      'scale': 1.15,
      'hideToEye': false,
      'hideWhenAppOpen': true,
      'uiStyle': 'techOps',
      'themeMode': 'dark',
    });

    expect(
      await services.updatePillState(
        active: true,
        activityKey: 'app:com.instagram.android',
        entityId: 'r1',
        displayName: 'Social',
        iconName: 'camera',
        targetType: 'GROUP',
        remainingSeconds: 600,
        dailyQuotaSeconds: 1800,
        isBlocked: false,
      ),
      isTrue,
    );
    expect(recordedCalls.last.method, 'updatePillState');
    expect(await services.showPillQuotaNotice(
      displayName: 'Social',
      kind: 'minutes',
      value: 5,
      level: 'danger',
      seq: 7,
    ), isTrue);
    expect(recordedCalls.last.method, 'showPillQuotaNotice');
    expect(await services.hidePillOverlay(), isTrue);
    expect(recordedCalls.last.method, 'hidePillOverlay');
    expect(await services.getPillHideWhenAppOpen(), isTrue);
    expect(await services.setPillHideWhenAppOpen(true), isTrue);
    expect(recordedCalls.last.arguments, {'enabled': true});
    expect(await services.resetPillPosition(), isTrue);
    expect(recordedCalls.last.method, 'resetPillPosition');
  });

  test('AndroidPlatformServices getInstalledApps passes includeIcons and handles errors', () async {
    final apps = await services.getInstalledApps(includeIcons: false);
    expect(apps, hasLength(2));
    expect(recordedCalls.last.arguments, {'includeIcons': false});

    // Test error propagation
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(const MethodChannel('chronos/platform'), (call) async {
      throw PlatformException(code: 'FAILED', message: 'Failed to get installed apps');
    });

    expect(
      () => services.getInstalledApps(),
      throwsA(isA<AndroidPlatformException>()),
    );
  });

  test('AndroidPlatformServices getAppIcon loads icon bytes and handles errors', () async {
    // Normal case
    final iconBytes = await services.getAppIcon('com.google.android.youtube');
    expect(iconBytes, Uint8List.fromList([137, 80, 78, 71]));
    expect(recordedCalls.last.method, 'getAppIcon');
    expect(recordedCalls.last.arguments, {'packageName': 'com.google.android.youtube', 'sizePx': 48});

    // Missing icon returns null
    final missingIcon = await services.getAppIcon('com.missing.app');
    expect(missingIcon, isNull);

    // Error package throws AndroidPlatformException
    expect(
      () => services.getAppIcon('error.package'),
      throwsA(isA<AndroidPlatformException>()),
    );
  });

  test('AndroidPlatformServices shareOrSaveExport delegates to channel', () async {
    final dest = await services.shareOrSaveExport(
      filePath: '/data/user/0/chronos/files/Documents/test.csv',
      mimeType: 'text/csv',
      title: 'Export CSV',
    );
    expect(dest, 'Download/Chronos/test.csv');
    expect(recordedCalls.last.method, 'shareOrSaveExport');
    expect(recordedCalls.last.arguments, {
      'path': '/data/user/0/chronos/files/Documents/test.csv',
      'mimeType': 'text/csv',
      'title': 'Export CSV',
    });

    final empty = await services.shareOrSaveExport(filePath: '', mimeType: 'text/csv');
    expect(empty, isNull);
  });

  test('multiple AndroidPlatformServices instances share watchSystemEvents without overwriting each other', () async {
    final s1 = AndroidPlatformServices();
    final s2 = AndroidPlatformServices();
    final e1 = <Map<String, dynamic>>[];
    final e2 = <Map<String, dynamic>>[];

    final sub1 = s1.watchSystemEvents().listen(e1.add);
    final sub2 = s2.watchSystemEvents().listen(e2.add);

    systemEventsController.add({'type': 'open_focused_browser', 'serviceId': 'youtube'});
    await pumpEventQueue();

    expect(e1, hasLength(1));
    expect(e2, hasLength(1));

    await sub2.cancel();
    systemEventsController.add({'type': 'overlay_dismissed', 'packageName': 'com.android.chrome'});
    await pumpEventQueue();

    expect(e1, hasLength(2));
    expect(e2, hasLength(1));

    await sub1.cancel();
  });
}
