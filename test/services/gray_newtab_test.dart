import 'dart:io';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _TestFakeRustApi extends FakeRustLibApi {
  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => const [];

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async => const FocusFiltersDto(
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
        twBlockFeed: false,
        twBlockTrends: false,
        twBlockSensitive: false,
        rdBlockNsfw: false,
        liBlockFeed: false,
        globalGrayscale: false,
        globalBlockNotifications: false,
        hudAlpha: 0.9,
        hudHideToEye: false,
        hudScale: 1.0,
        launcherFilterEnabled: false,
        launcherBlockedTags: [],
        launcherBlockedNames: [],
      );

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: true,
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
}

ForegroundDecisionDto _allowDecision(String id) => ForegroundDecisionDto(
      identity: id,
      isBlocked: false,
      isWhitelisted: false,
      reason: '',
      remainingSeconds: 0,
      dailyQuotaSeconds: 0,
      consumedSeconds: 0,
      breathSeconds: 0,
      requiresBreath: false,
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const methodChannel = MethodChannel(AndroidPlatformServices.channelName);
  late List<MethodCall> methodCalls;
  late String? currentForegroundApp;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    try {
      RustLib.initMock(api: _TestFakeRustApi());
    } catch (_) {}
  });

  setUp(() {
    PlatformServices.setTestOverride(AndroidPlatformServices());
    WebBlockServer.clearConnectedBrowsersForTest();
    WebBlockServer.setTestExtensionConnected(null);
    methodCalls = <MethodCall>[];
    currentForegroundApp = null;
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, (MethodCall call) async {
      methodCalls.add(call);
      switch (call.method) {
        case 'getForegroundApp':
          return currentForegroundApp;
        case 'getForegroundSite':
          return null;
        case 'getPermissionsStatus':
          return <String, bool>{
            'usageStats': true,
            'notifications': true,
            'overlay': false,
            'batteryOptimizationIgnored': true,
            'accessibility': true,
            'vpn': false,
            'deviceAdmin': false,
            'deviceOwner': false,
          };
        case 'getOrCreateLocalApiToken':
        case 'getLocalApiToken':
          return 'test_token';
        case 'getMonotonicClockInfo':
          return <String, dynamic>{
            'elapsedRealtimeMs': 120000,
            'wallNowSecs': 1750000000,
            'bootCount': 1,
          };
        case 'consumePendingTamperEvents':
          return <Map<String, dynamic>>[];
        case 'consumePendingTimeChanged':
          return false;
        case 'setSystemGrayscale':
          return 'overlay';
        case 'clearSystemGrayscale':
        case 'hideBlockScreen':
        case 'showBlockScreen':
        case 'syncFilterGuardState':
        case 'setParentalModeActive':
        case 'setAntiCheatProtectionState':
        case 'syncPillConfig':
        case 'updatePillState':
        case 'hidePillOverlay':
        case 'isDnsVpnRunning':
          return call.method == 'isDnsVpnRunning' ? false : true;
        default:
          return null;
      }
    });
  });

  tearDown(() async {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(methodChannel, null);
    PlatformServices.setTestOverride(null);
    WebBlockServer.clearConnectedBrowsersForTest();
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
  });

  test('GRAY-NEWTAB JS: detecta URLs internas e relata em troca de guia/janela (Chrome + Firefox)', () async {
    final whichNode = await Process.run('which', ['node']);
    if (whichNode.exitCode != 0) {
      fail('node not found');
    }

    const script = r'''
const assert = require('assert');
const fs = require('fs');
const vm = require('vm');

function createHarness(bgPath) {
  const statusCalls = [];
  let onActivatedCb = null;
  let onUpdatedCb = null;
  let onFocusChangedCb = null;
  let windowFocused = true;
  let activeTabs = [
    { id: 1, windowId: 10, active: true, url: 'https://google.com', title: 'Google' },
  ];

  const noop = () => {};
  const sandbox = {
    console,
    URL,
    URLSearchParams,
    TextDecoder,
    AbortController,
    setTimeout: () => 0,
    clearTimeout: noop,
    setInterval: () => 0,
    clearInterval: noop,
    importScripts: noop,
    navigator: { userAgent: 'Mozilla/5.0 Edg/130.0', userAgentData: { brands: [] } },
    ChronosFocusCore: {
      normalizeFilters: (f) => f || {},
      buildFocusCss: () => '',
      DEFAULT_FOCUS_FILTERS: {},
    },
    fetch: (url) => {
      const s = String(url);
      if (s.includes('/api/status')) {
        statusCalls.push(new URL(s));
        return Promise.resolve({
          ok: true,
          status: 200,
          json: async () => ({ sites: [], port: 4545 }),
        });
      }
      return Promise.resolve({ ok: true, status: 200, json: async () => ({}) });
    },
    chrome: {
      runtime: {
        id: 'test-ext',
        lastError: null,
        getManifest: () => ({ version: '1.2.0' }),
        getURL: (p) => 'chrome-extension://test-ext/' + (p || ''),
        onMessage: { addListener: noop },
        onInstalled: { addListener: noop },
        onStartup: { addListener: noop },
        sendMessage: () => Promise.resolve(),
      },
      storage: {
        local: { get: (_k, cb) => cb && cb({}), set: (_o, cb) => cb && cb(), remove: noop },
        session: { get: (_k, cb) => cb && cb({}), set: noop, remove: noop },
      },
      tabs: {
        query: (_q, cb) => cb && cb(activeTabs),
        onActivated: { addListener: (fn) => { onActivatedCb = fn; } },
        onUpdated: { addListener: (fn) => { onUpdatedCb = fn; } },
        onRemoved: { addListener: noop },
        sendMessage: () => Promise.resolve(),
      },
      windows: {
        getLastFocused: (_o, cb) => cb && cb({ id: 10, focused: windowFocused }),
        onFocusChanged: { addListener: (fn) => { onFocusChangedCb = fn; } },
        onRemoved: { addListener: noop },
      },
      webNavigation: {
        onBeforeNavigate: { addListener: noop },
        onHistoryStateUpdated: { addListener: noop },
        onCommitted: { addListener: noop },
      },
      alarms: { create: noop, onAlarm: { addListener: noop } },
      action: { setBadgeText: noop, setBadgeBackgroundColor: noop },
    },
  };
  sandbox.globalThis = sandbox;
  sandbox.self = sandbox;
  vm.runInNewContext(fs.readFileSync(bgPath, 'utf8'), sandbox);
  return {
    ctx: sandbox,
    statusCalls,
    setActiveUrl: (url) => {
      activeTabs = [{ id: 1, windowId: 10, active: true, url, title: '' }];
    },
    setWindowFocused: (f) => { windowFocused = f; },
    fireActivated: () => onActivatedCb && onActivatedCb({ tabId: 1, windowId: 10 }),
    fireUpdated: (url) => onUpdatedCb && onUpdatedCb(1, { url }, { id: 1, windowId: 10, active: true, url, title: '' }),
    fireFocusChanged: (winId) => onFocusChangedCb && onFocusChangedCb(winId),
  };
}

(async () => {
  for (const bgPath of ['./chronos_extension/background.js', './chronos_extension_firefox/background.js']) {
    const h = createHarness(bgPath);
    assert.strictEqual(typeof h.ctx.isInternalBrowserUrl, 'function', bgPath + ' missing isInternalBrowserUrl');

    const internals = [
      'edge://newtab',
      'chrome://newtab/',
      'about:newtab',
      'about:home',
      'chrome://settings',
      'brave://settings',
      'chrome-extension://another-ext-id/options.html',
      'view-source:https://google.com',
      'file:///tmp/doc.pdf',
      'https://chromewebstore.google.com/x',
      'https://microsoftedge.microsoft.com/addons/detail/foo',
      'https://addons.mozilla.org/x',
    ];
    for (const u of internals) {
      assert.strictEqual(h.ctx.isInternalBrowserUrl(u), true, bgPath + ' expected internal: ' + u);
    }

    const normals = [
      'https://google.com',
      'http://127.0.0.1:4545/blocked',
      '',
      'not a valid url',
      'chrome-extension://test-ext/breath.html',
      'file:///tmp/index.html',
    ];
    for (const u of normals) {
      assert.strictEqual(h.ctx.isInternalBrowserUrl(u), false, bgPath + ' expected non-internal: ' + u);
    }

    // 1. tabs.onActivated on edge://newtab -> internalTab=1
    h.statusCalls.length = 0;
    h.setActiveUrl('edge://newtab');
    h.fireActivated();
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(h.statusCalls.length >= 1, bgPath + ' tabs.onActivated should trigger /api/status');
    assert.strictEqual(
      h.statusCalls[h.statusCalls.length - 1].searchParams.get('internalTab'),
      '1',
      bgPath + ' tabs.onActivated should report internalTab=1'
    );

    // 2. tabs.onUpdated to chrome://settings (protected page!) -> internalTab=1
    h.statusCalls.length = 0;
    h.setActiveUrl('chrome://settings');
    h.fireUpdated('chrome://settings');
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(h.statusCalls.length >= 1, bgPath + ' tabs.onUpdated on chrome://settings should trigger /api/status');
    assert.strictEqual(
      h.statusCalls[h.statusCalls.length - 1].searchParams.get('internalTab'),
      '1',
      bgPath + ' tabs.onUpdated on chrome://settings should report internalTab=1'
    );

    // 3. tabs.onUpdated back to normal site -> internalTab=0
    h.statusCalls.length = 0;
    h.setActiveUrl('https://google.com');
    h.fireUpdated('https://google.com');
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(h.statusCalls.length >= 1, bgPath + ' tabs.onUpdated on google.com should trigger /api/status');
    assert.strictEqual(
      h.statusCalls[h.statusCalls.length - 1].searchParams.get('internalTab'),
      '0',
      bgPath + ' tabs.onUpdated on google.com should report internalTab=0'
    );

    // 4. windows.onFocusChanged -> registers listener and reports internalTab=1 when focused on about:newtab, 0 when unfocused
    h.statusCalls.length = 0;
    h.setActiveUrl('about:newtab');
    h.setWindowFocused(true);
    h.fireFocusChanged(10);
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(h.statusCalls.length >= 1, bgPath + ' windows.onFocusChanged should trigger /api/status');
    assert.strictEqual(
      h.statusCalls[h.statusCalls.length - 1].searchParams.get('internalTab'),
      '1',
      bgPath + ' windows.onFocusChanged focused should report internalTab=1'
    );

    h.statusCalls.length = 0;
    h.setWindowFocused(false);
    h.fireFocusChanged(-1);
    await new Promise((r) => setTimeout(r, 20));
    assert.ok(h.statusCalls.length >= 1, bgPath + ' windows.onFocusChanged blur should trigger /api/status');
    assert.strictEqual(
      h.statusCalls[h.statusCalls.length - 1].searchParams.get('internalTab'),
      '0',
      bgPath + ' windows.onFocusChanged unfocused should report internalTab=0'
    );
  }
  console.log('GRAY_NEWTAB_JS_OK');
})().catch((e) => { console.error(e); process.exit(1); });
''';

    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
    expect(res.stdout.toString(), contains('GRAY_NEWTAB_JS_OK'));
  });

  test('GRAY-NEWTAB Dart: escopo navegador + relato interno + foco liga; outro app / off / >10s desliga; PC inteiro sem mudanca', () async {
    final started = await WebBlockServer.start(port: 0, requireAuth: false);
    expect(started, isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    Future<void> reportStatus({
      required String browser,
      required String internalTab,
    }) async {
      final req = await client.getUrl(
        Uri.parse('$baseUrl/api/status?browser=$browser&ver=1.1.0&internalTab=$internalTab&reporter=r1'),
      );
      final res = await req.close();
      expect(res.statusCode, HttpStatus.ok);
      await res.drain<void>();
    }

    var fakeNow = DateTime.now();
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

    final service = AndroidEnforcementService(
      platform: AndroidPlatformServices(),
      tickInterval: const Duration(hours: 1),
      evaluateForegroundFn: (id) async => _allowDecision(id),
      getGrayscaleConfigFn: () async => grayCfg,
      getFocusFiltersFn: () async => null,
      startLocalApiServerWithTokenFn: (_) async => true,
      now: () => fakeNow,
    );

    await service.start();
    methodCalls.clear();

    // 1. Escopo navegador + relato interno + Firefox (com extensao conectada) em foco -> LIGA
    await reportStatus(browser: 'firefox', internalTab: '1');
    fakeNow = DateTime.now().add(const Duration(milliseconds: 100));
    await service.handleForegroundApp('org.mozilla.firefox');
    expect(
      methodCalls.where((c) => c.method == 'setSystemGrayscale').map((c) => c.arguments).toList(),
      [{'intensity': 1.0}],
      reason: 'Deve ligar escala de cinza quando guia interna do Firefox conectado esta em foco',
    );

    // 2. Sem piscar quando ja esta ligada
    methodCalls.clear();
    await service.tick();
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), isEmpty);
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), isEmpty);

    // 3. Mesmo relato interno com outro app em foco -> DESLIGA
    methodCalls.clear();
    await service.handleForegroundApp('com.whatsapp');
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), hasLength(1));

    // 4. Volta ao navegador com relato interno ainda fresco -> LIGA de novo
    methodCalls.clear();
    await service.handleForegroundApp('org.mozilla.firefox');
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), hasLength(1));

    // 5. Relato velho (>10 s sem atualizacao) -> DESLIGA
    methodCalls.clear();
    fakeNow = fakeNow.add(const Duration(seconds: 11));
    await service.tick();
    expect(
      methodCalls.where((c) => c.method == 'clearSystemGrayscale'),
      hasLength(1),
      reason: 'Relato interno >10s sem atualizacao deve desligar escala de cinza',
    );

    // 6. Novo relato interno -> LIGA, depois volta a site normal (internalTab=0) -> DESLIGA
    methodCalls.clear();
    fakeNow = DateTime.now();
    await reportStatus(browser: 'firefox', internalTab: '1');
    fakeNow = DateTime.now().add(const Duration(milliseconds: 100));
    await service.tick();
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), hasLength(1));

    methodCalls.clear();
    fakeNow = DateTime.now();
    await reportStatus(browser: 'firefox', internalTab: '0');
    fakeNow = DateTime.now().add(const Duration(milliseconds: 100));
    await service.tick();
    expect(methodCalls.where((c) => c.method == 'clearSystemGrayscale'), hasLength(1));

    // 7. Escopo off + relato interno + navegador em foco -> NADA
    grayCfg = const GrayscaleConfigDto(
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
    methodCalls.clear();
    fakeNow = DateTime.now();
    await reportStatus(browser: 'firefox', internalTab: '1');
    fakeNow = DateTime.now().add(const Duration(milliseconds: 100));
    await service.tick();
    expect(methodCalls.where((c) => c.method == 'setSystemGrayscale'), isEmpty);

    // 8. Escopo "PC inteiro" (system) -> sem mudanca (liga mesmo em outro app e sem relato interno)
    fakeNow = DateTime.now();
    await reportStatus(browser: 'firefox', internalTab: '0');
    fakeNow = DateTime.now().add(const Duration(milliseconds: 100));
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
    methodCalls.clear();
    await service.handleForegroundApp('com.whatsapp');
    expect(
      methodCalls.where((c) => c.method == 'setSystemGrayscale').map((c) => c.arguments).toList(),
      [{'intensity': 1.0}],
    );

    await service.stop();
  });
}
