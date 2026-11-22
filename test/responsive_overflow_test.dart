import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show HomeScreen, themeModeNotifier;
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:chronos_app/widgets/chronos_scaffold.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';

import 'support/fake_rust_api.dart';

const List<Size> _testSizes = [
  Size(360, 780),
  Size(780, 360),
  Size(768, 1024),
  Size(1024, 768),
  Size(1366, 768),
  Size(1920, 1080),
  Size(2560, 1080),
];

const List<Brightness> _testBrightnesses = [
  Brightness.light,
  Brightness.dark,
];

const List<double> _testTextScales = [1.0, 1.3];

const List<String> pendingScreens = [];

Future<void> _pumpMatrix(
  WidgetTester tester, {
  required String screenName,
  required Widget Function(ChronosStyleId style, Brightness brightness) buildBody,
  bool realIo = false,
}) async {
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);

  for (final size in _testSizes) {
    tester.view.physicalSize = size;
    for (final style in ChronosStyleId.values) {
      for (final brightness in _testBrightnesses) {
        for (final textScale in _testTextScales) {
          activeStyle.value = style;
          themeModeNotifier.value =
              brightness == Brightness.dark ? ThemeMode.dark : ThemeMode.light;

          final app = MaterialApp(
              localizationsDelegates: AppLocalizations.localizationsDelegates,
              supportedLocales: AppLocalizations.supportedLocales,
              locale: const Locale('pt'),
              theme: styleSpecFor(style).toThemeData(brightness),
              builder: (context, child) {
                return MediaQuery(
                  data: MediaQuery.of(context).copyWith(
                    textScaler: TextScaler.linear(textScale),
                  ),
                  child: child!,
                );
              },
              home: buildBody(style, brightness),
            );
          if (realIo) {
            // Screens that start real file reads in initState (Configurações): mount inside runAsync
            // so the IO completes; otherwise only the loading spinner would be tested.
            await tester.runAsync(() async {
              await tester.pumpWidget(app);
              await Future<void>.delayed(const Duration(milliseconds: 150));
            });
          } else {
            await tester.pumpWidget(app);
          }
          // Some screens keep animating (spinners while data loads), so settle with a bounded
          // number of frames instead of pumpAndSettle; overflow is reported at layout time.
          await tester.pump();
          await tester.pump(const Duration(milliseconds: 300));
          await tester.pump(const Duration(milliseconds: 300));

          final exception = tester.takeException();
          expect(
            exception,
            isNull,
            reason:
                '$screenName overflow/error at size=${size.width.toInt()}x${size.height.toInt()}, '
                'style=${style.name}, brightness=${brightness.name}, textScale=$textScale',
          );
        }
      }
    }
  }
}

void main() {
  setUpAll(() {
    RustLib.initMock(api: FakeRustLibApi());
  });

  group('Responsive overflow matrix (Fase 1)', () {
    testWidgets('Início has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'Início',
        buildBody: (_, _) => HomeScreen(
          isDbReady: true,
          onboardingState: const OnboardingStateDto(
            isOnboarded: true,
            appMode: 'SELF_CONTROL',
            deviceRole: 'NONE',
            deviceId: 'fake-device-1',
            pairingCode: '123456',
            isPaired: false,
            pairingPayloadQr: '',
          ),
          onResetOnboarding: () {},
        ),
      );
    });

    testWidgets('AppearanceSection has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'AppearanceSection',
        buildBody: (_, _) => const Scaffold(
          body: SingleChildScrollView(
            child: AppearanceSection(),
          ),
        ),
      );
    });

    testWidgets('AnalyticsView has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'Analytics',
        buildBody: (_, _) => const Scaffold(
          body: AnalyticsView(),
        ),
      );
    });

    testWidgets('Regras has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'Regras',
        buildBody: (_, _) => Scaffold(
          body: RulesView(
            activeEntityId: 'youtube.com',
            onSelectEntity: (_) {},
            onRulesUpdated: () {},
          ),
        ),
      );
    });

    testWidgets('AddBlockDialog has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'AddBlockDialog',
        buildBody: (_, _) => const Scaffold(
          body: AddBlockDialog(),
        ),
      );
    });

    testWidgets('Configurações has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'Configurações',
        realIo: true,
        buildBody: (_, _) => Scaffold(
          body: GeneralSettingsView(
            onResetOnboarding: () {},
            onSettingsChanged: () {},
          ),
        ),
      );
    });

    testWidgets('Onboarding has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'Onboarding',
        buildBody: (_, _) => OnboardingScreen(
          onOnboardingCompleted: () {},
        ),
      );
    });

    testWidgets('ChronosScaffold has no overflow across matrix', (tester) async {
      await _pumpMatrix(
        tester,
        screenName: 'ChronosScaffold',
        buildBody: (_, _) => ChronosScaffold(
          selectedIndex: 0,
          onSelected: (_) {},
          destinations: const [
            ChronosDestination(
              icon: Icon(Icons.home_outlined),
              selectedIcon: Icon(Icons.home),
              label: 'Tempo de Tela',
              shortLabel: 'Tempo',
              subtitle: 'Monitor em tempo real',
            ),
            ChronosDestination(
              icon: Icon(Icons.rule_outlined),
              selectedIcon: Icon(Icons.rule),
              label: 'Regras & Whitelist',
              shortLabel: 'Regras',
              subtitle: 'Limites e grupos',
            ),
            ChronosDestination(
              icon: Icon(Icons.bar_chart_outlined),
              selectedIcon: Icon(Icons.bar_chart),
              label: 'Estatísticas',
              shortLabel: 'Métricas',
              subtitle: 'Métricas de consumo',
            ),
            ChronosDestination(
              icon: Icon(Icons.settings_outlined),
              selectedIcon: Icon(Icons.settings),
              label: 'Configurações',
              shortLabel: 'Ajustes',
              subtitle: 'Aparência e alertas',
            ),
            ChronosDestination(
              icon: Icon(Icons.security_outlined),
              selectedIcon: Icon(Icons.security),
              label: 'Quarentena',
              shortLabel: 'Nuke',
              subtitle: 'Modo Nuke e bloqueios',
            ),
          ],
          pages: const [
            Center(child: Text('Início')),
            Center(child: Text('Regras')),
            Center(child: Text('Analytics')),
            Center(child: Text('Configurações')),
            Center(child: Text('Quarentena')),
          ],
        ),
      );
    });

    testWidgets('Brutalist and HighContrast controls render cleanly at 1.3x scale',
        (tester) async {
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      for (final style in [ChronosStyleId.brutalist, ChronosStyleId.highContrast]) {
        for (final brightness in _testBrightnesses) {
          tester.view.physicalSize = const Size(360, 780);
          FlutterError.onError = (details) {
            debugPrint('DETAILS: ${details.toDiagnosticsNode().toStringDeep()}');
          };

          await tester.pumpWidget(
            MaterialApp(
              theme: styleSpecFor(style).toThemeData(brightness),
              builder: (context, child) => MediaQuery(
                data: MediaQuery.of(context).copyWith(
                  textScaler: const TextScaler.linear(1.3),
                ),
                child: child!,
              ),
              home: Scaffold(
                body: Padding(
                  padding: const EdgeInsets.all(16),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      const TextField(
                        decoration: InputDecoration(
                          labelText: 'Domínio ou aplicativo',
                          hintText: 'youtube.com',
                        ),
                      ),
                      const SizedBox(height: 16),
                      Row(
                        children: [
                          const Expanded(child: Text('Bloquear notificações')),
                          Switch(value: true, onChanged: (_) {}),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
            ),
          );
          await tester.pumpAndSettle();

          expect(
            tester.takeException(),
            isNull,
            reason: '${style.name}/${brightness.name} controls failed',
          );
          expect(tester.getSize(find.byType(TextField)).height, greaterThan(40));
          expect(tester.getSize(find.byType(Switch)).width, greaterThan(30));
        }
      }
    });
  });

  group('Pending screens (Fase 2)', () {
    for (final screen in pendingScreens) {
      testWidgets(
        '$screen responsive overflow (skip: Fase 2)',
        (tester) async {},
        skip: true,
      );
    }
  });
}
