import 'dart:async';
import 'dart:convert';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _ChannelFakeAdapter implements FocusedBrowserWebViewAdapter {
  final List<String> loadedUrls = <String>[];
  final List<String> executedScripts = <String>[];

  void Function(String url)? _onPageStarted;
  void Function(String url)? _onPageFinished;
  void Function(String url)? _onUrlChange;
  void Function(String message)? _onYoutubeClassifyMessage;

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
    _onYoutubeClassifyMessage = onYoutubeClassifyMessage;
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
  Future<bool> canGoBack() async => false;

  @override
  Future<void> goBack() async {}

  @override
  Future<void> reload() async {}

  @override
  Widget buildView({Key? key}) => SizedBox(key: key ?? const Key('fake_webview'));

  void simulateChannelMessage(Map<String, dynamic> payload) {
    _onYoutubeClassifyMessage?.call(jsonEncode(payload));
  }

  void simulateRawChannelMessage(String raw) {
    _onYoutubeClassifyMessage?.call(raw);
  }

  void simulatePageStartAndFinish(String url) {
    _onPageStarted?.call(url);
    _onPageFinished?.call(url);
  }

  void simulateSpaUrlChange(String url) {
    _onUrlChange?.call(url);
  }
}

FocusFiltersDto _filters() {
  return const FocusFiltersDto(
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
    ytShowOnlyEnabled: true,
    ytShowOnlyTypes: ['musica'],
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

ForegroundDecisionDto _allowedDecision(String identity) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: false,
    isWhitelisted: false,
    matchedEntityId: 'site_$identity',
    displayName: identity,
    reason: '',
    customReason: null,
    secondsUntilUnlock: null,
    remainingSeconds: 60,
    dailyQuotaSeconds: 120,
    consumedSeconds: 60,
    breathSeconds: 0,
    requiresBreath: false,
    breathGraceUntilUtc: null,
  );
}

AdultFilterDto _adultOff() {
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

  testWidgets('FB-1 r2 widget: canal devolve known:true musica via runJavaScript e known:false para pendente', (tester) async {
    final adapter = _ChannelFakeAdapter();
    await tester.pumpWidget(
      _wrapApp(
        FocusedBrowserScreen(
          initialServiceId: 'youtube',
          webViewFactory: (_) => adapter,
          loadCoreJsFn: () async => 'window.ChronosFocusCore={normalizeFilters:f=>f,buildFocusCss:()=>"",getRedirectTarget:()=>null,syncHtmlAttributes:()=>{},pauseBlockedMedia:()=>0,createYoutubeTypeFilter:()=>({apply:()=>{}})};',
          getFocusFiltersFn: () async => _filters(),
          evaluateForegroundFn: (id) async => _allowedDecision(id),
          recordUsageIntervalFn: (_, _, _) async => true,
          getAdultFilterFn: _adultOff,
          openExternalUrlFn: (_) async => true,
          classifyYoutubeFn: (videoId) {
            if (videoId == 'MusVid12345') return ['musica'];
            return null;
          },
        ),
      ),
    );
    await tester.pumpAndSettle();

    adapter.simulatePageStartAndFinish('https://m.youtube.com/');
    await tester.pump();
    adapter.executedScripts.clear();

    adapter.simulateChannelMessage({
      'requestId': 7,
      'pageGen': 1,
      'pageUrl': 'https://m.youtube.com/',
      'items': [
        {'id': 'MusVid12345', 'videoId': 'MusVid12345'},
        {'id': 'UnkVid12345', 'videoId': 'UnkVid12345'},
      ],
    });
    await tester.pump();

    expect(adapter.executedScripts.length, 1);
    final script = adapter.executedScripts.single;
    expect(script, contains('__chronosOnYoutubeClassifyResult'));
    expect(script, contains('"requestId":7'));
    expect(script, contains('"success":true'));
    expect(script, contains('"id":"MusVid12345"'));
    expect(script, contains('"types":["musica"]'));
    expect(script, contains('"known":true'));
    expect(script, contains('"id":"UnkVid12345"'));
    expect(script, contains('"known":false'));
  });

  testWidgets('FB-1 r2 widget: canal com erro em classifyYoutubeFn ou JSON inválido não quebra e responde success:false', (tester) async {
    final adapter = _ChannelFakeAdapter();
    await tester.pumpWidget(
      _wrapApp(
        FocusedBrowserScreen(
          initialServiceId: 'youtube',
          webViewFactory: (_) => adapter,
          loadCoreJsFn: () async => 'window.ChronosFocusCore={normalizeFilters:f=>f,buildFocusCss:()=>"",getRedirectTarget:()=>null,syncHtmlAttributes:()=>{},pauseBlockedMedia:()=>0};',
          getFocusFiltersFn: () async => _filters(),
          evaluateForegroundFn: (id) async => _allowedDecision(id),
          recordUsageIntervalFn: (_, _, _) async => true,
          getAdultFilterFn: _adultOff,
          openExternalUrlFn: (_) async => true,
          classifyYoutubeFn: (_) => throw StateError('rust classify error'),
        ),
      ),
    );
    await tester.pumpAndSettle();
    adapter.executedScripts.clear();

    adapter.simulateRawChannelMessage('{invalid-json');
    await tester.pump();
    expect(adapter.executedScripts, isEmpty);

    adapter.simulateChannelMessage({
      'requestId': 9,
      'pageGen': 1,
      'pageUrl': 'https://www.youtube.com',
      'items': [
        {'id': 'MusVid12345', 'videoId': 'MusVid12345'},
      ],
    });
    await tester.pump();

    expect(adapter.executedScripts.length, 1);
    final script = adapter.executedScripts.single;
    expect(script, contains('__chronosOnYoutubeClassifyResult'));
    expect(script, contains('"requestId":9'));
    expect(script, contains('"success":false'));
    expect(script, contains('"results":[]'));
  });

  testWidgets('FB-1 r2 widget: resultado que chega depois da troca de página (full ou SPA) é ignorado e mesma URL mantém resposta', (tester) async {
    final adapter = _ChannelFakeAdapter();
    final completers = <Completer<List<String>?>>[];

    await tester.pumpWidget(
      _wrapApp(
        FocusedBrowserScreen(
          initialServiceId: 'youtube',
          webViewFactory: (_) => adapter,
          loadCoreJsFn: () async => 'window.ChronosFocusCore={normalizeFilters:f=>f,buildFocusCss:()=>"",getRedirectTarget:()=>null,syncHtmlAttributes:()=>{},pauseBlockedMedia:()=>0};',
          getFocusFiltersFn: () async => _filters(),
          evaluateForegroundFn: (id) async => _allowedDecision(id),
          recordUsageIntervalFn: (_, _, _) async => true,
          getAdultFilterFn: _adultOff,
          openExternalUrlFn: (_) async => true,
          classifyYoutubeFn: (_) {
            final c = Completer<List<String>?>();
            completers.add(c);
            return c.future;
          },
        ),
      ),
    );
    await tester.pumpAndSettle();

    // Case 1: full navigation before response completes -> ignored
    adapter.simulatePageStartAndFinish('https://m.youtube.com/');
    await tester.pump();
    adapter.executedScripts.clear();

    adapter.simulateChannelMessage({
      'requestId': 1,
      'pageGen': 1,
      'pageUrl': 'https://m.youtube.com/',
      'items': [
        {'id': 'MusVid12345', 'videoId': 'MusVid12345'},
      ],
    });
    await tester.pump();
    expect(completers.length, 1);

    adapter.simulatePageStartAndFinish('https://m.youtube.com/watch?v=OtherVid123');
    await tester.pump();
    adapter.executedScripts.clear();

    completers[0].complete(['musica']);
    await tester.pump();
    expect(
      adapter.executedScripts.where((s) => s.contains('__chronosOnYoutubeClassifyResult')),
      isEmpty,
      reason: 'Resultado que chegou depois de onPageStarted deve ser ignorado',
    );

    // Case 2: SPA URL change to another page before response completes -> ignored
    adapter.simulateChannelMessage({
      'requestId': 2,
      'pageGen': 2,
      'pageUrl': 'https://m.youtube.com/watch?v=OtherVid123',
      'items': [
        {'id': 'MusVid12345', 'videoId': 'MusVid12345'},
      ],
    });
    await tester.pump();
    expect(completers.length, 2);

    adapter.simulateSpaUrlChange('https://m.youtube.com/results?search_query=music');
    await tester.pump();
    adapter.executedScripts.clear();

    completers[1].complete(['musica']);
    await tester.pump();
    expect(
      adapter.executedScripts.where((s) => s.contains('__chronosOnYoutubeClassifyResult')),
      isEmpty,
      reason: 'Resultado que chegou depois de troca SPA de URL deve ser ignorado',
    );

    // Case 3: onUrlChange with the SAME URL does not discard valid in-flight response
    adapter.simulateChannelMessage({
      'requestId': 3,
      'pageGen': 3,
      'pageUrl': 'https://m.youtube.com/results?search_query=music',
      'items': [
        {'id': 'MusVid12345', 'videoId': 'MusVid12345'},
      ],
    });
    await tester.pump();
    expect(completers.length, 3);

    adapter.simulateSpaUrlChange('https://m.youtube.com/results?search_query=music');
    await tester.pump();
    adapter.executedScripts.clear();

    completers[2].complete(['musica']);
    await tester.pump();
    expect(
      adapter.executedScripts.where((s) => s.contains('__chronosOnYoutubeClassifyResult')),
      hasLength(1),
      reason: 'onUrlChange redundante com mesma URL não deve descartar resposta válida',
    );
  });
}
