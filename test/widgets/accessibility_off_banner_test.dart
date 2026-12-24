import 'dart:async';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/accessibility_off_banner.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

const String _kBannerText =
    'O bloqueio de apps não está funcionando: a Acessibilidade do Chronos está desligada.';

Widget _wrap(
  Widget child, {
  double width = 480,
  double textScale = 1.0,
}) =>
    MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      home: MediaQuery(
        data: MediaQueryData(
          size: Size(width, 900),
          textScaler: TextScaler.linear(textScale),
        ),
        child: Scaffold(
          body: SizedBox(width: width, child: child),
        ),
      ),
    );

void main() {
  testWidgets('1. Acessibilidade desligada -> faixa aparece', (tester) async {
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': false},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsOneWidget);
    expect(find.text('Ligar'), findsOneWidget);
  });

  testWidgets('2. Acessibilidade ligada -> faixa nao aparece', (tester) async {
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': true},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsNothing);
    expect(find.text('Ligar'), findsNothing);
  });

  testWidgets('3a. Chave accessibility ausente -> faixa nao aparece', (tester) async {
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'usageStats': true},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsNothing);
  });

  testWidgets('3b. Erro no canal ao ler permissoes -> faixa nao aparece', (tester) async {
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => throw Exception('channel error'),
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsNothing);
  });

  testWidgets('4. Fora do Android -> nao aparece e nao chama o canal', (tester) async {
    var statusCalls = 0;
    var streamCalls = 0;
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: false,
        getPermissionsStatus: () async {
          statusCalls++;
          return {'accessibility': false};
        },
        watchSystemEvents: () {
          streamCalls++;
          return const Stream.empty();
        },
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsNothing);
    expect(statusCalls, 0);
    expect(streamCalls, 0);
  });

  testWidgets('5. Toque em "Ligar" -> chama uma vez a tela de Acessibilidade', (tester) async {
    var openCalls = 0;
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': false},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async {
          openCalls++;
          return true;
        },
      ),
    ));
    await tester.pumpAndSettle();

    await tester.tap(find.text('Ligar'));
    await tester.pump();

    expect(openCalls, 1);
  });

  testWidgets('6. Voltar ao app (resumed) com acessibilidade religada -> faixa some', (tester) async {
    var enabled = false;
    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': enabled},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.text(_kBannerText), findsOneWidget);

    enabled = true;
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpAndSettle();

    expect(find.text(_kBannerText), findsNothing);
  });

  testWidgets('7. Evento accessibility_changed enabled: true -> some na hora', (tester) async {
    final controller = StreamController<Map<String, dynamic>>.broadcast();
    addTearDown(controller.close);

    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': false},
        watchSystemEvents: () => controller.stream,
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.text(_kBannerText), findsOneWidget);

    controller.add({'type': 'accessibility_changed', 'enabled': true});
    await tester.pump(Duration.zero);
    await tester.pump();

    expect(find.text(_kBannerText), findsNothing);
  });

  testWidgets('8. Evento false e religa em 10 s -> nunca aparece', (tester) async {
    final controller = StreamController<Map<String, dynamic>>.broadcast();
    addTearDown(controller.close);
    var enabled = true;

    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': enabled},
        watchSystemEvents: () => controller.stream,
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.text(_kBannerText), findsNothing);

    enabled = false;
    controller.add({'type': 'accessibility_changed', 'enabled': false});
    await tester.pump(const Duration(seconds: 10));
    expect(find.text(_kBannerText), findsNothing);

    enabled = true;
    controller.add({'type': 'accessibility_changed', 'enabled': true});
    await tester.pump(const Duration(seconds: 10));

    expect(find.text(_kBannerText), findsNothing);
  });

  testWidgets('9. Evento false e segue desligada apos 15 s -> aparece', (tester) async {
    final controller = StreamController<Map<String, dynamic>>.broadcast();
    addTearDown(controller.close);
    var enabled = true;

    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': enabled},
        watchSystemEvents: () => controller.stream,
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();
    expect(find.text(_kBannerText), findsNothing);

    enabled = false;
    controller.add({'type': 'accessibility_changed', 'enabled': false});
    await tester.pump(const Duration(seconds: 14));
    expect(find.text(_kBannerText), findsNothing);

    await tester.pump(const Duration(seconds: 1));
    await tester.pumpAndSettle();
    expect(find.text(_kBannerText), findsOneWidget);
  });

  testWidgets('10. Widget descartado durante a espera -> sem erro', (tester) async {
    final controller = StreamController<Map<String, dynamic>>.broadcast();
    addTearDown(controller.close);

    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': true},
        watchSystemEvents: () => controller.stream,
        openAccessibilitySettings: () async => true,
      ),
    ));
    await tester.pumpAndSettle();

    controller.add({'type': 'accessibility_changed', 'enabled': false});
    await tester.pump(const Duration(seconds: 5));

    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump(const Duration(seconds: 15));

    expect(tester.takeException(), isNull);
  });

  testWidgets('11. 320 px com fonte 2,0 -> sem overflow e texto inteiro', (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(_wrap(
      AccessibilityOffBanner(
        isAndroid: true,
        getPermissionsStatus: () async => {'accessibility': false},
        watchSystemEvents: () => const Stream.empty(),
        openAccessibilitySettings: () async => true,
      ),
      width: 320,
      textScale: 2.0,
    ));
    await tester.pumpAndSettle();

    expect(tester.takeException(), isNull);
    final textFinder = find.text(_kBannerText);
    expect(textFinder, findsOneWidget);
    final textWidget = tester.widget<Text>(textFinder);
    expect(textWidget.maxLines, isNull);
    expect(find.text('Ligar'), findsOneWidget);
  });
}
