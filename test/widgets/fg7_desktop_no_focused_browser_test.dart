import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart' show appLocale;
import 'package:chronos_app/main.dart' show HomeScreen;
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/filter_guard_block_view.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/screen_block_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

Widget _wrapApp(Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

OnboardingStateDto _fakeOnboarding() {
  return const OnboardingStateDto(
    isOnboarded: true,
    appMode: 'SELF_CONTROL',
    deviceRole: 'NONE',
    deviceId: 'fg7-device',
    pairingCode: '123456',
    isPaired: false,
    pairingPayloadQr: '',
  );
}

ScreenAlertDto _emptyAlert() {
  return ScreenAlertDto(
    seq: 0,
    atMs: 0,
    kind: '',
    name: '',
    reason: '',
    address: '',
    entityId: '',
    breathSeconds: 0,
  );
}

ScreenAlertDto _filterGuardAlert({
  required int seq,
  required String kind,
  String name = 'YouTube',
  String entityId = 'youtube',
}) {
  return ScreenAlertDto(
    seq: seq,
    atMs: DateTime.now().millisecondsSinceEpoch,
    kind: kind,
    name: name,
    reason: 'filter_unsupported',
    address: '',
    entityId: entityId,
    breathSeconds: 0,
  );
}

Future<void> _pumpGeneralSettings(
  WidgetTester tester, {
  required bool isAndroid,
}) async {
  await tester.runAsync(() async {
    await tester.pumpWidget(
      _wrapApp(
        Scaffold(
          body: GeneralSettingsView(
            isAndroidOverride: isAndroid,
            onResetOnboarding: () {},
            onSettingsChanged: () {},
          ),
        ),
      ),
    );
    for (var i = 0; i < 40; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 30));
      await tester.pump();
      if (find.byType(Scrollable).evaluate().isNotEmpty) break;
    }
  });
  await tester.pump(const Duration(milliseconds: 200));
}

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));
  // O código usa o `tr` global (appLocale); o teste confere textos em pt.
  setUp(() {
    appLocale.value = const Locale('pt');
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
  });
  tearDown(() {
    PlatformServices.setTestOverride(null);
    appLocale.value = const Locale('en');
  });

  for (final desktopPlatform in const [TargetPlatform.windows, TargetPlatform.linux]) {
    final platformLabel = desktopPlatform.name;

    testWidgets(
      'FG-7 ($platformLabel): HomeScreen top bar does not show Navegador focado (wide and narrow)',
      (tester) async {
        for (final size in const [Size(1280, 900), Size(600, 900)]) {
          tester.view.physicalSize = size;
          tester.view.devicePixelRatio = 1.0;
          addTearDown(tester.view.resetPhysicalSize);
          addTearDown(tester.view.resetDevicePixelRatio);

          await tester.pumpWidget(
            _wrapApp(
              HomeScreen(
                isDbReady: true,
                onboardingState: _fakeOnboarding(),
                onResetOnboarding: () {},
                isAndroidOverride: false,
              ),
            ),
          );
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 300));
          await tester.pump(const Duration(milliseconds: 300));

          final tr = await AppLocalizations.delegate.load(const Locale('pt'));
          expect(find.byTooltip(tr.navegadorFocadoTitulo), findsNothing);
          expect(find.byIcon(Icons.public_rounded), findsNothing);
          expect(find.textContaining('Navegador focado'), findsNothing);
        }
      },
      variant: TargetPlatformVariant.only(desktopPlatform),
    );

    testWidgets(
      'FG-7 ($platformLabel): GeneralSettingsView filter config does not show Navegador focado',
      (tester) async {
        tester.view.physicalSize = const Size(1280, 1400);
        tester.view.devicePixelRatio = 1.0;
        addTearDown(tester.view.resetPhysicalSize);
        addTearDown(tester.view.resetDevicePixelRatio);

        final tr = await AppLocalizations.delegate.load(const Locale('pt'));

        await _pumpGeneralSettings(tester, isAndroid: false);

        await tester.scrollUntilVisible(
          find.text(tr.youtubeFocus),
          400,
          scrollable: find.byType(Scrollable).first,
        );
        await tester.pump(const Duration(milliseconds: 100));
        await tester.tap(find.text(tr.youtubeFocus));
        await tester.pump(const Duration(milliseconds: 300));
        await tester.pump(const Duration(milliseconds: 300));

        expect(find.byKey(const ValueKey<String>('open_focused_browser_youtube')), findsNothing);
        expect(find.text(tr.abrirNoNavegadorFocado), findsNothing);
        expect(find.text(tr.funcionaApenasNoFirefoxAndroidComExtensao), findsNothing);
        expect(find.textContaining('Navegador focado'), findsNothing);
      },
      variant: TargetPlatformVariant.only(desktopPlatform),
    );

    testWidgets(
      'FG-7 ($platformLabel): ScreenBlockGuard shows filtroSemSuporteDesktop and Abrir no navegador without Navegador focado',
      (tester) async {
        final openedUrls = <String>[];
        ScreenAlertDto current = _emptyAlert();

        await tester.pumpWidget(
          _wrapApp(
            ScreenBlockGuard(
              readAlert: () => current,
              getRules: () async => const [],
              getTodayAttempts: (_) async => 0,
              onCoverScreen: () async {},
              onDismissScreen: () async {},
              isWindowVisible: () async => true,
              openUrlFn: (url) async {
                openedUrls.add(url);
                return true;
              },
              child: const Scaffold(body: Text('home')),
            ),
          ),
        );

        current = _filterGuardAlert(seq: 1, kind: 'filter_guard');
        await tester.pump(const Duration(seconds: 1));
        await tester.pump();

        final tr = await AppLocalizations.delegate.load(const Locale('pt'));
        expect(find.text(tr.filtroSemSuporteDesktop('YouTube')), findsOneWidget);
        expect(find.byKey(const ValueKey('screen_filter_guard_open_browser')), findsOneWidget);
        expect(find.text(tr.abrirNavegadorRecomendado), findsOneWidget);
        expect(find.text(tr.abrirNoNavegadorFocado), findsNothing);
        expect(find.textContaining('Navegador focado'), findsNothing);

        await tester.tap(find.byKey(const ValueKey('screen_filter_guard_open_browser')));
        await tester.pump();

        expect(openedUrls, ['https://www.youtube.com']);
        expect(find.byType(FocusedBrowserScreen), findsNothing);
      },
      variant: TargetPlatformVariant.only(desktopPlatform),
    );

    testWidgets(
      'FG-7 ($platformLabel): FilterGuardBlockPrompt never offers or opens Navegador focado',
      (tester) async {
        final openedFocused = <String>[];
        await tester.pumpWidget(
          _wrapApp(
            FilterGuardBlockPrompt(
              serviceId: 'youtube',
              serviceName: 'YouTube',
              activeServiceIds: const ['youtube'],
              isAndroidOverride: false,
              onOpenFocusedBrowser: openedFocused.add,
              onDismiss: () {},
            ),
          ),
        );
        await tester.pump();

        final tr = await AppLocalizations.delegate.load(const Locale('pt'));
        expect(find.byKey(const ValueKey('filter_guard_open_focused_browser')), findsNothing);
        expect(find.text(tr.abrirNoNavegadorFocado), findsNothing);
        expect(find.text(tr.filtroSemSuporteAndroid('YouTube')), findsNothing);
        expect(find.textContaining('Navegador focado'), findsNothing);
        expect(find.text(tr.filtroSemSuporteDesktop('YouTube')), findsOneWidget);
        expect(openedFocused, isEmpty);
      },
      variant: TargetPlatformVariant.only(desktopPlatform),
    );
  }

  testWidgets(
    'FG-7 regression (Android): HomeScreen top bar still shows Navegador focado',
    (tester) async {
      tester.view.physicalSize = const Size(412, 915);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        _wrapApp(
          HomeScreen(
            isDbReady: true,
            onboardingState: _fakeOnboarding(),
            onResetOnboarding: () {},
            isAndroidOverride: true,
          ),
        ),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      await tester.pump(const Duration(milliseconds: 300));

      final tr = await AppLocalizations.delegate.load(const Locale('pt'));
      expect(find.byTooltip(tr.navegadorFocadoTitulo), findsOneWidget);
    },
    variant: TargetPlatformVariant.only(TargetPlatform.android),
  );

  testWidgets(
    'FG-7 regression (Android): GeneralSettingsView filter config still shows Abrir no Navegador focado',
    (tester) async {
      tester.view.physicalSize = const Size(1280, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final tr = await AppLocalizations.delegate.load(const Locale('pt'));

      await _pumpGeneralSettings(tester, isAndroid: true);

      await tester.ensureVisible(find.text(tr.youtubeFocus));
      await tester.tap(find.text(tr.youtubeFocus));
      await tester.pump(const Duration(milliseconds: 300));
      await tester.pump(const Duration(milliseconds: 300));

      expect(find.byKey(const ValueKey<String>('open_focused_browser_youtube')), findsOneWidget);
      expect(find.text(tr.abrirNoNavegadorFocado), findsOneWidget);
    },
    variant: TargetPlatformVariant.only(TargetPlatform.android),
  );

  testWidgets(
    'FG-7 regression (Android): FilterGuardBlockPrompt still shows Abrir no Navegador focado',
    (tester) async {
      final openedFocused = <String>[];
      await tester.pumpWidget(
        _wrapApp(
          FilterGuardBlockPrompt(
            serviceId: 'youtube',
            serviceName: 'YouTube',
            activeServiceIds: const ['youtube'],
            isAndroidOverride: true,
            onOpenFocusedBrowser: openedFocused.add,
            onDismiss: () {},
          ),
        ),
      );
      await tester.pump();

      final tr = await AppLocalizations.delegate.load(const Locale('pt'));
      expect(find.text(tr.filtroSemSuporteAndroid('YouTube')), findsOneWidget);
      expect(find.byKey(const ValueKey('filter_guard_open_focused_browser')), findsOneWidget);
      expect(find.text(tr.abrirNoNavegadorFocado), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('filter_guard_open_focused_browser')));
      await tester.pump();
      expect(openedFocused, ['youtube']);
    },
    variant: TargetPlatformVariant.only(TargetPlatform.android),
  );
}
