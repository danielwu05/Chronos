import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

const _registeredFonts = {
  'AtkinsonHyperlegible',
  'Caveat',
  'Fredoka',
  'Geist',
  'GeistMono',
  'Inter',
  'JetBrainsMono',
  'Manrope',
  'Nunito',
  'Sora',
  'SpaceGrotesk',
};

void main() {
  test('catalog has 8 styles with unique ids', () {
    expect(chronosStyleCatalog.length, equals(8));
    final ids = chronosStyleCatalog.map((s) => s.id).toSet();
    expect(ids.length, equals(8));
    expect(ids, equals(ChronosStyleId.values.toSet()));
  });

  test('every theme meets contrast', () {
    for (final spec in chronosStyleCatalog) {
      final min = spec.id == ChronosStyleId.highContrast ? 7.0 : 4.5;
      for (final brightness in Brightness.values) {
        final t = spec.tokens(brightness);
        final label = '${spec.id.name} (${brightness.name})';

        expect(
          contrastRatio(t.text, t.background),
          greaterThanOrEqualTo(min),
          reason: '$label text/background',
        );
        expect(
          contrastRatio(t.text, t.cardBg),
          greaterThanOrEqualTo(min),
          reason: '$label text/cardBg',
        );
        expect(
          contrastRatio(t.mutedText, t.cardBg),
          greaterThanOrEqualTo(min),
          reason: '$label mutedText/cardBg',
        );
        expect(
          contrastRatio(t.onPrimary, t.primary),
          greaterThanOrEqualTo(min),
          reason: '$label onPrimary/primary',
        );
        expect(
          contrastRatio(t.onDanger, t.danger),
          greaterThanOrEqualTo(min),
          reason: '$label onDanger/danger',
        );
      }
    }
  });

  test('semantic colors are legible as text/icons on surfaces (>= 3:1)', () {
    final failures = <String>[];
    for (final spec in chronosStyleCatalog) {
      for (final brightness in Brightness.values) {
        final t = spec.tokens(brightness);
        final fgs = {
          'primary': t.primary,
          'accent': t.accent,
          'success': t.success,
          'warning': t.warning,
          'danger': t.danger,
          'info': t.info,
          'mutedText': t.mutedText,
        };
        final bgs = {'cardBg': t.cardBg, 'background': t.background, 'mutedBg': t.mutedBg};
        fgs.forEach((fn, fg) => bgs.forEach((bn, bg) {
              final r = contrastRatio(fg, bg);
              if (r < 3.0) failures.add('${spec.id.name}/${brightness.name}: $fn on $bn = ${r.toStringAsFixed(2)}');
            }));
      }
    }
    expect(failures, isEmpty, reason: failures.join('\n'));
  });

  test('fonts are registered families', () {
    for (final spec in chronosStyleCatalog) {
      for (final brightness in Brightness.values) {
        final t = spec.tokens(brightness);
        expect(_registeredFonts, contains(t.fontBody));
        expect(_registeredFonts, contains(t.fontDisplay));
        expect(_registeredFonts, contains(t.fontMono));
      }
    }
  });

  testWidgets('space scale', (tester) async {
    final tokens = ChronosStyleTokens.defaultLightTokens.copyWith(density: 1.0);
    late double s1;
    late double s4;
    late double s8;
    late ChronosStyleTokens resolvedTokens;
    late TextTheme resolvedText;

    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData(extensions: [tokens]),
        home: Builder(
          builder: (context) {
            s1 = context.space(1);
            s4 = context.space(4);
            s8 = context.space(8);
            resolvedTokens = context.tokens;
            resolvedText = context.text;
            return const SizedBox.shrink();
          },
        ),
      ),
    );

    expect(s1, equals(4.0));
    expect(s4, equals(16.0));
    expect(s8, equals(48.0));
    expect(resolvedTokens, equals(tokens));
    expect(resolvedText, isA<TextTheme>());
  });

  test('contrastRatio(black, white) is ~21.0', () {
    expect(contrastRatio(Colors.black, Colors.white), closeTo(21.0, 0.01));
    expect(contrastRatio(Colors.white, Colors.black), closeTo(21.0, 0.01));
  });
}
