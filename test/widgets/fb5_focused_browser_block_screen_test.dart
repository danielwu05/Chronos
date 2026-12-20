import 'dart:async';
import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _FakeAdapter implements FocusedBrowserWebViewAdapter {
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

  void simulatePageStartAndFinish(String url) {
    _onPageStarted?.call(url);
    _onPageFinished?.call(url);
  }

  void simulateSpaUrlChange(String url) {
    _onUrlChange?.call(url);
  }

  Future<bool> simulateNavigationRequest(String url) async {
    if (_onNavigationRequest == null) return true;
    return await _onNavigationRequest!(url);
  }
}

class _Fb6RustClockFakeApi extends FakeRustLibApi {
  final int wallNowUtc;
  final int midnightUtc;
  int devTimeOffsetSecs = 0;
  final List<int?> receivedNowUtcValues = <int?>[];

  _Fb6RustClockFakeApi({
    required this.wallNowUtc,
    required this.midnightUtc,
  });

  int get effectiveNowUtc => wallNowUtc + devTimeOffsetSecs;

  @override
  Future<ActionFeedback> crateApiSimpleDevAdvanceDay() async {
    devTimeOffsetSecs += 86400;
    return const ActionFeedback(
      success: true,
      message: 'Dia avançado.',
    );
  }

  @override
  Future<ForegroundDecisionDto> crateApiSimpleEvaluateForeground({
    required String identity,
    PlatformInt64? nowUtc,
  }) async {
    final overrideSecs = nowUtc?.toInt();
    receivedNowUtcValues.add(overrideSecs);
    final evalNow = overrideSecs ?? effectiveNowUtc;
    final blocked = evalNow < midnightUtc;
    if (blocked) {
      return ForegroundDecisionDto(
        identity: identity,
        isBlocked: true,
        isWhitelisted: false,
        matchedEntityId: 'group_pos_reset',
        displayName: 'Pos Reset',
        reason: 'quota',
        customReason: null,
        secondsUntilUnlock: PlatformInt64Util.from(midnightUtc - evalNow),
        remainingSeconds: PlatformInt64Util.from(0),
        dailyQuotaSeconds: PlatformInt64Util.from(1800),
        consumedSeconds: PlatformInt64Util.from(1800),
        breathSeconds: PlatformInt64Util.from(0),
        requiresBreath: false,
        breathGraceUntilUtc: null,
      );
    }
    return ForegroundDecisionDto(
      identity: identity,
      isBlocked: false,
      isWhitelisted: false,
      matchedEntityId: 'group_pos_reset',
      displayName: 'Pos Reset',
      reason: '',
      customReason: null,
      secondsUntilUnlock: null,
      remainingSeconds: PlatformInt64Util.from(1800),
      dailyQuotaSeconds: PlatformInt64Util.from(1800),
      consumedSeconds: PlatformInt64Util.from(0),
      breathSeconds: PlatformInt64Util.from(0),
      requiresBreath: false,
      breathGraceUntilUtc: null,
    );
  }

  @override
  Future<bool> crateApiSimpleRecordUsageInterval({
    required String identity,
    required PlatformInt64 startUtc,
    required PlatformInt64 endUtc,
  }) async =>
      true;
}

FocusFiltersDto _filters() {
  return const FocusFiltersDto(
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
    hudHideToEye: true,
    hudScale: 1.0,
    launcherFilterEnabled: false,
    launcherBlockedTags: [],
    launcherBlockedNames: [],
  );
}

AdultFilterDto _disabledAdultFilter() {
  return const AdultFilterDto(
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
    screenSensitivity: 'balanced',
    screenThresholdPorn: 0.8,
    screenThresholdHentai: 0.8,
    screenThresholdSexy: 0.9,
    screenThresholdCombined: 0.8,
    parentalForced: false,
    domainListSize: 0,
  );
}

ForegroundDecisionDto _blockedDecision(
  String identity, {
  String displayName = 'Pos Reset',
  String reason = 'quota',
  String? customReason,
  int? secondsUntilUnlock = 3600,
}) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: true,
    isWhitelisted: false,
    matchedEntityId: 'group_pos_reset',
    displayName: displayName,
    reason: reason,
    customReason: customReason,
    secondsUntilUnlock:
        secondsUntilUnlock != null ? PlatformInt64Util.from(secondsUntilUnlock) : null,
    remainingSeconds: PlatformInt64Util.from(0),
    dailyQuotaSeconds: PlatformInt64Util.from(1800),
    consumedSeconds: PlatformInt64Util.from(1800),
    breathSeconds: PlatformInt64Util.from(0),
    requiresBreath: false,
    breathGraceUntilUtc: null,
  );
}

ForegroundDecisionDto _allowedDecision(String identity) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: false,
    isWhitelisted: false,
    matchedEntityId: 'group_pos_reset',
    displayName: 'Pos Reset',
    reason: '',
    customReason: null,
    secondsUntilUnlock: null,
    remainingSeconds: PlatformInt64Util.from(1800),
    dailyQuotaSeconds: PlatformInt64Util.from(1800),
    consumedSeconds: PlatformInt64Util.from(0),
    breathSeconds: PlatformInt64Util.from(0),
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

  testWidgets(
    'FB-5 (a): exhausted quota shows native Chronos block screen without navigating WebView to cleartext /blocked',
    (tester) async {
      final adapter = _FakeAdapter();

      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'youtube',
            webViewFactory: (_) => adapter,
            loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
            getFocusFiltersFn: () async => _filters(),
            evaluateForegroundFn: (id) async => _blockedDecision(
              id,
              displayName: 'Pos Reset',
              reason: 'quota',
              customReason: 'Estudar primeiro',
              secondsUntilUnlock: 3600,
            ),
            recordUsageIntervalFn: (_, _, _) async => true,
            getAdultFilterFn: _disabledAdultFilter,
            openExternalUrlFn: (_) async => true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsNothing);
      expect(find.text('CHRONOS • BLOQUEADO'), findsOneWidget);
      expect(find.text('Pos Reset'), findsOneWidget);
      expect(find.textContaining('O limite de tempo de hoje acabou.'), findsOneWidget);
      expect(find.textContaining('Estudar primeiro'), findsOneWidget);
      expect(find.text('Libera em 1h'), findsOneWidget);
      expect(
        find.byKey(const ValueKey('focused_browser_blocked_back_button')),
        findsOneWidget,
      );
      expect(find.text('Entendi, voltar'), findsOneWidget);
      expect(adapter.loadedUrls, isEmpty);
    },
  );

  testWidgets(
    'FB-5 (b): "Entendi, voltar" and system back from block screen return to service grid',
    (tester) async {
      final adapter = _FakeAdapter()..canGoBackValue = true;

      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'youtube',
            webViewFactory: (_) => adapter,
            loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
            getFocusFiltersFn: () async => _filters(),
            evaluateForegroundFn: (id) async => _blockedDecision(id),
            recordUsageIntervalFn: (_, _, _) async => true,
            getAdultFilterFn: _disabledAdultFilter,
            openExternalUrlFn: (_) async => true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('focused_browser_blocked_back_button')));
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsNothing);
      expect(find.byKey(const ValueKey('focused_service_card_youtube')), findsOneWidget);

      // Re-open YouTube while still blocked -> system back also returns to grid instead of adapter.goBack().
      await tester.tap(find.byKey(const ValueKey('focused_service_card_youtube')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);

      await tester.binding.handlePopRoute();
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_service_card_youtube')), findsOneWidget);
      expect(adapter.goBackCalls, 0);
    },
  );

  testWidgets(
    'FB-5 (c): cleartext HTTP is never allowed for other hosts in Android config nor loaded by FocusedBrowser',
    (tester) async {
      for (final manifestPath in const <String>[
        'android/app/src/main/AndroidManifest.xml',
        'android/app/src/debug/AndroidManifest.xml',
        'android/app/src/profile/AndroidManifest.xml',
      ]) {
        final manifest = File(manifestPath).readAsStringSync();
        expect(
          manifest,
          isNot(contains('usesCleartextTraffic="true"')),
          reason: '$manifestPath must not enable global cleartext traffic',
        );
      }

      final nscFile = File('android/app/src/main/res/xml/network_security_config.xml');
      if (nscFile.existsSync()) {
        final xml = nscFile.readAsStringSync();
        expect(xml, contains('cleartextTrafficPermitted="false"'));
        final domainMatches = RegExp(
          r'<domain\b[^>]*>([^<]+)</domain>',
          caseSensitive: false,
        ).allMatches(xml);
        for (final match in domainMatches) {
          final host = match.group(1)!.trim().toLowerCase();
          expect(
            host == '127.0.0.1' || host == 'localhost',
            isTrue,
            reason: 'Cleartext must not be permitted for non-loopback host: $host',
          );
        }
      }

      // Also verify mid-session quota exhaustion never loads http://127.0.0.1/blocked in WebView.
      final adapter = _FakeAdapter();
      var blocked = false;
      var clock = DateTime(2026, 12, 2, 12, 0, 0);
      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'youtube',
            webViewFactory: (_) => adapter,
            loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
            getFocusFiltersFn: () async => _filters(),
            evaluateForegroundFn: (id) async =>
                blocked ? _blockedDecision(id) : _allowedDecision(id),
            recordUsageIntervalFn: (_, _, _) async {
              blocked = true;
              return true;
            },
            getAdultFilterFn: _disabledAdultFilter,
            openExternalUrlFn: (_) async => true,
            nowFn: () => clock,
            tickInterval: const Duration(seconds: 1),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(adapter.loadedUrls, ['https://www.youtube.com']);

      clock = clock.add(const Duration(seconds: 1));
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);
      expect(
        adapter.loadedUrls.any((u) => u.startsWith('http://')),
        isFalse,
        reason: 'FocusedBrowser must not load any cleartext http:// URL in WebView',
      );
    },
  );

  testWidgets(
    'FB-5 (d): when quota is freed on a new day, YouTube opens normally',
    (tester) async {
      final adapter = _FakeAdapter();
      var quotaExhausted = true;

      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'youtube',
            webViewFactory: (_) => adapter,
            loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
            getFocusFiltersFn: () async => _filters(),
            evaluateForegroundFn: (id) async =>
                quotaExhausted ? _blockedDecision(id) : _allowedDecision(id),
            recordUsageIntervalFn: (_, _, _) async => true,
            getAdultFilterFn: _disabledAdultFilter,
            openExternalUrlFn: (_) async => true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);
      expect(adapter.loadedUrls, isEmpty);

      await tester.tap(find.byKey(const ValueKey('focused_browser_blocked_back_button')));
      await tester.pumpAndSettle();

      // New day: quota becomes free.
      quotaExhausted = false;
      await tester.tap(find.byKey(const ValueKey('focused_service_card_youtube')));
      await tester.pumpAndSettle();

      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsNothing);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);
      expect(adapter.loadedUrls, ['https://www.youtube.com']);
    },
  );

  testWidgets(
    'FB-6: with dev_time_offset_secs (devAdvanceDay), FocusedBrowser uses the core trusted clock',
    (tester) async {
      final wallNowUtc = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
      final fakeApi = _Fb6RustClockFakeApi(
        wallNowUtc: wallNowUtc,
        midnightUtc: wallNowUtc + 3600,
      );
      RustLib.initMock(api: fakeApi);
      addTearDown(RustLib.dispose);

      final adapters = <_FakeAdapter>[];

      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'youtube',
            webViewFactory: (_) {
              final adapter = _FakeAdapter();
              adapters.add(adapter);
              return adapter;
            },
            loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
            openExternalUrlFn: (_) async => true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Today (before midnight): exhausted quota -> blocked.
      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);
      expect(adapters.last.loadedUrls, isEmpty);

      // Return to service grid, advance day via devAdvanceDay() (sets dev_time_offset_secs),
      // then open YouTube again.
      await tester.tap(find.byKey(const ValueKey('focused_browser_blocked_back_button')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('focused_service_card_youtube')), findsOneWidget);

      final adv = await devAdvanceDay();
      expect(adv.success, isTrue);

      await tester.tap(find.byKey(const ValueKey('focused_service_card_youtube')));
      await tester.pumpAndSettle();

      expect(
        fakeApi.receivedNowUtcValues,
        everyElement(isNull),
        reason: 'FocusedBrowser must let Rust evaluateForeground use trusted_time::now_secs() (with dev_time_offset_secs)',
      );
      expect(find.byKey(const ValueKey('focused_browser_block_view')), findsNothing);
      expect(find.byKey(const ValueKey('focused_webview_youtube')), findsOneWidget);
      expect(adapters.last.loadedUrls, ['https://www.youtube.com']);
    },
  );
}
