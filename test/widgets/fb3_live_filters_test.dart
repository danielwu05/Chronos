import 'dart:async';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

// FB-3: mudança de filtro vale na hora no Navegador focado, sem reabrir.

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


FocusFiltersDto _filters({bool ytBlockShorts = false, bool showOnly = false}) {
  return FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: ytBlockShorts,
    ytBlockPlayables: false,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: showOnly,
    ytShowOnlyTypes: showOnly ? const ['musica'] : const [],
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


class _Harness {
  final adapter = _FakeAdapter();
  final changes = StreamController<void>.broadcast();
  FocusFiltersDto current = _filters();
  int getFiltersCalls = 0;
  bool blocked = false;
  final List<FocusFiltersDto> panelSaves = [];

  Widget screen() => FocusedBrowserScreen(
        initialServiceId: 'youtube',
        webViewFactory: (_) => adapter,
        loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
        getFocusFiltersFn: () async {
          getFiltersCalls++;
          return current;
        },
        filtersChangedStream: changes.stream,
        saveFocusFiltersFn: (next) async {
          panelSaves.add(next);
          current = next;
          return const ActionFeedback(success: true, message: 'ok');
        },
        evaluateForegroundFn: (id) async => blocked ? _blockedDecision(id) : _allowedDecision(id),
        recordUsageIntervalFn: (_, _, _) async => true,
        getAdultFilterFn: _disabledAdultFilter,
        openExternalUrlFn: (_) async => true,
        tickInterval: const Duration(hours: 1),
      );
}

ForegroundDecisionDto _blockedDecision(String identity) {
  final a = _allowedDecision(identity);
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: true,
    isWhitelisted: false,
    matchedEntityId: a.matchedEntityId,
    displayName: a.displayName,
    reason: 'quota',
    customReason: null,
    secondsUntilUnlock: PlatformInt64Util.from(3600),
    remainingSeconds: PlatformInt64Util.from(0),
    dailyQuotaSeconds: a.dailyQuotaSeconds,
    consumedSeconds: a.dailyQuotaSeconds,
    breathSeconds: a.breathSeconds,
    requiresBreath: false,
    breathGraceUntilUtc: null,
  );
}

String _lastScript(_FakeAdapter a) => a.executedScripts.isEmpty ? '' : a.executedScripts.last;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('FB-3 (a): filtro muda com a página aberta → JS reaplicado com os novos valores, sem recarregar', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();
    final loadsBefore = h.adapter.loadedUrls.length;
    expect(_lastScript(h.adapter), contains('"ytBlockShorts":false'));

    h.current = _filters(ytBlockShorts: true);
    h.changes.add(null);
    await tester.pumpAndSettle();

    expect(_lastScript(h.adapter), contains('"ytBlockShorts":true'));
    expect(h.adapter.loadedUrls.length, loadsBefore, reason: 'não pode recarregar a página');
    expect(h.adapter.reloadCalls, 0);
  });

  testWidgets('FB-3 (b)/(c): ligar e desligar "mostrar só" ao vivo', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();

    h.current = _filters(showOnly: true);
    h.changes.add(null);
    await tester.pumpAndSettle();
    expect(_lastScript(h.adapter), contains('"ytShowOnlyEnabled":true'));
    expect(_lastScript(h.adapter), contains('createYoutubeTypeFilter'));

    h.current = _filters();
    h.changes.add(null);
    await tester.pumpAndSettle();
    expect(_lastScript(h.adapter), contains('"ytShowOnlyEnabled":false'));
  });

  testWidgets('FB-3 (d): tela fechada → nenhuma leitura nem injeção (sem listener vazando)', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();
    await tester.pumpWidget(_wrapApp(const SizedBox()));
    await tester.pumpAndSettle();
    final calls = h.getFiltersCalls;
    final scripts = h.adapter.executedScripts.length;

    h.current = _filters(ytBlockShorts: true);
    h.changes.add(null);
    await tester.pumpAndSettle();

    expect(h.getFiltersCalls, calls);
    expect(h.adapter.executedScripts.length, scripts);
    expect(h.changes.hasListener, isFalse);
  });

  testWidgets('FB-3 (e): várias mudanças seguidas → o último estado aplicado é o mais novo', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();

    h.current = _filters(ytBlockShorts: true);
    h.changes.add(null);
    h.current = _filters(showOnly: true);
    h.changes.add(null);
    h.current = _filters(ytBlockShorts: true, showOnly: true);
    h.changes.add(null);
    await tester.pumpAndSettle();

    final last = _lastScript(h.adapter);
    expect(last, contains('"ytBlockShorts":true'));
    expect(last, contains('"ytShowOnlyEnabled":true'));
  });

  testWidgets('FB-3 (f): recarregar a página depois da mudança usa os filtros novos', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();

    h.current = _filters(ytBlockShorts: true);
    h.changes.add(null);
    await tester.pumpAndSettle();
    h.adapter.simulatePageStartAndFinish('https://m.youtube.com/');
    await tester.pumpAndSettle();
    expect(_lastScript(h.adapter), contains('"ytBlockShorts":true'));
  });

  testWidgets('FB-4 (integração): pílula com a página aberta; ligar no painel → página recebe o filtro', (tester) async {
    final h = _Harness();
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('focused_filters_pill')), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_ytBlockShorts')));
    await tester.pumpAndSettle();
    expect(h.panelSaves.single.ytBlockShorts, isTrue);
    expect(_lastScript(h.adapter), contains('"ytBlockShorts":true'));
    expect(h.adapter.reloadCalls, 0);
  });

  testWidgets('FB-4 (integração): tela de bloqueio → sem pílula', (tester) async {
    final h = _Harness()..blocked = true;
    await tester.pumpWidget(_wrapApp(h.screen()));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('focused_browser_block_view')), findsOneWidget);
    expect(find.byKey(const ValueKey('focused_filters_pill')), findsNothing);
  });
}
