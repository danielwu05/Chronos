import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/main.dart' show themeModeNotifier;
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/chronos_icons.dart';
import 'package:chronos_app/widgets/appearance_section.dart';

void main() {
  Widget buildTestApp({
    ValueChanged<String>? onStyleChanged,
    ValueChanged<String>? onModeChanged,
    bool initiallyExpanded = true,
  }) {
    return MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(activeStyle.value).toThemeData(Brightness.dark),
      home: Scaffold(
        body: SingleChildScrollView(
          child: AppearanceSection(
            onStyleChanged: onStyleChanged,
            onModeChanged: onModeChanged,
            initiallyExpanded: initiallyExpanded,
          ),
        ),
      ),
    );
  }

  group('AppearanceSection', () {
    setUp(AppearanceSectionState.resetSessionState);
    testWidgets(
        'starts expanded with grid, collapses on tap, expands back, and summary updates on style change',
        (tester) async {
      tester.view.physicalSize = const Size(1200, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      String? selectedStyle;
      activeStyle.value = ChronosStyleId.minimalSlate;
      themeModeNotifier.value = ThemeMode.dark;

      await tester.pumpWidget(buildTestApp(
        onStyleChanged: (style) => selectedStyle = style,
      ));
      await tester.pumpAndSettle();

      // 1. Starts expanded: GridView present, summary shows "Minimalista · Escuro"
      expect(find.byType(GridView), findsOneWidget);
      expect(find.text('Aparência'), findsOneWidget);
      expect(find.text('Minimalista · Escuro'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.palette), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);
      expect(find.text('Minimalista'), findsOneWidget);
      expect(find.text('Estilo iOS'), findsOneWidget);
      expect(find.text('Tecnológico'), findsOneWidget);
      expect(find.text('Warm Studio'), findsOneWidget);
      expect(find.text('Brutalista'), findsOneWidget);
      expect(find.text('Lúdico'), findsOneWidget);
      expect(find.text('Aurora'), findsOneWidget);
      expect(find.text('Alto Contraste'), findsOneWidget);

      // 2. Tapping Aurora updates active style and the header summary
      await tester.tap(find.text('Aurora'));
      await tester.pumpAndSettle();

      expect(activeStyle.value, ChronosStyleId.aurora);
      expect(selectedStyle, 'aurora');
      expect(find.text('Aurora · Escuro'), findsOneWidget);

      // 3. Tap header collapses
      await tester.tap(find.text('Aparência'));
      await tester.pumpAndSettle();

      expect(find.byType(GridView), findsNothing);
      expect(find.text('Aurora · Escuro'), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretDown), findsOneWidget);

      // 4. Tap header again expands
      await tester.tap(find.text('Aparência'));
      await tester.pumpAndSettle();

      expect(find.byType(GridView), findsOneWidget);
      expect(find.byWidgetPredicate((w) => w is ChronosIcon && w.glyph == ChronosGlyph.caretUp), findsOneWidget);
    });

    testWidgets('renders 1 column in compact, 2 in medium, 4 in expanded when open',
        (tester) async {
      // Compact: < 600
      tester.view.physicalSize = const Size(500, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(buildTestApp());
      await tester.pumpAndSettle();

      final gridCompact = tester.widget<GridView>(find.byType(GridView));
      final delegateCompact =
          gridCompact.gridDelegate as SliverGridDelegateWithFixedCrossAxisCount;
      expect(delegateCompact.crossAxisCount, 1);

      // Medium: 600..1024
      tester.view.physicalSize = const Size(800, 800);
      await tester.pumpWidget(buildTestApp());
      await tester.pumpAndSettle();

      final gridMedium = tester.widget<GridView>(find.byType(GridView));
      final delegateMedium =
          gridMedium.gridDelegate as SliverGridDelegateWithFixedCrossAxisCount;
      expect(delegateMedium.crossAxisCount, 2);

      // Expanded: > 1024
      tester.view.physicalSize = const Size(1200, 800);
      await tester.pumpWidget(buildTestApp());
      await tester.pumpAndSettle();

      final gridExpanded = tester.widget<GridView>(find.byType(GridView));
      final delegateExpanded =
          gridExpanded.gridDelegate as SliverGridDelegateWithFixedCrossAxisCount;
      expect(delegateExpanded.crossAxisCount, 4);
    });

    testWidgets('changes theme mode via SegmentedButton and calls onModeChanged',
        (tester) async {
      tester.view.physicalSize = const Size(1200, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      String? changedMode;
      themeModeNotifier.value = ThemeMode.dark;

      await tester.pumpWidget(buildTestApp(
        onModeChanged: (mode) => changedMode = mode,
      ));
      await tester.pumpAndSettle();

      expect(find.text('Modo Claro'), findsOneWidget);
      await tester.tap(find.text('Modo Claro'));
      await tester.pumpAndSettle();

      expect(themeModeNotifier.value, ThemeMode.light);
      expect(changedMode, 'light');
    });
  });
}
