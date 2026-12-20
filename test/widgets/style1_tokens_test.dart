import 'dart:async';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_tokens.dart';
import 'package:chronos_app/widgets/filter_guard_block_view.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

class _FakeWebViewAdapter implements FocusedBrowserWebViewAdapter {
  @override
  void attach({
    required void Function(String url) onPageStarted,
    required void Function(String url) onPageFinished,
    required void Function(String url) onUrlChange,
    required FutureOr<bool> Function(String url) onNavigationRequest,
    void Function(String message)? onYoutubeClassifyMessage,
  }) {}

  @override
  Future<void> loadUrl(String url) async {}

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

FocusFiltersDto _emptyFilters() {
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

ForegroundDecisionDto _decision({
  required String identity,
  required bool isBlocked,
  required bool requiresBreath,
}) {
  return ForegroundDecisionDto(
    identity: identity,
    isBlocked: isBlocked,
    isWhitelisted: false,
    matchedEntityId: 'rule_1',
    displayName: 'YouTube',
    reason: isBlocked ? 'quota' : '',
    customReason: null,
    secondsUntilUnlock: isBlocked ? PlatformInt64Util.from(1800) : null,
    remainingSeconds: PlatformInt64Util.from(0),
    dailyQuotaSeconds: PlatformInt64Util.from(1800),
    consumedSeconds: PlatformInt64Util.from(1800),
    breathSeconds: PlatformInt64Util.from(requiresBreath ? 10 : 0),
    requiresBreath: requiresBreath,
    breathGraceUntilUtc: null,
  );
}

Widget _wrapWithTheme(ThemeData theme, Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: theme,
    home: child,
  );
}

ThemeData _lightTokenTheme() => ThemeData.light().copyWith(
      extensions: const [ChronosStyleTokens.defaultLightTokens],
    );

ThemeData _darkTokenTheme() => ThemeData.dark().copyWith(
      extensions: const [ChronosStyleTokens.defaultDarkTokens],
    );

Widget _buildFocusedBrowser({
  Key? key,
  String? initialServiceId,
  bool isBlocked = false,
  bool requiresBreath = false,
}) {
  return FocusedBrowserScreen(
    key: key,
    initialServiceId: initialServiceId,
    webViewFactory: (_) => _FakeWebViewAdapter(),
    loadCoreJsFn: () async => 'window.ChronosFocusCore={};',
    getFocusFiltersFn: () async => _emptyFilters(),
    evaluateForegroundFn: (id) async => _decision(
      identity: id,
      isBlocked: isBlocked,
      requiresBreath: requiresBreath,
    ),
    recordUsageIntervalFn: (_, _, _) async => true,
    getAdultFilterFn: _disabledAdultFilter,
    openExternalUrlFn: (_) async => true,
  );
}

Widget _buildFilterGuard() {
  return FilterGuardBlockPrompt(
    serviceId: 'youtube',
    serviceName: 'YouTube',
    isAndroidOverride: true,
    onOpenFocusedBrowser: (_) {},
    onDismiss: () {},
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  testWidgets(
    'STYLE-1 (a): focused browser block uses tokens.warning for breath and colorScheme.error for block',
    (tester) async {
      final tr = await AppLocalizations.delegate.load(const Locale('pt'));
      final theme = _lightTokenTheme();
      const tokens = ChronosStyleTokens.defaultLightTokens;

      await tester.pumpWidget(
        _wrapWithTheme(
          theme,
          _buildFocusedBrowser(
            key: const ValueKey('breath'),
            initialServiceId: 'youtube',
            isBlocked: false,
            requiresBreath: true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final breathIcon = tester.widget<Icon>(
        find.byIcon(Icons.hourglass_bottom_rounded),
      );
      expect(breathIcon.color, tokens.warning);

      final breathBadge = tester.widget<Text>(find.text(tr.respiroBadge));
      expect(breathBadge.style?.color, tokens.warning);

      await tester.pumpWidget(
        _wrapWithTheme(
          theme,
          _buildFocusedBrowser(
            key: const ValueKey('block'),
            initialServiceId: 'youtube',
            isBlocked: true,
            requiresBreath: false,
          ),
        ),
      );
      await tester.pumpAndSettle();

      final blockIcon = tester.widget<Icon>(find.byIcon(Icons.block_rounded));
      expect(blockIcon.color, theme.colorScheme.error);

      final blockBadge = tester.widget<Text>(find.text(tr.bloqueioBadge));
      expect(blockBadge.style?.color, theme.colorScheme.error);
    },
  );

  testWidgets(
    'STYLE-1 (b): focused browser grid uses tokens.danger for YouTube and tokens.warning for Reddit',
    (tester) async {
      final theme = _lightTokenTheme();
      const tokens = ChronosStyleTokens.defaultLightTokens;

      await tester.pumpWidget(
        _wrapWithTheme(theme, _buildFocusedBrowser()),
      );
      await tester.pumpAndSettle();

      final ytCard = find.byKey(const ValueKey<String>('focused_service_card_youtube'));
      expect(ytCard, findsOneWidget);
      final ytIcon = tester.widget<Icon>(
        find.descendant(
          of: ytCard,
          matching: find.byIcon(Icons.play_circle_filled_rounded),
        ),
      );
      expect(ytIcon.color, tokens.danger);

      final redditCard = find.byKey(const ValueKey<String>('focused_service_card_reddit'));
      await tester.ensureVisible(redditCard);
      await tester.pumpAndSettle();
      expect(redditCard, findsOneWidget);
      final redditIcon = tester.widget<Icon>(
        find.descendant(
          of: redditCard,
          matching: find.byIcon(Icons.forum_rounded),
        ),
      );
      expect(redditIcon.color, tokens.warning);
    },
  );

  testWidgets(
    'STYLE-1 (c): both screens mount without exception or overflow in light and dark token themes',
    (tester) async {
      for (final theme in [_lightTokenTheme(), _darkTokenTheme()]) {
        await tester.pumpWidget(_wrapWithTheme(theme, _buildFilterGuard()));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(_wrapWithTheme(theme, _buildFocusedBrowser()));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(
          _wrapWithTheme(
            theme,
            _buildFocusedBrowser(
              initialServiceId: 'youtube',
              isBlocked: true,
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
    },
  );

  testWidgets(
    'STYLE-1 (d): theme without ChronosStyleTokens extension falls back cleanly',
    (tester) async {
      for (final theme in [ThemeData.light(), ThemeData.dark()]) {
        await tester.pumpWidget(_wrapWithTheme(theme, _buildFilterGuard()));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(_wrapWithTheme(theme, _buildFocusedBrowser()));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
    },
  );

  testWidgets(
    'STYLE-1 (e): small screen 320x480 and landscape 800x360 render without overflow',
    (tester) async {
      for (final size in const [Size(320, 480), Size(800, 360)]) {
        tester.view.physicalSize = size;
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        await tester.pumpWidget(
          _wrapWithTheme(_darkTokenTheme(), _buildFilterGuard()),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(
          _wrapWithTheme(_darkTokenTheme(), _buildFocusedBrowser()),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);

        await tester.pumpWidget(
          _wrapWithTheme(
            _darkTokenTheme(),
            _buildFocusedBrowser(
              initialServiceId: 'youtube',
              isBlocked: true,
            ),
          ),
        );
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
      }
    },
  );
}
