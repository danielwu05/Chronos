import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/chronos_icons.dart';
import 'package:chronos_app/widgets/rule_icons.dart';
import 'package:chronos_app/widgets/home_card_parts.dart';

void main() {
  group('ChronosStyleTokens iconWeight tests', () {
    test('All 8 styles configure the specified iconWeight correctly', () {
      final minimal = styleSpecFor(ChronosStyleId.minimalSlate);
      expect(minimal.light.iconWeight, PhosphorIconsStyle.light);
      expect(minimal.dark.iconWeight, PhosphorIconsStyle.light);

      final ios = styleSpecFor(ChronosStyleId.iosClean);
      expect(ios.light.iconWeight, PhosphorIconsStyle.regular);
      expect(ios.dark.iconWeight, PhosphorIconsStyle.regular);

      final tech = styleSpecFor(ChronosStyleId.techOps);
      expect(tech.light.iconWeight, PhosphorIconsStyle.thin);
      expect(tech.dark.iconWeight, PhosphorIconsStyle.thin);

      final warm = styleSpecFor(ChronosStyleId.warmStudio);
      expect(warm.light.iconWeight, PhosphorIconsStyle.regular);
      expect(warm.dark.iconWeight, PhosphorIconsStyle.regular);

      final brutalist = styleSpecFor(ChronosStyleId.brutalist);
      expect(brutalist.light.iconWeight, PhosphorIconsStyle.bold);
      expect(brutalist.dark.iconWeight, PhosphorIconsStyle.bold);

      final playful = styleSpecFor(ChronosStyleId.playful);
      expect(playful.light.iconWeight, PhosphorIconsStyle.fill);
      expect(playful.dark.iconWeight, PhosphorIconsStyle.fill);

      final aurora = styleSpecFor(ChronosStyleId.aurora);
      expect(aurora.light.iconWeight, PhosphorIconsStyle.duotone);
      expect(aurora.dark.iconWeight, PhosphorIconsStyle.duotone);

      final highContrast = styleSpecFor(ChronosStyleId.highContrast);
      expect(highContrast.light.iconWeight, PhosphorIconsStyle.bold);
      expect(highContrast.dark.iconWeight, PhosphorIconsStyle.bold);
    });

    test('copyWith and lerp preserve iconWeight', () {
      const tokens = ChronosStyleTokens.defaultLightTokens;
      final copied = tokens.copyWith(iconWeight: PhosphorIconsStyle.bold);
      expect(copied.iconWeight, PhosphorIconsStyle.bold);

      final lerped1 = tokens.lerp(tokens.copyWith(iconWeight: PhosphorIconsStyle.bold), 0.2);
      expect(lerped1.iconWeight, PhosphorIconsStyle.light);

      final lerped2 = tokens.lerp(tokens.copyWith(iconWeight: PhosphorIconsStyle.bold), 0.8);
      expect(lerped2.iconWeight, PhosphorIconsStyle.bold);
    });
  });

  group('ChronosGlyph and ChronosIcon tests', () {
    test('All ChronosGlyphs resolve to valid PhosphorIconData for all styles', () {
      for (final glyph in ChronosGlyph.values) {
        for (final style in PhosphorIconsStyle.values) {
          final data = glyph.iconData(style);
          expect(data, isNotNull);
          if (data is PhosphorDuotoneIconData) {
            expect(data.primary.codePoint, isPositive);
            expect(data.secondary.codePoint, isPositive);
          } else if (data is IconData) {
            expect(data.codePoint, isPositive);
          } else {
            fail('Expected IconData or PhosphorDuotoneIconData');
          }
        }
      }
    });

    testWidgets('ChronosIcon renders PhosphorIcon using context theme iconWeight', (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(
            extensions: const [
              ChronosStyleTokens.defaultLightTokens,
            ],
          ),
          home: const Scaffold(
            body: ChronosIcon(ChronosGlyph.hourglass),
          ),
        ),
      );

      final phosphorIconFinder = find.byType(PhosphorIcon);
      expect(phosphorIconFinder, findsOneWidget);

      final phosphorIcon = tester.widget<PhosphorIcon>(phosphorIconFinder);
      expect(phosphorIcon.icon, equals(ChronosGlyph.hourglass.iconData(PhosphorIconsStyle.light)));
    });
  });

  group('Rule icons catalog and legacy mapping tests', () {
    test('Catalog contains ~48 well-defined Phosphor choices', () {
      final pt = lookupAppLocalizations(const Locale('pt'));
      expect(kRuleIconChoices.length, greaterThanOrEqualTo(40));
      for (final choice in kRuleIconChoices) {
        expect(choice.name, isNotEmpty);
        expect(choice.localizedLabel(pt), isNotEmpty);
        expect(choice.category, isNotEmpty);
        for (final style in PhosphorIconsStyle.values) {
          final iconData = choice.iconForStyle(style);
          expect(iconData, isNotNull);
          if (iconData is PhosphorDuotoneIconData) {
            expect(iconData.primary.codePoint, isPositive);
            expect(iconData.secondary.codePoint, isPositive);
          } else if (iconData is IconData) {
            expect(iconData.codePoint, isPositive);
          } else {
            fail('Expected IconData or PhosphorDuotoneIconData');
          }
        }
      }
    });

    test('Legacy Material names map correctly to Phosphor equivalents', () {
      // Jogos
      expect(getRuleIconData('sports_esports'), equals(getRuleIconData('gameController')));
      expect(getRuleIconData('casino'), equals(getRuleIconData('diceSix')));
      expect(getRuleIconData('smart_toy'), equals(getRuleIconData('robot')));
      expect(getRuleIconData('extension'), equals(getRuleIconData('puzzlePiece')));

      // Vídeo & Social
      expect(getRuleIconData('movie'), equals(getRuleIconData('filmStrip')));
      expect(getRuleIconData('public'), equals(getRuleIconData('globe')));
      expect(getRuleIconData('share'), equals(getRuleIconData('shareNetwork')));
      expect(getRuleIconData('camera_alt'), equals(getRuleIconData('camera')));
      expect(getRuleIconData('chat'), equals(getRuleIconData('chatCenteredText')));

      // Trabalho & Estudo
      expect(getRuleIconData('school'), equals(getRuleIconData('graduationCap')));
      expect(getRuleIconData('work'), equals(getRuleIconData('briefcase')));
      expect(getRuleIconData('computer'), equals(getRuleIconData('desktop')));
      expect(getRuleIconData('code'), equals(getRuleIconData('code')));
      expect(getRuleIconData('edit_note'), equals(getRuleIconData('notepad')));
    });

    test('resolveRuleIcon falls back gracefully by targetType and block status', () {
      // Blocked completely
      final blocked = resolveRuleIcon(null, isBlocked: true);
      expect(blocked, equals(PhosphorIcons.prohibit));

      // Target types
      expect(resolveRuleIcon(null, targetType: 'SITE'), equals(PhosphorIcons.globe));
      expect(resolveRuleIcon(null, targetType: 'SITE_GROUP'), equals(PhosphorIcons.globe));
      expect(resolveRuleIcon(null, targetType: 'KEYWORD'), equals(PhosphorIcons.magnifyingGlass));
      expect(resolveRuleIcon(null, targetType: 'GROUP'), equals(PhosphorIcons.stack));
      expect(resolveRuleIcon(null, targetType: 'APP'), equals(PhosphorIcons.gameController));

      // Custom icon specified (both old and new name)
      expect(resolveRuleIcon('brain'), equals(getRuleIconData('brain')));
      expect(resolveRuleIcon('psychology'), equals(getRuleIconData('brain')));
    });

    test('getRuleIconLabel returns clean label for both new and legacy names', () {
      final pt = lookupAppLocalizations(const Locale('pt'));
      expect(getRuleIconLabel(null, pt), equals('Padrão'));
      expect(getRuleIconLabel('', pt), equals('Padrão'));
      expect(getRuleIconLabel('gameController', pt), contains('Jogos'));
      expect(getRuleIconLabel('sports_esports', pt), contains('Jogos'));
      expect(getRuleIconLabel('brain', pt), contains('Pesquisa'));
      expect(getRuleIconLabel('psychology', pt), contains('Pesquisa'));
    });
  });

  group('Rule icon display in widgets', () {
    testWidgets('HomeCardHeader renders PhosphorIcon with resolved rule icon', (tester) async {
      final icon = resolveRuleIcon('gameController');
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: HomeCardHeader(
              icon: icon,
              iconColor: Colors.blue,
              title: 'Jogos do Fim de Semana',
              badgeLabel: 'Ativo',
              badgeColor: Colors.green,
            ),
          ),
        ),
      );

      expect(find.text('Jogos do Fim de Semana'), findsOneWidget);
      expect(find.byType(PhosphorIcon), findsOneWidget);
      final rendered = tester.widget<PhosphorIcon>(find.byType(PhosphorIcon));
      expect(rendered.icon, equals(icon));
    });

    testWidgets('RuleIconWidget renders adaptively according to theme weight', (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(
            extensions: const [
              ChronosStyleTokens(
                background: Colors.white,
                sidebarBg: Colors.white,
                headerBg: Colors.white,
                cardBg: Colors.white,
                mutedBg: Colors.grey,
                border: Colors.black,
                text: Colors.black,
                mutedText: Colors.grey,
                primary: Colors.blue,
                onPrimary: Colors.white,
                accent: Colors.cyan,
                success: Colors.green,
                danger: Colors.red,
                warning: Colors.orange,
                onDanger: Colors.white,
                info: Colors.blue,
                focusRing: Colors.blue,
                fontBody: 'Inter',
                fontDisplay: 'Inter',
                fontMono: 'Mono',
                radiusSm: 4,
                radiusMd: 8,
                radiusLg: 12,
                borderWidth: 1,
                density: 1,
                shadow: ChronosShadow.none,
                iconWeight: PhosphorIconsStyle.bold,
              ),
            ],
          ),
          home: const Scaffold(
            body: RuleIconWidget(
              iconName: 'brain',
            ),
          ),
        ),
      );

      final iconFinder = find.byType(PhosphorIcon);
      expect(iconFinder, findsOneWidget);
      final widget = tester.widget<PhosphorIcon>(iconFinder);
      expect(widget.icon, equals(getRuleIconData('brain', PhosphorIconsStyle.bold)));
    });
  });
}
