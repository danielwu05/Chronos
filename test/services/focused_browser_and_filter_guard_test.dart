import 'dart:async';
import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/services/focused_browser_policy.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/filter_guard_block_view.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class FakeFocusedWebViewAdapter implements FocusedBrowserWebViewAdapter {
  final List<String> loadedUrls = <String>[];
  final List<String> executedScripts = <String>[];
  int goBackCalls = 0;
  int reloadCalls = 0;
  bool canGoBackValue = false;

  void Function(String url)? _onPageStarted;
  void Function(String url)? _onPageFinished;
  void Function(String url)? _onUrlChange;
  FutureOr<bool> Function(String url)? _onNavigationRequest;

  @override
  void attach({
    required void Function(String url) onPageStarted,
    required void Function(String url) onPageFinished,
    required void Function(String url) onUrlChange,
    required FutureOr<bool> Function(String url) onNavigationRequest,
    void Function(String message)? onYoutubeClassifyMessage,
  }) {
    _onPageStarted = onPageStarted;
    _onPageFinished = onPageFinished;
    _onUrlChange = onUrlChange;
    _onNavigationRequest = onNavigationRequest;
  }

  @override
  Future<void> loadUrl(String url) async {
    loadedUrls.add(url);
    _onPageStarted?.call(url);
    _onPageFinished?.call(url);
  }

  @override
  Future<void> runJavaScript(String script) async {
    executedScripts.add(script);
  }

  @override
  Future<bool> canGoBack() async => canGoBackValue;

  @override
  Future<void> goBack() async {
    goBackCalls++;
  }

  @override
  Future<void> reload() async {
    reloadCalls++;
  }

  @override
  Widget buildView({Key? key}) => SizedBox(key: key ?? const Key('fake_webview'));

  Future<bool> simulateNavigationRequest(String url) async {
    if (_onNavigationRequest == null) return true;
    return await _onNavigationRequest!(url);
  }

  void simulatePageStartAndFinish(String url) {
    _onPageStarted?.call(url);
    _onPageFinished?.call(url);
  }

  void simulateSpaUrlChange(String url) {
    _onUrlChange?.call(url);
  }
}

FocusFiltersDto _filters({
  bool ytShorts = true,
  bool igReels = false,
  bool ttFeed = false,
}) {
  return FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: ytShorts,
    ytBlockPlayables: false,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: false,
    ytShowOnlyTypes: const [],
    igBlockReels: igReels,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: ttFeed,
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
    hudHideToEye: true,
    hudScale: 1.0,
    launcherFilterEnabled: false,
    launcherBlockedTags: const [],
    launcherBlockedNames: const [],
  );
}

ForegroundDecisionDto _allowedDecision(String identity, {int remaining = 30}) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: false,
    isWhitelisted: false,
    matchedEntityId: 'site_$identity',
    displayName: identity,
    reason: '',
    customReason: null,
    secondsUntilUnlock: null,
    remainingSeconds: remaining,
    dailyQuotaSeconds: 60,
    consumedSeconds: 60 - remaining,
    breathSeconds: 0,
    requiresBreath: false,
    breathGraceUntilUtc: null,
  );
}

ForegroundDecisionDto _blockedDecision(String identity, {String reason = 'quota'}) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: true,
    isWhitelisted: false,
    matchedEntityId: 'site_$identity',
    displayName: identity,
    reason: reason,
    customReason: null,
    secondsUntilUnlock: 3600,
    remainingSeconds: 0,
    dailyQuotaSeconds: 60,
    consumedSeconds: 60,
    breathSeconds: 0,
    requiresBreath: false,
    breathGraceUntilUtc: null,
  );
}

Widget _wrapApp(Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('case 13: navigation stays inside for same service + subdomains + login domains, opens external for others', () {
    final youtube = FocusedBrowserPolicy.serviceById('youtube')!;
    final instagram = FocusedBrowserPolicy.serviceById('instagram')!;
    final xSvc = FocusedBrowserPolicy.serviceById('x')!;
    final reddit = FocusedBrowserPolicy.serviceById('reddit')!;

    // Same network + subdomains stay inside
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('https://m.youtube.com/watch?v=123'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('https://youtu.be/abc'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: xSvc,
        uri: Uri.parse('https://mobile.twitter.com/home'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: reddit,
        uri: Uri.parse('https://old.reddit.com/r/programming'),
      ),
      FocusedNavigationAction.allowInside,
    );

    // Login domains stay inside (accounts.google.com, Instagram/Facebook login)
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('https://accounts.google.com/v3/signin/identifier'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: instagram,
        uri: Uri.parse('https://www.instagram.com/accounts/login/'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: instagram,
        uri: Uri.parse('https://m.facebook.com/login.php'),
      ),
      FocusedNavigationAction.allowInside,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: instagram,
        uri: Uri.parse('https://www.facebook.com/v18.0/dialog/oauth?client_id=1'),
      ),
      FocusedNavigationAction.allowInside,
    );

    // Local /blocked page stays inside
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('http://127.0.0.1:4545/blocked?entity=site_yt'),
      ),
      FocusedNavigationAction.allowInside,
    );

    // External domains open outside (even google.com search, or another social network)
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('https://example.com/article'),
      ),
      FocusedNavigationAction.openExternal,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('https://www.google.com/search?q=flutter'),
      ),
      FocusedNavigationAction.openExternal,
    );
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: instagram,
        uri: Uri.parse('https://www.youtube.com/watch?v=123'),
      ),
      FocusedNavigationAction.openExternal,
    );

    // Native deep-link schemes must be blocked from opening external native app
    expect(
      FocusedBrowserPolicy.classifyNavigation(
        service: youtube,
        uri: Uri.parse('vnd.youtube://watch?v=123'),
      ),
      FocusedNavigationAction.blockScheme,
    );
  });

  testWidgets('case 14: focus_filters_core.js injected on every new page and on SPA URL change', (tester) async {
    final adapter = FakeFocusedWebViewAdapter();
    final externalOpened = <String>[];
    final realCoreJs = File('chronos_extension/focus_filters_core.js').readAsStringSync();

    await tester.pumpWidget(
      _wrapApp(
        FocusedBrowserScreen(
          initialServiceId: 'youtube',
          webViewFactory: (_) => adapter,
          loadCoreJsFn: () async => realCoreJs,
          getFocusFiltersFn: () async => _filters(ytShorts: true),
          evaluateForegroundFn: (id) async => _allowedDecision(id),
          recordUsageIntervalFn: (_, _, _) async => true,
          getAdultFilterFn: () => AdultFilterDto(
            enabled: false,
            useDomainList: false,
            safeSearch: false,
            logAttempts: false,
            allowlist: const [],
            dnsProtection: false,
            dnsProvider: 'cleanbrowsing',
            imageAi: false,
            screenAi: false,
            screenMode: 'fast',
            screenSensitivity: 'balanced',
            screenThresholdPorn: 0.8,
            screenThresholdHentai: 0.8,
            screenThresholdSexy: 0.9,
            screenThresholdCombined: 0.8,
            parentalForced: false,
            domainListSize: 0,
          ),
          openExternalUrlFn: (url) async {
            externalOpened.add(url);
            return true;
          },
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Initial page load injects real focus_filters_core.js + SPA hooks + filter state
    expect(adapter.loadedUrls, ['https://www.youtube.com']);
    expect(adapter.executedScripts.length, greaterThanOrEqualTo(1));
    final initialScript = adapter.executedScripts.join('\n');
    expect(initialScript, contains('ChronosFocusCore'));
    expect(initialScript, contains('ytBlockShorts'));
    expect(initialScript, contains('pushState'));
    expect(initialScript, contains('yt-navigate-finish'));

    final countAfterFirstPage = adapter.executedScripts.length;

    // New page navigation re-injects
    adapter.simulatePageStartAndFinish('https://www.youtube.com/watch?v=xyz');
    await tester.pump();
    expect(adapter.executedScripts.length, greaterThan(countAfterFirstPage));

    final countAfterSecondPage = adapter.executedScripts.length;

    // SPA navigation (e.g. YouTube opening /shorts/abc via history.pushState without reload)
    adapter.simulateSpaUrlChange('https://www.youtube.com/shorts/abc');
    await tester.pump();
    expect(
      adapter.executedScripts.length,
      greaterThan(countAfterSecondPage),
      reason: 'SPA route change must re-apply focus_filters_core.js',
    );

    // Out-of-service link delegates to external browser and rejects in-WebView navigation
    final allowExternalInWebView = await adapter.simulateNavigationRequest('https://example.com/news');
    expect(allowExternalInWebView, isFalse);
    expect(externalOpened, ['https://example.com/news']);
  });

  testWidgets('case 15: usage time inside Focused Browser counts on site rule and shows native block view when quota ends', (tester) async {
    final adapter = FakeFocusedWebViewAdapter();
    final recorded = <({String id, int start, int end})>[];
    var ticksLeft = 2;
    var clock = DateTime(2026, 12, 2, 12, 0, 0);

    await tester.pumpWidget(
      _wrapApp(
        FocusedBrowserScreen(
          initialServiceId: 'youtube',
          webViewFactory: (_) => adapter,
          loadCoreJsFn: () async => 'window.ChronosFocusCore={normalizeFilters:f=>f,buildFocusCss:()=>"",getRedirectTarget:()=>null,syncHtmlAttributes:()=>{},pauseBlockedMedia:()=>0};',
          getFocusFiltersFn: () async => _filters(ytShorts: true),
          evaluateForegroundFn: (id) async {
            if (ticksLeft <= 0) {
              return _blockedDecision(id, reason: 'quota');
            }
            return _allowedDecision(id, remaining: ticksLeft);
          },
          recordUsageIntervalFn: (id, start, end) async {
            recorded.add((id: id, start: start, end: end));
            ticksLeft--;
            return true;
          },
          getAdultFilterFn: () => AdultFilterDto(
            enabled: false,
            useDomainList: false,
            safeSearch: false,
            logAttempts: false,
            allowlist: const [],
            dnsProtection: false,
            dnsProvider: 'cleanbrowsing',
            imageAi: false,
            screenAi: false,
            screenMode: 'fast',
            screenSensitivity: 'balanced',
            screenThresholdPorn: 0.8,
            screenThresholdHentai: 0.8,
            screenThresholdSexy: 0.9,
            screenThresholdCombined: 0.8,
            parentalForced: false,
            domainListSize: 0,
          ),
          openExternalUrlFn: (_) async => true,
          nowFn: () => clock,
          tickInterval: const Duration(seconds: 1),
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Tick 1: 1s recorded, quota still left (1s)
    clock = clock.add(const Duration(seconds: 1));
    await tester.pump(const Duration(seconds: 1));
    expect(recorded.length, 1);
    expect(recorded.first.id, 'youtube.com');
    expect(find.byKey(const ValueKey('focused_browser_block_view')), findsNothing);
    expect(adapter.loadedUrls.any((u) => u.contains('/blocked')), isFalse);

    // Tick 2: quota reaches 0 -> native block view replaces WebView (without cleartext /blocked)
    clock = clock.add(const Duration(seconds: 1));
    await tester.pump(const Duration(seconds: 1));
    await tester.pump();
    expect(recorded.length, 2);
    expect(
      find.byKey(const ValueKey('focused_browser_block_view')),
      findsOneWidget,
      reason: 'Exhausting quota while page is open must show native block view',
    );
    expect(adapter.loadedUrls.any((u) => u.contains('/blocked')), isFalse);

    // Tick 3: already blocked -> no more usage recorded
    clock = clock.add(const Duration(seconds: 1));
    await tester.pump(const Duration(seconds: 1));
    expect(recorded.length, 2);
  });

  testWidgets('case 16: native app block prompt button opens the exact service card even with multiple services active', (tester) async {
    final openedServices = <String>[];

    // Guard for Instagram while YouTube, Instagram and TikTok filters are active
    await tester.pumpWidget(
      _wrapApp(
        FilterGuardBlockPrompt(
          serviceId: 'instagram',
          serviceName: 'Instagram',
          activeServiceIds: const ['youtube', 'instagram', 'tiktok'],
          isAndroidOverride: true,
          onOpenFocusedBrowser: (svcId) => openedServices.add(svcId),
          onDismiss: () {},
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.textContaining('Instagram'), findsWidgets);
    await tester.tap(find.byKey(const ValueKey('filter_guard_open_focused_browser')));
    await tester.pump();
    expect(openedServices, ['instagram']);

    // Guard for TikTok -> opens TikTok card specifically
    await tester.pumpWidget(
      _wrapApp(
        FilterGuardBlockPrompt(
          serviceId: 'tiktok',
          serviceName: 'TikTok',
          activeServiceIds: const ['youtube', 'instagram', 'tiktok'],
          isAndroidOverride: true,
          onOpenFocusedBrowser: (svcId) => openedServices.add(svcId),
          onDismiss: () {},
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.byKey(const ValueKey('filter_guard_open_focused_browser')));
    await tester.pump();
    expect(openedServices, ['instagram', 'tiktok']);
  });

  FocusedBrowserScreen makeFocusedBrowser({
    String? initialServiceId,
    ValueNotifier<String?>? externalServiceNotifier,
    required FocusedBrowserWebViewAdapter Function(FocusedServiceSpec) webViewFactory,
  }) {
    return FocusedBrowserScreen(
      initialServiceId: initialServiceId,
      externalServiceNotifier: externalServiceNotifier,
      webViewFactory: webViewFactory,
      loadCoreJsFn: () async =>
          'window.ChronosFocusCore={normalizeFilters:f=>f,buildFocusCss:()=>"",getRedirectTarget:()=>null,syncHtmlAttributes:()=>{},pauseBlockedMedia:()=>0};',
      getFocusFiltersFn: () async => _filters(ytShorts: true),
      evaluateForegroundFn: (id) async => _allowedDecision(id),
      recordUsageIntervalFn: (_, _, _) async => true,
      getAdultFilterFn: () => AdultFilterDto(
        enabled: false,
        useDomainList: false,
        safeSearch: false,
        logAttempts: false,
        allowlist: const [],
        dnsProtection: false,
        dnsProvider: 'cleanbrowsing',
        imageAi: false,
        screenAi: false,
        screenMode: 'fast',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.8,
        screenThresholdHentai: 0.8,
        screenThresholdSexy: 0.9,
        screenThresholdCombined: 0.8,
        parentalForced: false,
        domainListSize: 0,
      ),
      openExternalUrlFn: (_) async => true,
    );
  }

  testWidgets(
    'case 17: FG-3 back navigation with history goes back in webview, without history exits to grid and then to app',
    (tester) async {
      final adapter = FakeFocusedWebViewAdapter();
      final navKey = GlobalKey<NavigatorState>();

      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: navKey,
          locale: const Locale('pt'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: const Scaffold(body: Center(child: Text('HOME_SCREEN'))),
        ),
      );
      await tester.pumpAndSettle();

      unawaited(
        navKey.currentState!.push(
          MaterialPageRoute<void>(
            builder: (_) => makeFocusedBrowser(
              initialServiceId: 'youtube',
              webViewFactory: (_) => adapter,
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      // With WebView history: toolbar back and system back both go back in WebView.
      adapter.canGoBackValue = true;
      await tester.tap(find.byIcon(Icons.arrow_back_rounded));
      await tester.pumpAndSettle();
      expect(adapter.goBackCalls, 1);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(adapter.goBackCalls, 2);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      // Without WebView history (service home page): toolbar back exits to the service grid.
      adapter.canGoBackValue = false;
      await tester.tap(find.byIcon(Icons.arrow_back_rounded));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsNothing);
      expect(find.text('YouTube'), findsOneWidget);

      // Re-enter YouTube from the grid, then press system back with no history -> exits to grid.
      await tester.tap(find.text('YouTube'));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsNothing);
      expect(find.text('YouTube'), findsOneWidget);

      // From the grid, system back pops FocusedBrowserScreen back to the app home screen.
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('HOME_SCREEN'), findsOneWidget);
    },
  );

  testWidgets(
    'case 18: FG-3 launch coordinator opens service once from alert, closes back to normal screen, and does not reopen on resume',
    (tester) async {
      final adapter = FakeFocusedWebViewAdapter();
      final navKey = GlobalKey<NavigatorState>();
      final pendingQueue = <String?>['youtube'];
      final coordinator = FocusedBrowserLaunchCoordinator(
        consumePendingFn: () async =>
            pendingQueue.isNotEmpty ? pendingQueue.removeAt(0) : null,
        screenBuilder: (serviceId, notifier) => makeFocusedBrowser(
          initialServiceId: serviceId,
          externalServiceNotifier: notifier,
          webViewFactory: (_) => adapter,
        ),
      );

      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: navKey,
          locale: const Locale('pt'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: const Scaffold(body: Center(child: Text('HOME_SCREEN'))),
        ),
      );
      await tester.pumpAndSettle();

      // Alert opens YouTube once.
      await coordinator.checkPending(navKey.currentState!);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      // User exits WebView -> grid -> app home.
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('HOME_SCREEN'), findsOneWidget);

      // Reopening Chronos from launcher icon triggers resume check: must stay on HOME_SCREEN.
      await coordinator.checkPending(navKey.currentState!);
      await tester.pumpAndSettle();
      expect(find.text('HOME_SCREEN'), findsOneWidget);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsNothing);
    },
  );

  testWidgets(
    'case 19: FG-3 launch coordinator switches to the latest service when two alerts arrive in a row',
    (tester) async {
      final adapters = <String, FakeFocusedWebViewAdapter>{};
      final navKey = GlobalKey<NavigatorState>();
      final pendingQueue = <String?>['youtube', 'instagram'];
      final coordinator = FocusedBrowserLaunchCoordinator(
        consumePendingFn: () async =>
            pendingQueue.isNotEmpty ? pendingQueue.removeAt(0) : null,
        screenBuilder: (serviceId, notifier) => makeFocusedBrowser(
          initialServiceId: serviceId,
          externalServiceNotifier: notifier,
          webViewFactory: (spec) => adapters.putIfAbsent(
            spec.id,
            () => FakeFocusedWebViewAdapter(),
          ),
        ),
      );

      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: navKey,
          locale: const Locale('pt'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: const Scaffold(body: Center(child: Text('HOME_SCREEN'))),
        ),
      );
      await tester.pumpAndSettle();

      // First alert opens YouTube.
      await coordinator.checkPending(navKey.currentState!);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);

      // Second alert arrives while FocusedBrowserScreen is still open -> switches to Instagram.
      await coordinator.checkPending(navKey.currentState!);
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_webview_instagram')), findsOneWidget);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsNothing);

      // Exiting Instagram goes to grid -> home (only ONE FocusedBrowserScreen on stack, not YouTube underneath).
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();
      expect(find.text('HOME_SCREEN'), findsOneWidget);
    },
  );
}
