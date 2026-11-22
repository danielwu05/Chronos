import 'dart:io';

import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

class _ParsedRustPalette {
  final String style;
  final bool dark;
  final int text;
  final int muted;
  final int primary;
  final int warning;
  final int danger;
  final int bg;
  final int card;
  final int line;
  final double radiusSm;
  final double radiusMd;
  final double borderWidth;

  const _ParsedRustPalette({
    required this.style,
    required this.dark,
    required this.text,
    required this.muted,
    required this.primary,
    required this.warning,
    required this.danger,
    required this.bg,
    required this.card,
    required this.line,
    required this.radiusSm,
    required this.radiusMd,
    required this.borderWidth,
  });
}

int _rgb24(Color c) => c.toARGB32() & 0xFFFFFF;

void main() {
  test('rust pill_theme.rs palette matches Dart ChronosStyleTokens exactly', () {
    final file = File('rust/src/pill_theme.rs');
    expect(file.existsSync(), isTrue, reason: 'rust/src/pill_theme.rs must exist');
    final source = file.readAsStringSync();

    final rowRegex = RegExp(
      r'\("([a-zA-Z]+)",\s*(true|false),\s*'
      r'(0x[0-9A-Fa-f]{6}),\s*(0x[0-9A-Fa-f]{6}),\s*(0x[0-9A-Fa-f]{6}),\s*'
      r'(0x[0-9A-Fa-f]{6}),\s*(0x[0-9A-Fa-f]{6}),\s*(0x[0-9A-Fa-f]{6}),\s*'
      r'(0x[0-9A-Fa-f]{6}),\s*(0x[0-9A-Fa-f]{6}),\s*'
      r'([0-9]+(?:\.[0-9]+)?),\s*([0-9]+(?:\.[0-9]+)?),\s*([0-9]+(?:\.[0-9]+)?)\)',
    );

    final matches = rowRegex.allMatches(source).toList();
    expect(matches.length, 16, reason: 'Expected 16 palette rows (8 styles x 2 brightnesses)');

    final parsed = <String, _ParsedRustPalette>{};
    for (final m in matches) {
      final style = m.group(1)!;
      final dark = m.group(2)! == 'true';
      final key = '$style:${dark ? 'dark' : 'light'}';
      expect(parsed.containsKey(key), isFalse, reason: 'Duplicate Rust palette row: $key');

      parsed[key] = _ParsedRustPalette(
        style: style,
        dark: dark,
        text: int.parse(m.group(3)!),
        muted: int.parse(m.group(4)!),
        primary: int.parse(m.group(5)!),
        warning: int.parse(m.group(6)!),
        danger: int.parse(m.group(7)!),
        bg: int.parse(m.group(8)!),
        card: int.parse(m.group(9)!),
        line: int.parse(m.group(10)!),
        radiusSm: double.parse(m.group(11)!),
        radiusMd: double.parse(m.group(12)!),
        borderWidth: double.parse(m.group(13)!),
      );
    }

    for (final spec in chronosStyleCatalog) {
      for (final brightness in [Brightness.light, Brightness.dark]) {
        final isDark = brightness == Brightness.dark;
        final key = '${spec.id.name}:${isDark ? 'dark' : 'light'}';
        final rust = parsed[key];
        expect(rust, isNotNull, reason: 'Missing Rust palette row for $key');

        final dart = spec.tokens(brightness);
        expect(rust!.text, _rgb24(dart.text), reason: '$key text');
        expect(rust.muted, _rgb24(dart.mutedText), reason: '$key muted');
        expect(rust.primary, _rgb24(dart.primary), reason: '$key primary');
        expect(rust.warning, _rgb24(dart.warning), reason: '$key warning');
        expect(rust.danger, _rgb24(dart.danger), reason: '$key danger');
        expect(rust.bg, _rgb24(dart.background), reason: '$key bg');
        expect(rust.card, _rgb24(dart.cardBg), reason: '$key card');
        expect(rust.line, _rgb24(dart.border), reason: '$key line');
        expect(rust.radiusSm, dart.radiusSm, reason: '$key radius_sm');
        expect(rust.radiusMd, dart.radiusMd, reason: '$key radius_md');
        expect(rust.borderWidth, dart.borderWidth, reason: '$key border_width');
      }
    }
  });
}
