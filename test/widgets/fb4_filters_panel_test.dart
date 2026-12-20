import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/focused_filters_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

// FB-4: painel flutuante de filtros dentro do Navegador focado (só Android — decisão do usuário).
// Anti-Burla "só endurecer": quem decide é o núcleo (`set_focus_filters` devolve success=false ao
// afrouxar com Anti-Burla); o painel tem de respeitar a resposta e mostrar o aviso.

FocusFiltersDto _f({bool igBlockReels = false, bool ytBlockShorts = false}) => FocusFiltersDto(
      blockShorts: false,
      grayscaleMode: false,
      educationalOnly: false,
      blockFeed: false,
      blockComments: false,
      blockNotifications: false,
      ytBlockShorts: ytBlockShorts,
      ytBlockPlayables: false,
      ytEducationalMode: false,
      ytBlockSidebar: false,
      ytBlockComments: false,
      ytShowOnlyEnabled: false,
      ytShowOnlyTypes: const ['musica'],
      igBlockReels: igBlockReels,
      igBlockFeed: false,
      igBlockComments: false,
      ttBlockFeed: false,
      rdBlockFeed: false,
      rdBlockComments: false,
      rdBlockNsfw: false,
      twBlockFeed: false,
      twBlockTrends: false,
      twBlockSensitive: false,
      liBlockFeed: false,
      globalGrayscale: false,
      globalBlockNotifications: false,
      hudAlpha: 0.94,
      hudHideToEye: true,
      hudScale: 1.0,
      launcherFilterEnabled: false,
      launcherBlockedTags: const [],
      launcherBlockedNames: const [],
    );

class _Store {
  FocusFiltersDto value;
  bool antiCheat;
  final List<FocusFiltersDto> saved = [];
  int nudges = 0;
  _Store(this.value, {this.antiCheat = false});

  Future<ActionFeedback> save(FocusFiltersDto next) async {
    // Imita o núcleo: com Anti-Burla, desligar (afrouxar) é recusado.
    final loosens = (value.ytBlockShorts && !next.ytBlockShorts) || (value.igBlockReels && !next.igBlockReels);
    if (antiCheat && loosens) {
      return const ActionFeedback(success: false, message: 'Modo Anti-Burla está ativo!');
    }
    saved.add(next);
    value = next;
    return const ActionFeedback(success: true, message: 'ok');
  }
}

Widget _app(Widget child) => MaterialApp(
      locale: const Locale('pt'),
      supportedLocales: AppLocalizations.supportedLocales,
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      home: Scaffold(body: Stack(children: [const Positioned.fill(child: ColoredBox(color: Colors.black)), child])),
    );

Widget _panel(_Store s) => FocusedFiltersPanel(
      loadFilters: () async => s.value,
      saveFilters: s.save,
      onSaved: () => s.nudges++,
    );

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('FB-4: começa recolhido; tocar expande; tocar fora recolhe', (tester) async {
    final s = _Store(_f());
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('focused_filters_pill')), findsOneWidget);
    expect(find.byKey(const ValueKey('focused_filters_panel')), findsNothing);

    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('focused_filters_panel')), findsOneWidget);

    await tester.tapAt(const Offset(4, 4));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('focused_filters_panel')), findsNothing);
  });

  testWidgets('FB-4: mostra os serviços com filtro (sem Facebook)', (tester) async {
    final s = _Store(_f());
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    for (final id in ['youtube', 'instagram', 'tiktok', 'reddit', 'x', 'linkedin']) {
      expect(find.byKey(ValueKey('ff_group_$id'), skipOffstage: false), findsOneWidget, reason: id);
    }
    expect(find.textContaining('Facebook', skipOffstage: false), findsNothing);
  });

  testWidgets('FB-4: ligar filtro grava e avisa (reaplica na página pelo FB-3)', (tester) async {
    final s = _Store(_f());
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    await tester.pumpAndSettle();
    expect(s.saved.single.igBlockReels, isTrue);
    expect(s.nudges, 1);
    final sw = tester.widget<Switch>(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    expect(sw.value, isTrue);
  });

  testWidgets('FB-4: Anti-Burla ligado + desligar → recusado, valor não muda, aviso aparece', (tester) async {
    final s = _Store(_f(igBlockReels: true), antiCheat: true);
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    await tester.pumpAndSettle();
    expect(s.saved, isEmpty);
    expect(s.nudges, 0);
    expect(tester.widget<Switch>(find.byKey(const ValueKey('ff_switch_igBlockReels'))).value, isTrue);
    expect(find.text('Modo Anti-Burla está ativo!'), findsOneWidget);
  });

  testWidgets('FB-4: Anti-Burla ligado + ligar → permitido', (tester) async {
    final s = _Store(_f(), antiCheat: true);
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    await tester.pumpAndSettle();
    expect(s.saved.single.igBlockReels, isTrue);
  });

  testWidgets('FB-4: Anti-Burla desligado → liga e desliga', (tester) async {
    final s = _Store(_f());
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const ValueKey('ff_switch_igBlockReels')));
    await tester.pumpAndSettle();
    expect(s.saved.map((f) => f.igBlockReels).toList(), [true, false]);
  });

  testWidgets('FB-4: tela pequena (320x480) e paisagem não estouram o painel', (tester) async {
    for (final size in [const Size(320, 480), const Size(800, 360)]) {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1.0;
      final s = _Store(_f());
      await tester.pumpWidget(const SizedBox()); // estado novo a cada tamanho
      await tester.pumpWidget(_app(_panel(s)));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('focused_filters_pill')));
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull, reason: '$size');
      final rect = tester.getRect(find.byKey(const ValueKey('focused_filters_panel')));
      expect(rect.bottom <= size.height && rect.right <= size.width && rect.top >= 0 && rect.left >= 0, isTrue,
          reason: '$size → $rect');
    }
    addTearDown(tester.view.reset);
  });

  testWidgets('FB-4: arrastar a pílula mantém dentro da tela', (tester) async {
    final s = _Store(_f());
    await tester.pumpWidget(_app(_panel(s)));
    await tester.pumpAndSettle();
    await tester.drag(find.byKey(const ValueKey('focused_filters_pill')), const Offset(5000, -5000));
    await tester.pumpAndSettle();
    final r = tester.getRect(find.byKey(const ValueKey('focused_filters_pill')));
    final screen = tester.view.physicalSize / tester.view.devicePixelRatio;
    expect(r.left >= 0 && r.top >= 0 && r.right <= screen.width && r.bottom <= screen.height, isTrue, reason: '$r');
  });
}
