// Every visible text in the migrated screens must be legible against what is painted behind it,
// in all 8 styles × light/dark. Guards against "white text on a light background" regressions.
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show themeModeNotifier, HomeScreen;
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/src/rust/api/simple.dart' show OnboardingStateDto;
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/appearance_section.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';

import 'support/fake_rust_api.dart';

/// Minimum contrast for any text (WCAG large text / UI components).
const double _minContrast = 3.0;

/// Text drawn with less opacity than this is treated as intentionally disabled.
const double _disabledAlpha = 0.5;

Color _blend(Color fg, Color bg) => Color.alphaBlend(fg, bg);

/// The color painted behind [ro]: nearest ancestor that paints an opaque fill; translucent fills are
/// composed over whatever is behind them. Falls back to [fallback] (scaffold background).
Color _backgroundOf(RenderObject ro, Color fallback) {
  final layers = <Color>[];
  RenderObject? node = ro.parent;
  while (node != null) {
    Color? c;
    if (node is RenderDecoratedBox) {
      final d = node.decoration;
      if (d is BoxDecoration && d.color != null && d.gradient == null) c = d.color;
    } else if (node is RenderPhysicalModel) {
      c = node.color;
    } else if (node is RenderPhysicalShape) {
      c = node.color;
    } else if (node.runtimeType.toString() == '_RenderColoredBox') {
      c = (node as dynamic).color as Color;
    }
    if (c != null && c.a > 0) {
      layers.add(c);
      if (c.a >= 0.999) break;
    }
    node = node.parent;
  }
  var bg = fallback;
  for (final c in layers.reversed) {
    bg = _blend(c, bg);
  }
  return bg;
}

Color? _textColor(RenderParagraph p) {
  Color? found;
  p.text.visitChildren((span) {
    if (span is TextSpan && (span.text ?? '').trim().isNotEmpty && span.style?.color != null) {
      found = span.style!.color;
      return false;
    }
    return true;
  });
  return found ?? p.text.style?.color;
}

String _hex(Color c) => '#${(c.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

String _plain(RenderParagraph p) => p.text.toPlainText().trim();

Future<void> _checkScreen(WidgetTester tester, String name, Widget Function() body, {bool realIo = false}) async {
  tester.view.physicalSize = const Size(1366, 768);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);

  final failures = <String>[];
  for (final style in ChronosStyleId.values) {
    for (final brightness in Brightness.values) {
      activeStyle.value = style;
      themeModeNotifier.value = brightness == Brightness.dark ? ThemeMode.dark : ThemeMode.light;
      final theme = styleSpecFor(style).toThemeData(brightness);
      final app = MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: theme,
        home: body(),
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
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      await tester.pump(const Duration(milliseconds: 300));
      tester.takeException();

      final root = tester.binding.renderViews.first;
      void visit(RenderObject ro) {
        if (ro is RenderParagraph && ro.hasSize && ro.size.width > 0 && _plain(ro).isNotEmpty) {
          final fg = _textColor(ro);
          if (fg != null && fg.a >= _disabledAlpha) {
            final bg = _backgroundOf(ro, theme.scaffoldBackgroundColor);
            final ratio = contrastRatio(_blend(fg, bg), bg);
            if (ratio < _minContrast) {
              final raw = _plain(ro);
              final text = raw.runes.every((r) => r >= 0xE000 && r <= 0xF8FF) ? "(ícone)" : raw;
              failures.add('$name · ${style.name}/${brightness.name} · '
                  '"${text.length > 40 ? '${text.substring(0, 40)}…' : text}" '
                  'contraste ${ratio.toStringAsFixed(2)} (texto ${_hex(_blend(fg, bg))} sobre ${_hex(bg)})');
            }
          }
        }
        ro.visitChildren(visit);
      }

      root.visitChildren(visit);
    }
  }
  expect(failures, isEmpty, reason: 'Textos ilegíveis:\n${failures.join('\n')}');
}

void main() {
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));
  setUp(AppearanceSectionState.resetSessionState);

  testWidgets('Aparência: texto legível', (tester) async {
    await _checkScreen(tester, 'Aparência',
        () => const Scaffold(body: SingleChildScrollView(child: AppearanceSection())));
  });

  testWidgets('Métricas: texto legível', (tester) async {
    await _checkScreen(tester, 'Métricas', () => const Scaffold(body: AnalyticsView()));
  });

  testWidgets('Regras: texto legível', (tester) async {
    await _checkScreen(
        tester,
        'Regras',
        () => Scaffold(
              body: RulesView(activeEntityId: 'youtube.com', onSelectEntity: (_) {}, onRulesUpdated: () {}),
            ));
  });

  testWidgets('Adicionar bloqueio: texto legível', (tester) async {
    await _checkScreen(tester, 'AddBlockDialog', () => const Scaffold(body: AddBlockDialog()));
  });

  testWidgets('Configurações: texto legível', (tester) async {
    await _checkScreen(
        tester,
        'Configurações',
        () => Scaffold(body: GeneralSettingsView(onResetOnboarding: () {}, onSettingsChanged: () {})),
        realIo: true);
  });

  testWidgets('Início: texto legível', (tester) async {
    await _checkScreen(
        tester,
        'Início',
        () => HomeScreen(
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
            ));
  });

  testWidgets('Anti-Burla: texto legível', (tester) async {
    await _checkScreen(tester, 'Anti-Burla', () => Scaffold(body: AntiCheatDialog(onStateChanged: () {})));
  });

  testWidgets('Onboarding: texto legível', (tester) async {
    await _checkScreen(tester, 'Onboarding', () => OnboardingScreen(onOnboardingCompleted: () {}));
  });

  testWidgets('Onboarding: texto legível', (tester) async {
    await _checkScreen(tester, 'Onboarding', () => OnboardingScreen(onOnboardingCompleted: () {}));
  });
}
