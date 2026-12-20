import 'dart:async';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/services/focused_browser_policy.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeAdapter implements FocusedBrowserWebViewAdapter {
  final List<String> loadedUrls = <String>[];

  @override
  void attach({
    required void Function(String url) onPageStarted,
    required void Function(String url) onPageFinished,
    required void Function(String url) onUrlChange,
    required FutureOr<bool> Function(String url) onNavigationRequest,
    void Function(String message)? onYoutubeClassifyMessage,
  }) {}

  @override
  Future<void> loadUrl(String url) async {
    loadedUrls.add(url);
  }

  @override
  Future<void> runJavaScript(String script) async {}

  @override
  Future<bool> canGoBack() async => false;

  @override
  Future<void> goBack() async {}

  @override
  Future<void> reload() async {}

  @override
  Widget buildView({Key? key}) => SizedBox(key: key ?? const Key('fake_webview'));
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
  testWidgets(
    'FB-2: lista de servicos e grade do Navegador focado nao contem facebook',
    (tester) async {
      expect(
        FocusedBrowserPolicy.services.any((s) => s.id == 'facebook'),
        isFalse,
      );

      final adapter = _FakeAdapter();
      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            webViewFactory: (_) => adapter,
            getFocusFiltersFn: () async => _filters(),
            loadCoreJsFn: () async => '',
            getAdultFilterFn: () => _adultOff(),
            evaluateForegroundFn: (identity) async => _allowedDecision(identity),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(
        find.byKey(const ValueKey<String>('focused_service_card_facebook')),
        findsNothing,
      );
      expect(find.text('Facebook'), findsNothing);
    },
  );

  test('FB-2: serviceById("facebook") retorna null', () {
    expect(FocusedBrowserPolicy.serviceById('facebook'), isNull);
    expect(FocusedBrowserPolicy.serviceById('Facebook'), isNull);
    expect(FocusedBrowserPolicy.serviceById(' facebook '), isNull);
    expect(
      FocusedBrowserPolicy.hasActiveFilterForService('facebook', _filters()),
      isFalse,
    );
  });

  testWidgets(
    'FB-2: abrir com initialServiceId "facebook" nao quebra e cai na grade',
    (tester) async {
      final adapter = _FakeAdapter();
      final notifier = ValueNotifier<String?>('youtube');
      addTearDown(notifier.dispose);

      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            initialServiceId: 'facebook',
            externalServiceNotifier: notifier,
            webViewFactory: (_) => adapter,
            getFocusFiltersFn: () async => _filters(),
            loadCoreJsFn: () async => '',
            getAdultFilterFn: () => _adultOff(),
            evaluateForegroundFn: (identity) async => _allowedDecision(identity),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(adapter.loadedUrls, isEmpty);
      expect(
        find.byKey(const ValueKey<String>('focused_webview_facebook')),
        findsNothing,
      );
      expect(
        find.byKey(const ValueKey<String>('focused_service_card_youtube')),
        findsOneWidget,
      );
      expect(
        find.byKey(const ValueKey<String>('focused_service_card_facebook')),
        findsNothing,
      );

      // Notificador externo legado com 'facebook' tambem nao abre nem quebra.
      notifier.value = 'facebook';
      await tester.pump();
      expect(adapter.loadedUrls, isEmpty);
    },
  );

  testWidgets(
    'FB-2: outros servicos continuam disponiveis na policy e na grade (regressao)',
    (tester) async {
      const expectedIds = <String>[
        'youtube',
        'instagram',
        'tiktok',
        'linkedin',
        'x',
        'reddit',
      ];
      expect(
        FocusedBrowserPolicy.services.map((s) => s.id).toList(),
        equals(expectedIds),
      );
      for (final id in expectedIds) {
        expect(FocusedBrowserPolicy.serviceById(id), isNotNull);
      }
      expect(FocusedBrowserPolicy.serviceById('twitter')?.id, 'x');

      // OAuth do Instagram via Facebook continua permitido dentro da WebView.
      final instagram = FocusedBrowserPolicy.serviceById('instagram')!;
      expect(
        FocusedBrowserPolicy.classifyNavigation(
          service: instagram,
          uri: Uri.parse('https://m.facebook.com/login.php'),
        ),
        FocusedNavigationAction.allowInside,
      );

      final adapter = _FakeAdapter();
      await tester.pumpWidget(
        _wrapApp(
          FocusedBrowserScreen(
            webViewFactory: (_) => adapter,
            getFocusFiltersFn: () async => _filters(),
            loadCoreJsFn: () async => '',
            getAdultFilterFn: () => _adultOff(),
            evaluateForegroundFn: (identity) async => _allowedDecision(identity),
          ),
        ),
      );
      await tester.pumpAndSettle();

      for (final id in expectedIds) {
        final cardFinder = find.byKey(ValueKey<String>('focused_service_card_$id'));
        await tester.scrollUntilVisible(
          cardFinder,
          200,
          scrollable: find.byType(Scrollable).first,
        );
        expect(cardFinder, findsOneWidget);
      }

      // Volta ao topo e abre YouTube, depois usa "Trocar de servico" -> volta para grade sem Facebook.
      final youtubeCard = find.byKey(const ValueKey<String>('focused_service_card_youtube'));
      await tester.scrollUntilVisible(
        youtubeCard,
        -200,
        scrollable: find.byType(Scrollable).first,
      );
      await tester.ensureVisible(youtubeCard);
      await tester.pumpAndSettle();
      await tester.tap(youtubeCard);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));
      expect(
        find.byKey(const ValueKey<String>('focused_webview_youtube')),
        findsOneWidget,
      );

      await tester.tap(find.byIcon(Icons.apps_rounded));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 50));
      expect(
        find.byKey(const ValueKey<String>('focused_service_card_facebook')),
        findsNothing,
      );
      expect(
        find.byKey(const ValueKey<String>('focused_service_card_youtube')),
        findsOneWidget,
      );
    },
  );
}
