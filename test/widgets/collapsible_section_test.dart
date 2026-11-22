import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/chronos_icons.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';

Widget _wrap(Widget child) {
  return MaterialApp(
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
    home: Scaffold(
      body: SingleChildScrollView(child: child),
    ),
  );
}

void main() {
  setUp(CollapsibleSectionState.resetSessionState);

  group('CollapsibleSection', () {
    testWidgets('starts expanded by default and can be toggled open and closed', (tester) async {
      bool? lastExpanded;

      await tester.pumpWidget(
        _wrap(
          CollapsibleSection(
            id: 'test_section',
            title: 'Notificações',
            icon: Icons.notifications,
            summary: '3 ativas',
            onExpandedChanged: (v) => lastExpanded = v,
            child: const Text('Conteúdo das notificações'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // 1. Starts expanded by default
      expect(find.text('Notificações'), findsOneWidget);
      expect(find.text('3 ativas'), findsOneWidget);
      expect(find.text('Conteúdo das notificações'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);

      // 2. Tap header collapses section
      await tester.tap(find.text('Notificações'));
      await tester.pumpAndSettle();

      expect(lastExpanded, isFalse);
      expect(find.text('Conteúdo das notificações'), findsNothing);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretDown), findsOneWidget);

      // 3. Tap header re-expands section
      await tester.tap(find.text('Notificações'));
      await tester.pumpAndSettle();

      expect(lastExpanded, isTrue);
      expect(find.text('Conteúdo das notificações'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);
    });

    testWidgets('forceExpanded (e.g. search query match) forces section open', (tester) async {
      await tester.pumpWidget(
        _wrap(
          const CollapsibleSection(
            id: 'search_target',
            title: 'Segurança',
            icon: Icons.security,
            initiallyExpanded: false,
            forceExpanded: false,
            child: Text('Opções de segurança'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Starts collapsed
      expect(find.text('Opções de segurança'), findsNothing);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretDown), findsOneWidget);

      // Search matches: forceExpanded becomes true
      await tester.pumpWidget(
        _wrap(
          const CollapsibleSection(
            id: 'search_target',
            title: 'Segurança',
            icon: Icons.security,
            initiallyExpanded: false,
            forceExpanded: true,
            child: Text('Opções de segurança'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Now section is opened by search
      expect(find.text('Opções de segurança'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);

      // Search cleared: forceExpanded becomes false
      await tester.pumpWidget(
        _wrap(
          const CollapsibleSection(
            id: 'search_target',
            title: 'Segurança',
            icon: Icons.security,
            initiallyExpanded: false,
            forceExpanded: false,
            child: Text('Opções de segurança'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Returns to collapsed state
      expect(find.text('Opções de segurança'), findsNothing);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretDown), findsOneWidget);
    });

    testWidgets('respects initiallyExpanded = false', (tester) async {
      await tester.pumpWidget(
        _wrap(
          const CollapsibleSection(
            id: 'collapsed_init',
            title: 'Avançado',
            icon: Icons.settings,
            initiallyExpanded: false,
            child: Text('Configurações avançadas'),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.text('Configurações avançadas'), findsNothing);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretDown), findsOneWidget);

      await tester.tap(find.text('Avançado'));
      await tester.pumpAndSettle();

      expect(find.text('Configurações avançadas'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);
    });
  });
}
