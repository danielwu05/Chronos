import 'dart:io';

import 'package:chronos_app/main.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  testWidgets(
    'wraps content in TooltipVisibility(visible: false) when accessibleNavigation is true',
    (tester) async {
      await tester.pumpWidget(
        MediaQuery(
          data: const MediaQueryData(accessibleNavigation: true),
          child: MaterialApp(
            builder: buildChronosAppContent,
            home: const Scaffold(body: Text('home')),
          ),
        ),
      );

      final finder = find.byWidgetPredicate(
        (w) => w is TooltipVisibility && !w.visible,
      );
      expect(finder, findsOneWidget);
    },
  );

  testWidgets(
    'does not wrap content in TooltipVisibility(visible: false) when accessibleNavigation is false',
    (tester) async {
      await tester.pumpWidget(
        MediaQuery(
          data: const MediaQueryData(accessibleNavigation: false),
          child: MaterialApp(
            builder: buildChronosAppContent,
            home: const Scaffold(body: Text('home')),
          ),
        ),
      );

      final finder = find.byWidgetPredicate(
        (w) => w is TooltipVisibility && !w.visible,
      );
      expect(finder, findsNothing);
    },
  );

  testWidgets(
    'IconButton keeps semantics label when accessibleNavigation is true via A11ySafeTooltip',
    (tester) async {
      final handle = tester.ensureSemantics();
      await tester.pumpWidget(
        MediaQuery(
          data: const MediaQueryData(accessibleNavigation: true),
          child: MaterialApp(
            builder: buildChronosAppContent,
            home: Scaffold(
              body: A11ySafeTooltip(
                message: 'X',
                child: IconButton(
                  icon: const Icon(Icons.close),
                  onPressed: () {},
                ),
              ),
            ),
          ),
        ),
      );

      expect(find.bySemanticsLabel('X'), findsOneWidget);
      expect(find.byType(Tooltip), findsNothing);
      handle.dispose();
    },
  );

  testWidgets(
    'A11ySafeTooltip uses Tooltip when accessibleNavigation is false',
    (tester) async {
      await tester.pumpWidget(
        const MediaQuery(
          data: MediaQueryData(accessibleNavigation: false),
          child: MaterialApp(
            home: Scaffold(
              body: A11ySafeTooltip(
                message: 'X',
                child: Icon(Icons.close),
              ),
            ),
          ),
        ),
      );

      final tooltipFinder = find.byType(Tooltip);
      expect(tooltipFinder, findsOneWidget);
      expect(tester.widget<Tooltip>(tooltipFinder).message, 'X');
    },
  );

  testWidgets(
    'A11ySafeTooltip with empty message renders no Tooltip and no extra label',
    (tester) async {
      final handle = tester.ensureSemantics();
      await tester.pumpWidget(
        const MediaQuery(
          data: MediaQueryData(accessibleNavigation: true),
          child: MaterialApp(
            home: Scaffold(
              body: A11ySafeTooltip(
                message: '',
                child: SizedBox(key: Key('child')),
              ),
            ),
          ),
        ),
      );

      expect(find.byType(Tooltip), findsNothing);
      expect(find.byKey(const Key('child')), findsOneWidget);
      final semanticsFinder = find.byWidgetPredicate(
        (w) => w is Semantics && w.properties.label == '',
      );
      expect(semanticsFinder, findsNothing);
      handle.dispose();
    },
  );

  test('no Tooltip( or tooltip: remains in lib/ outside a11y_safe_tooltip.dart', () {
    final libDir = Directory('lib');
    final pattern = RegExp(r'tooltip:|(?<![A-Za-z0-9_])Tooltip\(');
    final offenders = <String>[];

    for (final entity in libDir.listSync(recursive: true)) {
      if (entity is! File || !entity.path.endsWith('.dart')) continue;
      final normalized = entity.path.replaceAll('\\', '/');
      if (normalized.endsWith('lib/widgets/a11y_safe_tooltip.dart')) continue;
      final lines = entity.readAsLinesSync();
      for (var i = 0; i < lines.length; i++) {
        if (pattern.hasMatch(lines[i])) {
          offenders.add('$normalized:${i + 1}: ${lines[i].trim()}');
        }
      }
    }

    expect(offenders, isEmpty);
  });
}
