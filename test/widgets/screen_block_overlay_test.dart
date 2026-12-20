import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/screen_block_overlay.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrapWithApp(Widget child) {
  return MaterialApp(
    locale: const Locale('pt'),
    supportedLocales: AppLocalizations.supportedLocales,
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
    home: child,
  );
}

ScreenAlertDto _adultAlert(int seq, {String address = '0xabc123', String name = 'firefox'}) {
  return ScreenAlertDto(
    seq: seq,
    atMs: DateTime.now().millisecondsSinceEpoch,
    kind: 'adult',
    name: name,
    reason: '',
    address: address,
    entityId: '',
    breathSeconds: 0,
  );
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  testWidgets('repeated alerts for the same window do not restart the unlock countdown', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );
    var coverCalls = 0;

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {
            coverCalls++;
          },
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          closeWindow: (_) async {},
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    // First alert arrives (seq 1) -> countdown starts at 5 s.
    current = _adultAlert(1, address: '0xabc');
    await tester.pump(const Duration(seconds: 1));
    expect(coverCalls, 1);
    expect(find.text('Entendi, voltar (5)'), findsOneWidget);

    // Tick 2 seconds -> countdown at 3 s; then repeated alert (seq 2) for SAME window arrives.
    await tester.pump(const Duration(seconds: 2));
    expect(find.text('Entendi, voltar (3)'), findsOneWidget);

    current = _adultAlert(2, address: '0xabc');
    await tester.pump(const Duration(seconds: 1));
    // Must keep ticking down (now 2 s), NOT reset back to 5 s.
    expect(find.text('Entendi, voltar (2)'), findsOneWidget);

    // Tick 2 more seconds -> countdown reaches 0 and unlock button is enabled.
    await tester.pump(const Duration(seconds: 2));
    final backButton = tester.widget<FilledButton>(
      find.widgetWithText(FilledButton, 'Entendi, voltar'),
    );
    expect(backButton.onPressed, isNotNull);
  });

  testWidgets('close window button appears immediately and invokes closeWindow fake', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );
    final closed = <String>[];
    var dismissed = 0;

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          onCoverScreen: () async {},
          onDismissScreen: () async {
            dismissed++;
          },
          isWindowVisible: () async => true,
          closeWindow: (addr) async {
            closed.add(addr);
          },
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = _adultAlert(1, address: '0xdeadbeef');
    await tester.pump(const Duration(seconds: 1));

    // Close window button appears immediately while back button is still locked at 5 s.
    expect(find.text('Entendi, voltar (5)'), findsOneWidget);
    final closeFinder = find.widgetWithText(FilledButton, 'Fechar a janela');
    expect(closeFinder, findsOneWidget);
    final closeButton = tester.widget<FilledButton>(closeFinder);
    expect(closeButton.onPressed, isNotNull);

    await tester.tap(closeFinder);
    await tester.pump();

    expect(closed, ['0xdeadbeef']);
    expect(dismissed, 1);
    expect(find.text('Fechar a janela'), findsNothing);
  });

  testWidgets('W-15: site block screen shows site text instead of Chronos closed the app', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          getRules: () async => const [],
          getTodayAttempts: (_) async => 2,
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'site',
      name: 'example.com',
      reason: 'forced',
      address: '',
      entityId: 'qa_site',
      breathSeconds: 0,
    );
    await tester.pump(const Duration(seconds: 1));

    expect(find.text('example.com está bloqueado'), findsOneWidget);
    expect(
      find.text('Este site está bloqueado por completo. O Chronos fechou a aba.'),
      findsOneWidget,
    );
    expect(find.textContaining('fechou o app'), findsNothing);
    expect(find.text('Fechar a janela'), findsNothing);
    expect(find.text('Entendi, voltar (3)'), findsOneWidget);
  });

  testWidgets('filter_guard overlay explains active filter and opens browser without recording attempts', (tester) async {
    ScreenAlertDto current = ScreenAlertDto(
      seq: 0,
      atMs: 0,
      kind: '',
      name: '',
      reason: '',
      address: '',
      entityId: '',
      breathSeconds: 0,
    );
    int attemptsQueries = 0;
    final openedUrls = <String>[];

    await tester.pumpWidget(
      _wrapWithApp(
        ScreenBlockGuard(
          readAlert: () => current,
          getRules: () async => const [],
          getTodayAttempts: (_) async {
            attemptsQueries++;
            return 5;
          },
          openUrlFn: (url) async {
            openedUrls.add(url);
            return true;
          },
          onCoverScreen: () async {},
          onDismissScreen: () async {},
          isWindowVisible: () async => true,
          child: const Scaffold(body: Text('home')),
        ),
      ),
    );

    current = ScreenAlertDto(
      seq: 1,
      atMs: DateTime.now().millisecondsSinceEpoch,
      kind: 'filter_guard',
      name: 'Instagram',
      reason: 'filter_unsupported',
      address: '',
      entityId: 'instagram',
      breathSeconds: 0,
    );
    await tester.pump(const Duration(seconds: 1));

    expect(find.text('Instagram bloqueado pelo filtro'), findsOneWidget);
    expect(find.textContaining('O filtro do Instagram está ligado'), findsOneWidget);
    expect(attemptsQueries, 0);
    expect(find.byKey(const ValueKey('screen_block_attempts_today')), findsNothing);

    await tester.tap(find.byKey(const ValueKey('screen_filter_guard_open_browser')));
    await tester.pump();
    expect(openedUrls, ['https://www.instagram.com']);
  });
}
