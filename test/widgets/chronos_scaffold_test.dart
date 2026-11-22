import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/breakpoints.dart';
import 'package:chronos_app/widgets/chronos_scaffold.dart';

void main() {
  group('ChronosBreakpoint', () {
    test('forWidth categorizes correctly according to spec §4.4', () {
      expect(ChronosBreakpoint.forWidth(599), ChronosBreakpoint.compact);
      expect(ChronosBreakpoint.forWidth(600), ChronosBreakpoint.medium);
      expect(ChronosBreakpoint.forWidth(1024), ChronosBreakpoint.medium);
      expect(ChronosBreakpoint.forWidth(1025), ChronosBreakpoint.expanded);
    });
  });

  group('ChronosScaffold', () {
    Widget buildScaffold({
      int selectedIndex = 0,
      ValueChanged<int>? onSelected,
      Widget? header,
      List<Widget>? pages,
    }) {
      return MaterialApp(
        home: ChronosScaffold(
          selectedIndex: selectedIndex,
          onSelected: onSelected ?? (_) {},
          destinations: const [
            ChronosDestination(
              icon: Icon(Icons.home_outlined),
              selectedIcon: Icon(Icons.home),
              label: 'Início',
            ),
            ChronosDestination(
              icon: Icon(Icons.bar_chart_outlined),
              selectedIcon: Icon(Icons.bar_chart),
              label: 'Métricas',
            ),
            ChronosDestination(
              icon: Icon(Icons.settings_outlined),
              selectedIcon: Icon(Icons.settings),
              label: 'Ajustes',
            ),
          ],
          pages: pages ??
              const [
                Text('Conteúdo Início'),
                Text('Conteúdo Métricas'),
                Text('Conteúdo Ajustes'),
              ],
          header: header,
        ),
      );
    }

    testWidgets('at 400x800 renders NavigationBar (compact)', (tester) async {
      tester.view.physicalSize = const Size(400, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(buildScaffold());

      expect(find.byType(NavigationBar), findsOneWidget);
      expect(find.byType(NavigationRail), findsNothing);
    });

    testWidgets('at 800x1000 renders NavigationRail with labelType none (medium)', (tester) async {
      tester.view.physicalSize = const Size(800, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(buildScaffold());

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(find.byType(NavigationBar), findsNothing);

      final rail = tester.widget<NavigationRail>(find.byType(NavigationRail));
      expect(rail.labelType, NavigationRailLabelType.none);
    });

    testWidgets('at 1400x900 renders sidebar with visible labels (expanded)', (tester) async {
      tester.view.physicalSize = const Size(1400, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(buildScaffold());

      expect(find.byType(NavigationBar), findsNothing);
      expect(find.byType(NavigationRail), findsNothing);
      expect(find.text('Início'), findsOneWidget);
      expect(find.text('Métricas'), findsOneWidget);
      expect(find.text('Ajustes'), findsOneWidget);
    });

    testWidgets('resizing preserves state of StatefulWidgets in pages across breakpoints', (tester) async {
      tester.view.physicalSize = const Size(1400, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int selectedIndex = 0;
      await tester.pumpWidget(
        StatefulBuilder(
          builder: (context, setState) {
            return buildScaffold(
              selectedIndex: selectedIndex,
              onSelected: (idx) => setState(() => selectedIndex = idx),
              pages: const [
                Text('Conteúdo Início'),
                Text('Conteúdo Métricas'),
                _CounterPage(),
              ],
            );
          },
        ),
      );

      // Em 1400×900, selecione índice 2, toque 3× → count: 3
      await tester.tap(find.text('Ajustes'));
      await tester.pumpAndSettle();
      expect(find.text('count: 0'), findsOneWidget);

      final incButton = find.byType(ElevatedButton);
      await tester.tap(incButton);
      await tester.pump();
      await tester.tap(incButton);
      await tester.pump();
      await tester.tap(incButton);
      await tester.pump();
      expect(find.text('count: 3'), findsOneWidget);

      // Redimensione para 400×800 → ainda count: 3
      tester.view.physicalSize = const Size(400, 800);
      await tester.pump();
      expect(find.text('count: 3'), findsOneWidget);

      // Depois para 800×1000 → ainda count: 3
      tester.view.physicalSize = const Size(800, 1000);
      await tester.pump();
      expect(find.text('count: 3'), findsOneWidget);
    });
  });
}

class _CounterPage extends StatefulWidget {
  const _CounterPage();

  @override
  State<_CounterPage> createState() => _CounterPageState();
}

class _CounterPageState extends State<_CounterPage> {
  int _count = 0;

  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        Text('count: $_count'),
        ElevatedButton(
          onPressed: () => setState(() => _count++),
          child: const Text('Incrementar'),
        ),
      ],
    );
  }
}
