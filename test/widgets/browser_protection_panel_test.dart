import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  testWidgets('BrowserSetupFlowStepper renders with and without browsers without gray block background', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: const Scaffold(
          body: BrowserSetupFlowStepper(
            hasPackages: false,
            guardStatus: null,
            browsers: [],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(BrowserSetupFlowStepper), findsOneWidget);

    final container = tester.widget<Container>(find.descendant(
      of: find.byType(BrowserSetupFlowStepper),
      matching: find.byType(Container),
    ).first);
    final boxDecoration = container.decoration as BoxDecoration?;
    expect(boxDecoration?.color, isNull, reason: 'Stepper must not have solid background (no gray block)');

    // Now with detected browsers
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: BrowserSetupFlowStepper(
            hasPackages: true,
            guardStatus: const ChronosGuardStatus(
              isInstalled: true,
              isRunning: true,
              isChromeProtected: true,
              isChromiumProtected: true,
              isFirefoxProtected: true,
            ),
            browsers: [
              DetectedBrowser(
                id: 'google-chrome',
                name: 'Google Chrome',
                family: 'chromium',
                executable: '/usr/bin/google-chrome',
                configDir: '/home/user/.config/google-chrome',
              ),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(BrowserSetupFlowStepper), findsOneWidget);
  });

  testWidgets('GeneralSettingsView renders extensions card with empty and detected browsers', (tester) async {
    tester.view.physicalSize = const Size(1366, 1000);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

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
            ),
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 400));
    });
    await tester.pump();

    // Scroll to extensions section
    final extensionsTitle = find.text('Extensões dos Navegadores');
    expect(extensionsTitle, findsOneWidget);

    final stepperFinder = find.byType(BrowserSetupFlowStepper);
    expect(stepperFinder, findsOneWidget);

    final statusWrapFinder = find.byType(BrowserStatusChipsWrap);
    expect(statusWrapFinder, findsOneWidget);

    await tester.pumpWidget(const SizedBox());
    await tester.pump(const Duration(seconds: 10));
  });

  testWidgets('EXT-W1: showWindowsManualSetupDialog colored buttons have legible foreground contrast', (tester) async {
    for (final brightness in Brightness.values) {
      final theme = styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(brightness);
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: theme,
          home: Builder(
            builder: (context) => Scaffold(
              body: ElevatedButton(
                onPressed: () => showWindowsManualSetupDialog(
                  context,
                  guardStatus: const ChronosGuardStatus(
                    isInstalled: false,
                    isRunning: false,
                    isChromeProtected: false,
                    isChromiumProtected: false,
                    isFirefoxProtected: false,
                  ),
                ),
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();

      final buttons = tester.widgetList<FilledButton>(find.byType(FilledButton)).toList();
      expect(buttons.length, greaterThanOrEqualTo(3));
      for (final btn in buttons) {
        final bg = btn.style?.backgroundColor?.resolve({});
        final fg = btn.style?.foregroundColor?.resolve({});
        expect(bg, isNotNull);
        expect(fg, isNotNull);
        expect(contrastRatio(fg!, bg!), greaterThanOrEqualTo(3.0),
            reason: 'Button in ${brightness.name} must have >= 3.0 contrast');
      }

      await tester.tap(find.text('Fechar'));
      await tester.pumpAndSettle();
    }
  });

  test('EXT-W2: normalizePathForPlatform converts mixed slashes to backslashes on Windows', () {
    expect(
      BrowserExtensionInstaller.normalizePathForPlatform(
        r'C:\Users\dev\chronos/build/windows/x64/runner/Debug/data/chronos_assets/chronos_extension',
        isWindowsOverride: true,
      ),
      r'C:\Users\dev\chronos\build\windows\x64\runner\Debug\data\chronos_assets\chronos_extension',
    );
    expect(
      BrowserExtensionInstaller.normalizePathForPlatform(
        '/home/dev/chronos/chronos_extension',
        isWindowsOverride: false,
      ),
      '/home/dev/chronos/chronos_extension',
    );
  });

  test('EXT-W3: launchGoogleChromeWithExtensionGuide opens edge://extensions for Edge and chrome://extensions for Chrome', () async {
    final fakeWin = _FakeWinBrowsers([
      DetectedBrowser(
        id: 'chrome',
        name: 'Google Chrome',
        family: 'chromium',
        executable: r'C:\Program Files\Google\Chrome\Application\chrome.exe',
        configDir: r'C:\Users\dev\AppData\Local\Google\Chrome\User Data',
      ),
      DetectedBrowser(
        id: 'edge',
        name: 'Microsoft Edge',
        family: 'chromium',
        executable: r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe',
        configDir: r'C:\Users\dev\AppData\Local\Microsoft\Edge\User Data',
      ),
    ]);

    String? launchedExe;
    List<String>? launchedArgs;
    await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
      isEdge: true,
      windowsServices: fakeWin,
      processStarterOverride: (exe, args) async {
        launchedExe = exe;
        launchedArgs = args;
      },
    );
    expect(launchedExe, contains('msedge.exe'));
    expect(launchedArgs, contains('edge://extensions'));

    launchedExe = null;
    launchedArgs = null;
    await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
      isEdge: false,
      windowsServices: fakeWin,
      processStarterOverride: (exe, args) async {
        launchedExe = exe;
        launchedArgs = args;
      },
    );
    expect(launchedExe, contains('chrome.exe'));
    expect(launchedArgs, contains('chrome://extensions'));
  });

  test('EXT-W4: Chrome and Firefox background.js discover dev server 5545 and recover to 4545', () async {
    const script = r'''
const fs = require("fs");
const vm = require("vm");
const assert = require("assert");

async function testExtension(bgPath) {
  let activePorts = new Set([5545]);
  const requestedUrls = [];
  const stored = {};

  const ctx = {
    console,
    URL,
    URLSearchParams,
    TextDecoder,
    AbortController,
    setTimeout,
    clearTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    importScripts: () => {},
    ChronosFocusCore: {
      buildFocusCss: () => "",
      normalizeDomain: (d) => d,
      matchUrl: () => false,
    },
    navigator: { userAgent: "Mozilla/5.0", userAgentData: { brands: [] } },
    fetch: async (url, opts) => {
      requestedUrls.push(url);
      const u = new URL(url);
      const port = Number(u.port || 80);
      if (!activePorts.has(port)) {
        throw new Error("ECONNREFUSED :" + port);
      }
      return {
        ok: true,
        status: 200,
        json: async () => ({ sites: [], port }),
        body: null,
      };
    },
    chrome: {
      storage: {
        local: {
          get: (_keys, cb) => cb({}),
          set: (obj, cb) => { Object.assign(stored, obj); if (cb) cb(); },
        },
        session: {
          get: (_keys, cb) => cb({}),
          set: (_obj, cb) => { if (cb) cb(); },
          remove: (_keys, cb) => { if (cb) cb(); },
        },
      },
      runtime: {
        getManifest: () => ({ version: "1.1.0" }),
        sendMessage: () => Promise.resolve(),
        onMessage: { addListener: () => {} },
        onInstalled: { addListener: () => {} },
        onStartup: { addListener: () => {} },
      },
      tabs: {
        query: (_q, cb) => cb([]),
        onUpdated: { addListener: () => {} },
        onActivated: { addListener: () => {} },
        onRemoved: { addListener: () => {} },
      },
      windows: {
        getLastFocused: (_o, cb) => cb({ focused: false }),
        onFocusChanged: { addListener: () => {} },
        onRemoved: { addListener: () => {} },
      },
      webNavigation: {
        onBeforeNavigate: { addListener: () => {} },
        onCommitted: { addListener: () => {} },
        onHistoryStateUpdated: { addListener: () => {} },
      },
      alarms: {
        create: () => {},
        onAlarm: { addListener: () => {} },
      },
      action: {
        setBadgeText: () => {},
        setBadgeBackgroundColor: () => {},
      },
      extension: {
        isAllowedIncognitoAccess: (cb) => cb(true),
      },
    },
  };
  ctx.globalThis = ctx;
  ctx.self = ctx;

  vm.runInNewContext(fs.readFileSync(bgPath, "utf8"), ctx);
  await new Promise((r) => setTimeout(r, 30));

  // 1. Discovered 5545 when 4545 was down
  assert.strictEqual(stored.chronosServerUrl, "http://127.0.0.1:5545", bgPath + " should persist 5545");
  requestedUrls.length = 0;

  // 2. Subsequent chronosFetch uses 5545 directly without probing 4545
  const r1 = await ctx.chronosFetch("http://127.0.0.1:4545/api/focus-filters");
  assert.strictEqual(r1.ok, true);
  assert.deepStrictEqual(
    requestedUrls.filter((u) => !u.includes("/api/debug/")),
    ["http://127.0.0.1:5545/api/focus-filters"]
  );

  // 3. When 5545 drops and 4545 comes up, falls back to 4545 and remembers it
  activePorts = new Set([4545]);
  requestedUrls.length = 0;
  const r2 = await ctx.chronosFetch("http://127.0.0.1:5545/api/status");
  assert.strictEqual(r2.ok, true);
  assert.strictEqual(stored.chronosServerUrl, "http://127.0.0.1:4545", bgPath + " should recover to 4545");
  assert.deepStrictEqual(
    requestedUrls.filter((u) => !u.includes("/api/debug/")),
    [
      "http://127.0.0.1:5545/api/status",
      "http://127.0.0.1:4545/api/status",
    ]
  );
}

(async () => {
  await testExtension("chronos_extension/background.js");
  await testExtension("chronos_extension_firefox/background.js");
  console.log("EXT_DISCOVERY_OK");
  process.exit(0);
})();
''';
    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
    expect(res.stdout.toString(), contains('EXT_DISCOVERY_OK'));
  });

  test('BP-a & EXT-W5: Chrome and Firefox extensions send host in site=, rule in rule=, hydrate before block, and stay in sync', () async {
    expect(
      File('chronos_extension/content.js').readAsStringSync(),
      equals(File('chronos_extension_firefox/content.js').readAsStringSync()),
      reason: 'Chrome and Firefox content.js must remain in sync',
    );
    const script = r'''
const fs = require("fs");
const vm = require("vm");
const assert = require("assert");

async function testExtensionBlockUrls(bgPath, contentPath) {
  let navBeforeCb = null;
  let tabUpdatedCb = null;
  let onMsgCb = null;
  const tabUpdates = [];
  let hydrateCb = null;

  const bgCtx = {
    console,
    URL,
    URLSearchParams,
    TextDecoder,
    AbortController,
    setTimeout,
    clearTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    importScripts: () => {},
    ChronosFocusCore: {
      buildFocusCss: () => "",
      normalizeDomain: (d) => d,
      matchUrl: () => false,
      getRedirectTarget: () => null,
    },
    navigator: { userAgent: "Mozilla/5.0 Edg/131.0.0.0", userAgentData: { brands: [] } },
    fetch: async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        sites: [
          {
            entityId: "parental_win",
            displayName: "Parental Win",
            targetType: "GROUP",
            pattern: JSON.stringify({ sites: ["example.com", "reddit.com"] }),
            isBlocked: true,
            remainingSeconds: 0,
          },
        ],
      }),
      body: null,
    }),
    chrome: {
      storage: {
        local: {
          get: (_keys, cb) => {
            hydrateCb = () =>
              cb({
                chronosServerUrl: "http://127.0.0.1:5545",
                cachedSites: [
                  {
                    entityId: "parental_win",
                    displayName: "Parental Win",
                    targetType: "GROUP",
                    pattern: JSON.stringify({ sites: ["example.com", "reddit.com"] }),
                    isBlocked: true,
                    remainingSeconds: 0,
                  },
                ],
                isConnected: true,
              });
          },
          set: (_obj, cb) => { if (cb) cb(); },
        },
        session: {
          get: (_keys, cb) => cb({}),
          set: (_obj, cb) => { if (cb) cb(); },
          remove: (_keys, cb) => { if (cb) cb(); },
        },
      },
      runtime: {
        getManifest: () => ({ version: "1.1.200" }),
        sendMessage: () => Promise.resolve(),
        onMessage: { addListener: (fn) => { onMsgCb = fn; } },
        onInstalled: { addListener: () => {} },
        onStartup: { addListener: () => {} },
      },
      tabs: {
        query: (_q, cb) => cb([]),
        update: (tabId, props) => {
          tabUpdates.push({ tabId, url: props.url });
          return Promise.resolve();
        },
        onUpdated: { addListener: (fn) => { tabUpdatedCb = fn; } },
        onActivated: { addListener: () => {} },
        onRemoved: { addListener: () => {} },
      },
      windows: {
        getLastFocused: (_o, cb) => cb({ focused: false }),
        onFocusChanged: { addListener: () => {} },
        onRemoved: { addListener: () => {} },
      },
      webNavigation: {
        onBeforeNavigate: { addListener: (fn) => { navBeforeCb = fn; } },
        onCommitted: { addListener: () => {} },
        onHistoryStateUpdated: { addListener: () => {} },
      },
      alarms: {
        create: () => {},
        onAlarm: { addListener: () => {} },
      },
      action: {
        setBadgeText: () => {},
        setBadgeBackgroundColor: () => {},
      },
      extension: {
        isAllowedIncognitoAccess: (cb) => cb(true),
      },
    },
  };
  bgCtx.globalThis = bgCtx;
  bgCtx.self = bgCtx;
  vm.runInNewContext(fs.readFileSync(bgPath, "utf8"), bgCtx);

  // Cold wake-up: navigation arrives before storage.local.get callback runs
  navBeforeCb({ frameId: 0, tabId: 42, url: "https://www.example.com/path" });
  hydrateCb();
  await new Promise((r) => setTimeout(r, 30));

  // Immediate duplicate tabs.onUpdated for the same navigation must be deduplicated
  tabUpdatedCb(42, { url: "https://www.example.com/path" }, { id: 42, url: "https://www.example.com/path", title: "Example" });
  await new Promise((r) => setTimeout(r, 20));

  assert.strictEqual(tabUpdates.length, 1, bgPath + " should issue single deduplicated redirect");
  const parsed = new URL(tabUpdates[0].url);
  assert.strictEqual(parsed.pathname, "/blocked");
  assert.strictEqual(parsed.searchParams.get("entity"), "parental_win");
  assert.strictEqual(parsed.searchParams.get("site"), "example.com");
  assert.strictEqual(parsed.searchParams.get("rule"), "Parental Win");
  assert.strictEqual(parsed.searchParams.get("url"), "https://www.example.com/path");

  // content.js CHECK_URL redirect also puts host in site= and rule name in rule=
  const replacedUrls = [];
  const winObj = {
    location: {
      href: "https://www.reddit.com/r/all",
      hostname: "www.reddit.com",
      pathname: "/r/all",
      origin: "https://www.reddit.com",
      protocol: "https:",
      host: "www.reddit.com",
      replace: (u) => replacedUrls.push(u),
    },
    hasFocus: () => true,
    addEventListener: () => {},
    removeEventListener: () => {},
    MutationObserver: class { observe() {} disconnect() {} },
  };
  winObj.top = winObj;
  winObj.self = winObj;
  const cCtx = {
    console,
    URL,
    URLSearchParams,
    setTimeout,
    clearTimeout,
    setInterval: () => 0,
    clearInterval: () => {},
    requestAnimationFrame: () => 0,
    window: winObj,
    document: {
      visibilityState: "visible",
      title: "reddit: the front page",
      hasFocus: () => true,
      documentElement: null,
      head: null,
      body: null,
      getElementById: () => null,
      addEventListener: () => {},
    },
    ChronosFocusCore: null,
    ChronosHudPanel: null,
    chrome: {
      runtime: {
        lastError: null,
        sendMessage: (msg, cb) => {
          onMsgCb(msg, { tab: { id: 99 } }, cb);
        },
        onMessage: { addListener: () => {} },
      },
    },
  };
  cCtx.globalThis = cCtx;
  vm.runInNewContext(fs.readFileSync(contentPath, "utf8"), cCtx);
  await new Promise((r) => setTimeout(r, 30));

  assert.strictEqual(replacedUrls.length, 1, contentPath + " should redirect blocked page");
  const cParsed = new URL(replacedUrls[0]);
  assert.strictEqual(cParsed.pathname, "/blocked");
  assert.strictEqual(cParsed.searchParams.get("entity"), "parental_win");
  assert.strictEqual(cParsed.searchParams.get("site"), "reddit.com");
  assert.strictEqual(cParsed.searchParams.get("rule"), "Parental Win");
  assert.strictEqual(cParsed.searchParams.get("url"), "https://www.reddit.com/r/all");
}

(async () => {
  await testExtensionBlockUrls("chronos_extension/background.js", "chronos_extension/content.js");
  await testExtensionBlockUrls("chronos_extension_firefox/background.js", "chronos_extension_firefox/content.js");
  console.log("BP_A_EXT_OK");
  process.exit(0);
})();
''';
    final res = await Process.run('node', ['-e', script]);
    expect(res.exitCode, equals(0), reason: 'stderr: ${res.stderr}\nstdout: ${res.stdout}');
    expect(res.stdout.toString(), contains('BP_A_EXT_OK'));
  });
}

class _FakeWinBrowsers extends WindowsPlatformServices {
  _FakeWinBrowsers(this._browsers);
  final List<DetectedBrowser> _browsers;

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async =>
      _browsers;
}
