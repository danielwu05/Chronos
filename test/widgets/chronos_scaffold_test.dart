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

    testWidgets('expanded sidebar has no Tooltip on destination items', (tester) async {
      tester.view.physicalSize = const Size(1400, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(buildScaffold());

      final sidebarList = find.byType(ListView);
      expect(sidebarList, findsOneWidget);
      expect(
        find.descendant(of: sidebarList, matching: find.byType(Tooltip)),
        findsNothing,
      );
    });

    testWidgets('collapsed menu (medium) keeps accessible Semantics labels on each item',
        (tester) async {
      tester.view.physicalSize = const Size(800, 1000);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final semanticsHandle = tester.ensureSemantics();

      await tester.pumpWidget(buildScaffold());

      final rail = find.byType(NavigationRail);
      expect(
        find.descendant(of: rail, matching: find.bySemanticsLabel(RegExp('Início'))),
        findsOneWidget,
      );
      expect(
        find.descendant(of: rail, matching: find.bySemanticsLabel(RegExp('Métricas'))),
        findsOneWidget,
      );
      expect(
        find.descendant(of: rail, matching: find.bySemanticsLabel(RegExp('Ajustes'))),
        findsOneWidget,
      );
      semanticsHandle.dispose();
    });

    testWidgets('599 px uses compact layout with appBar', (tester) async {
      tester.view.physicalSize = const Size(599, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int abTaps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
            ],
            pages: const [Text('P1'), Text('P2')],
            appBar: AppBar(
              actions: [
                IconButton(
                  icon: const Icon(Icons.shield),
                  tooltip: 'Anti-Burla',
                  onPressed: () => abTaps++,
                ),
              ],
            ),
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.dark_mode),
                  label: const Text('Modo Escuro'),
                  onPressed: () {},
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.shield),
                  label: const Text('Anti-Burla'),
                  onPressed: () => abTaps++,
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.byType(AppBar), findsOneWidget);
      expect(find.byType(NavigationRail), findsNothing);
      await tester.tap(find.byTooltip('Anti-Burla'));
      expect(abTaps, 1);
    });

    testWidgets('600 px (medium) shows tappable Anti-Burla action', (tester) async {
      tester.view.physicalSize = const Size(600, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int abTaps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
            ],
            pages: const [Text('P1'), Text('P2')],
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  icon: const Icon(Icons.dark_mode),
                  tooltip: 'Modo Escuro',
                  onPressed: () {},
                ),
                IconButton(
                  icon: const Icon(Icons.shield),
                  tooltip: 'Anti-Burla',
                  onPressed: () => abTaps++,
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(find.byTooltip('Anti-Burla'), findsOneWidget);
      await tester.tap(find.byTooltip('Anti-Burla'));
      expect(abTaps, 1);
    });

    testWidgets('800 px (medium) shows tappable Anti-Burla and theme actions', (tester) async {
      tester.view.physicalSize = const Size(800, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int abTaps = 0;
      int themeTaps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
            ],
            pages: const [Text('P1'), Text('P2')],
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.dark_mode),
                  label: const Text('Modo Escuro'),
                  onPressed: () => themeTaps++,
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.shield),
                  label: const Text('Anti-Burla'),
                  onPressed: () => abTaps++,
                ),
              ],
            ),
            compactSidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  icon: const Icon(Icons.dark_mode),
                  tooltip: 'Modo Escuro',
                  onPressed: () => themeTaps++,
                ),
                IconButton(
                  icon: const Icon(Icons.shield),
                  tooltip: 'Anti-Burla',
                  onPressed: () => abTaps++,
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(tester.takeException(), isNull);
      await tester.tap(find.byTooltip('Anti-Burla'));
      await tester.tap(find.byTooltip('Modo Escuro'));
      expect(abTaps, 1);
      expect(themeTaps, 1);
    });

    testWidgets('1024 px (medium boundary) shows tappable Anti-Burla and theme actions', (tester) async {
      tester.view.physicalSize = const Size(1024, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int abTaps = 0;
      int themeTaps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
            ],
            pages: const [Text('P1'), Text('P2')],
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.dark_mode),
                  label: const Text('Modo Escuro'),
                  onPressed: () => themeTaps++,
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.shield),
                  label: const Text('Anti-Burla'),
                  onPressed: () => abTaps++,
                ),
              ],
            ),
            compactSidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  icon: const Icon(Icons.dark_mode),
                  tooltip: 'Modo Escuro',
                  onPressed: () => themeTaps++,
                ),
                IconButton(
                  icon: const Icon(Icons.shield),
                  tooltip: 'Anti-Burla',
                  onPressed: () => abTaps++,
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(tester.takeException(), isNull);
      await tester.tap(find.byTooltip('Anti-Burla'));
      await tester.tap(find.byTooltip('Modo Escuro'));
      expect(abTaps, 1);
      expect(themeTaps, 1);
    });

    testWidgets('1025 px (expanded) renders full sidebarFooter', (tester) async {
      tester.view.physicalSize = const Size(1025, 800);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
            ],
            pages: const [Text('P1'), Text('P2')],
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.dark_mode),
                  label: const Text('Modo Escuro'),
                  onPressed: () {},
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.shield),
                  label: const Text('Anti-Burla'),
                  onPressed: () {},
                ),
              ],
            ),
          ),
        ),
      );

      expect(find.byType(NavigationRail), findsNothing);
      expect(find.text('Modo Escuro'), findsOneWidget);
      expect(find.text('Anti-Burla'), findsOneWidget);
    });

    testWidgets('800x400 (medium, short height) keeps actions reachable without overflow', (tester) async {
      tester.view.physicalSize = const Size(800, 400);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      int abTaps = 0;
      int themeTaps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: ChronosScaffold(
            selectedIndex: 0,
            onSelected: (_) {},
            destinations: const [
              ChronosDestination(icon: Icon(Icons.home), label: 'Início'),
              ChronosDestination(icon: Icon(Icons.bar_chart), label: 'Métricas'),
              ChronosDestination(icon: Icon(Icons.block), label: 'Bloqueios'),
              ChronosDestination(icon: Icon(Icons.timer), label: 'Pomodoro'),
              ChronosDestination(icon: Icon(Icons.warning), label: 'Nuke'),
              ChronosDestination(icon: Icon(Icons.storage), label: 'SQLite'),
            ],
            pages: const [
              Text('P1'),
              Text('P2'),
              Text('P3'),
              Text('P4'),
              Text('P5'),
              Text('P6'),
            ],
            sidebarFooter: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                IconButton(
                  icon: const Icon(Icons.dark_mode),
                  tooltip: 'Modo Escuro',
                  onPressed: () => themeTaps++,
                ),
                IconButton(
                  icon: const Icon(Icons.shield),
                  tooltip: 'Anti-Burla',
                  onPressed: () => abTaps++,
                ),
              ],
            ),
          ),
        ),
      );

      expect(tester.takeException(), isNull);
      final abFinder = find.byTooltip('Anti-Burla');
      final themeFinder = find.byTooltip('Modo Escuro');
      expect(abFinder, findsOneWidget);
      expect(themeFinder, findsOneWidget);
      await tester.ensureVisible(abFinder);
      await tester.tap(abFinder);
      await tester.ensureVisible(themeFinder);
      await tester.tap(themeFinder);
      expect(abTaps, 1);
      expect(themeTaps, 1);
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
