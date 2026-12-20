import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/grayscale.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/adult_filter_card.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/youtube_custom_types_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _FakeOverlayAndroidPlatform extends AndroidPlatformServices {
  @override
  Future<AndroidGrayscaleStatus?> getGrayscaleStatus() async => const AndroidGrayscaleStatus(
        mode: 'overlay',
        isApproximation: true,
        hasWriteSecureSettings: false,
        isDeviceOwner: false,
        accessibilityActive: true,
      );
}

class _MutableAndroidGrayscalePlatform extends AndroidPlatformServices {
  AndroidGrayscaleStatus status;
  int calls = 0;

  _MutableAndroidGrayscalePlatform(this.status);

  @override
  Future<AndroidGrayscaleStatus?> getGrayscaleStatus() async {
    calls++;
    return status;
  }
}

class _PlatformAwareFakeApi extends FakeRustLibApi {
  AdultFilterDto adultFilter = const AdultFilterDto(
    enabled: true,
    useDomainList: true,
    safeSearch: true,
    logAttempts: false,
    allowlist: [],
    dnsProtection: false,
    dnsProvider: 'adguard',
    imageAi: true,
    screenAi: false,
    screenMode: 'cover',
    screenSensitivity: 'balanced',
    screenThresholdPorn: 0.50,
    screenThresholdHentai: 0.50,
    screenThresholdSexy: 0.60,
    screenThresholdCombined: 0.70,
    parentalForced: false,
    domainListSize: 12000,
  );

  _PlatformAwareFakeApi() {
    grayscaleConfig = const GrayscaleConfigDto(
      mode: 'manual',
      scope: 'system',
      scheduleHour: 22,
      scheduleMinute: 0,
      transitionMinutes: 30,
      endHour: 6,
      endMinute: 0,
      systemSupported: false,
      currentIntensity: 1.0,
    );
  }

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => adultFilter;

  @override
  bool crateApiAdultScreenAiSupported() => false;

  @override
  Future<GrayscaleConfigDto> crateApiGrayscaleGetGrayscaleConfig() async => grayscaleConfig;

  @override
  List<YtContentTypeDto> crateApiYoutubeGetYoutubeContentTypes() => const [
        YtContentTypeDto(id: 'podcast', label: 'Podcasts'),
        YtContentTypeDto(id: 'music', label: 'Música'),
      ];

  @override
  List<YtCustomRuleDto> crateApiYoutubeGetYoutubeCustomRules() => const [];
}

Widget _wrap(Widget child, {Locale locale = const Locale('pt')}) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: locale,
    home: Scaffold(
      body: child,
    ),
  );
}

Widget _wrapScroll(Widget child, {Locale locale = const Locale('pt')}) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: locale,
    home: Scaffold(
      body: SingleChildScrollView(
        child: child,
      ),
    ),
  );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  late _PlatformAwareFakeApi fakeApi;

  setUp(() {
    fakeApi = _PlatformAwareFakeApi();
    RustLib.initMock(api: fakeApi);
    ChronosGuardService.applyFamilyDnsOverride = ({required provider, required safeSearch}) async => null;
    ChronosGuardService.applyPrivateBrowsingBlockOverride = (blocked) async => null;
    ChronosGuardService.applyGuestModeBlockOverride = (blocked) async => null;
  });

  tearDown(() {
    RustLib.dispose();
  });

  group('Grayscale scope platform awareness', () {
    testWidgets('Android hides browser scope, labels system as Aparelho inteiro, and avoids Linux Hyprland notice',
        (tester) async {
      tester.view.physicalSize = const Size(1280, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: true,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.byKey(const Key('grayscale_scope_system')).evaluate().isNotEmpty &&
              find.text(tr.tonsDeCinzaAndroidSemAcessibilidade).evaluate().isNotEmpty) {
            break;
          }
        }
      });
      await tester.pumpAndSettle();

      // Browser scope is hidden on Android
      expect(find.byKey(const Key('grayscale_scope_browser')), findsNothing);

      // System scope is present with "Aparelho inteiro"
      expect(find.byKey(const Key('grayscale_scope_system')), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAlcanceAparelhoInteiro), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAlcancePcInteiro), findsNothing);

      // Unavailability message does NOT mention Linux with Hyprland or desktop-only contradiction
      expect(find.text(tr.tonsDeCinzaPcIndisponivel), findsNothing);
      expect(find.text(tr.tonsDeCinzaAparelhoIndisponivel), findsNothing);
      expect(find.text(tr.tonsDeCinzaAndroidSemAcessibilidade), findsOneWidget);
    });

    testWidgets('Android with Accessibility overlay shows single coherent approximation notice', (tester) async {
      final fakeAndroidPlatform = _FakeOverlayAndroidPlatform();

      tester.view.physicalSize = const Size(1280, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: true,
              androidPlatformOverride: fakeAndroidPlatform,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.text(tr.tonsDeCinzaAndroidAproximacao).evaluate().isNotEmpty) break;
        }
      });
      await tester.pumpAndSettle();

      expect(find.text(tr.tonsDeCinzaAndroidAproximacao), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAparelhoIndisponivel), findsNothing);
      expect(find.text(tr.tonsDeCinzaAndroidSemAcessibilidade), findsNothing);
      // GRAY-A1: shows ADB step-by-step + command + Verificar button when permission is missing
      expect(find.text(tr.tonsDeCinzaAndroidAdbTitulo), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAndroidComandoAdb), findsOneWidget);
      expect(find.byKey(const Key('android_grayscale_verify_button')), findsOneWidget);
    });

    testWidgets('GRAY-A1: Verificar button re-checks permission and updates to daltonizer notice without intensity',
        (tester) async {
      final platform = _MutableAndroidGrayscalePlatform(
        const AndroidGrayscaleStatus(
          mode: 'overlay',
          isApproximation: true,
          hasWriteSecureSettings: false,
          isDeviceOwner: false,
          accessibilityActive: true,
        ),
      );

      tester.view.physicalSize = const Size(1280, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: true,
              androidPlatformOverride: platform,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.byKey(const Key('android_grayscale_verify_button')).evaluate().isNotEmpty) break;
        }
      });
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.byKey(const Key('android_grayscale_verify_button')));
      await tester.pumpAndSettle();

      // 1. Permission still missing -> snackbar informs user and ADB guide stays visible
      await tester.tap(find.byKey(const Key('android_grayscale_verify_button')));
      await tester.pumpAndSettle();
      expect(platform.calls, equals(2));
      expect(find.text(tr.tonsDeCinzaAndroidPermissaoPendente), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAndroidComandoAdb), findsOneWidget);

      // 2. User grants WRITE_SECURE_SETTINGS via ADB and taps Verificar again
      platform.status = const AndroidGrayscaleStatus(
        mode: 'daltonizer',
        isApproximation: false,
        hasWriteSecureSettings: true,
        isDeviceOwner: false,
        accessibilityActive: true,
      );
      await tester.tap(find.byKey(const Key('android_grayscale_verify_button')));
      await tester.pumpAndSettle();
      expect(platform.calls, equals(3));
      expect(find.text(tr.tonsDeCinzaAndroidFiltroSistemaAtivo), findsOneWidget);
      expect(tr.tonsDeCinzaAndroidFiltroSistemaAtivo.toLowerCase(), contains('sem controle gradual de intensidade'));
      expect(find.text(tr.tonsDeCinzaAndroidComandoAdb), findsNothing);
      expect(find.byKey(const Key('android_grayscale_verify_button')), findsNothing);
    });

    testWidgets('Desktop preserves browser scope and PC inteiro label', (tester) async {
      tester.view.physicalSize = const Size(1280, 1400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: false,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.byKey(const Key('grayscale_scope_browser')).evaluate().isNotEmpty) break;
        }
      });
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('grayscale_scope_browser')), findsOneWidget);
      expect(find.byKey(const Key('grayscale_scope_system')), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAlcancePcInteiro), findsOneWidget);
      expect(find.text(tr.tonsDeCinzaAlcanceAparelhoInteiro), findsNothing);
      expect(find.text(tr.tonsDeCinzaPcIndisponivel), findsOneWidget);
    });
  });

  group('Focus filters & desktop resources on Android', () {
    testWidgets('GeneralSettingsView on Android displays mobile warning, hides desktop pill and PC launchers',
        (tester) async {
      tester.view.physicalSize = const Size(1280, 2000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: true,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.text(tr.filtrosFocoAvisoAndroid).evaluate().isNotEmpty) break;
        }
      });
      await tester.pumpAndSettle();

      // Mobile warning banner is visible
      expect(find.text(tr.filtrosFocoAvisoAndroid), findsOneWidget);

      // Desktop pill section is hidden
      expect(find.text(tr.pilulaNaAreaDeTrabalho), findsNothing);

      // PC launchers section (Steam / Launchers) is hidden
      expect(find.text(tr.launchersJogosSteamApiHeroicEpic), findsNothing);
    });

    testWidgets('GeneralSettingsView on Desktop displays desktop pill and PC launchers', (tester) async {
      tester.view.physicalSize = const Size(1280, 2000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.runAsync(() async {
        await tester.pumpWidget(
          _wrap(
            GeneralSettingsView(
              isAndroidOverride: false,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        );
        for (var i = 0; i < 20; i++) {
          await Future<void>.delayed(const Duration(milliseconds: 30));
          await tester.pump();
          if (find.text(tr.pilulaNaAreaDeTrabalho).evaluate().isNotEmpty) break;
        }
      });
      await tester.pumpAndSettle();

      // Mobile warning banner is NOT shown
      expect(find.text(tr.filtrosFocoAvisoAndroid), findsNothing);

      // Desktop pill section is shown
      expect(find.text(tr.pilulaNaAreaDeTrabalho), findsOneWidget);

      // PC launchers section is shown
      expect(find.text(tr.launchersJogosSteamApiHeroicEpic), findsOneWidget);
    });
  });

  group('AdultFilterCard platform awareness', () {
    testWidgets('Android shows DNS aparelho inteiro, hides incognito/guest switches, explains extension scope',
        (tester) async {
      await tester.pumpWidget(_wrapScroll(const AdultFilterCard(forceExpanded: true, isAndroidOverride: true)));
      await tester.pumpAndSettle();

      // DNS scope text
      expect(find.text(tr.protecaoPorDnsAparelhoInteiro), findsOneWidget);
      expect(find.text(tr.protecaoPorDnsComputadorInteiro), findsNothing);

      // Desktop browser switches (incognito & guest mode) are hidden
      expect(find.byKey(const ValueKey('private_browsing_switch')), findsNothing);
      expect(find.byKey(const ValueKey('guest_mode_switch')), findsNothing);
      expect(find.text(tr.permitirAExtensaoNoAnonimoAbrir), findsNothing);

      // Features limited to Firefox Android extension explain it
      expect(find.textContaining(tr.funcionaApenasNoFirefoxAndroidComExtensao), findsWidgets);
      expect(find.text(tr.disponivelApenasNoComputador), findsOneWidget);
    });

    testWidgets('Desktop shows DNS computador inteiro and incognito/guest switches', (tester) async {
      await tester.pumpWidget(_wrapScroll(const AdultFilterCard(forceExpanded: true, isAndroidOverride: false)));
      await tester.pumpAndSettle();

      expect(find.text(tr.protecaoPorDnsComputadorInteiro), findsOneWidget);
      expect(find.text(tr.protecaoPorDnsAparelhoInteiro), findsNothing);

      expect(find.byKey(const ValueKey('private_browsing_switch')), findsOneWidget);
      expect(find.byKey(const ValueKey('guest_mode_switch')), findsOneWidget);
    });
  });

  group('RulesView platform awareness', () {
    testWidgets('Android hides desktop extensaoWeb button', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        _wrap(
          RulesView(
            activeEntityId: '',
            onSelectEntity: (_) {},
            onRulesUpdated: () {},
            isAndroidOverride: true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text(tr.extensaoWeb), findsNothing);
    });

    testWidgets('Desktop displays extensaoWeb button', (tester) async {
      tester.view.physicalSize = const Size(1200, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        _wrap(
          RulesView(
            activeEntityId: '',
            onSelectEntity: (_) {},
            onRulesUpdated: () {},
            isAndroidOverride: false,
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text(tr.extensaoWeb), findsOneWidget);
    });
  });

  group('YoutubeCustomTypesDialog platform awareness', () {
    testWidgets('Android displays notice that custom types apply in Firefox Android extension', (tester) async {
      await tester.pumpWidget(
        _wrap(
          Builder(
            builder: (ctx) => Center(
              child: ElevatedButton(
                onPressed: () => showDialog(
                  context: ctx,
                  builder: (_) => const YoutubeCustomTypesDialog(isAndroidOverride: true),
                ),
                child: const Text('open'),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('open'));
      await tester.pumpAndSettle();

      expect(find.text(tr.funcionaApenasNoFirefoxAndroidComExtensao), findsOneWidget);
    });
  });
}
