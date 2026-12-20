// SCHED-EDGE (b): janela de horário com início = fim → Salvar desabilitado + aviso.
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

Widget _wrap(Widget child) => MaterialApp(
      localizationsDelegates: AppLocalizations.localizationsDelegates,
      supportedLocales: AppLocalizations.supportedLocales,
      locale: const Locale('pt'),
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      home: child,
    );

RuleItemDto _rule(String start, String end) => RuleItemDto(
      entityId: 'r_sched',
      displayName: 'Noite',
      dailyQuotaSeconds: 1800,
      isBlockedCompletely: false,
      mode: 'SELF_CONTROL',
      ratchetLockedUntilUtc: null,
      updatedAtUtc: 0,
      targetType: 'GROUP',
      pattern: '{"apps":[],"sites":["twitch.tv"]}',
      weekendQuotaSeconds: null,
      scheduleJson: '{"days":[5],"time_window_enabled":true,"time_window_start":"$start",'
          '"time_window_end":"$end","time_window_mode":"BLOCK_INSIDE"}',
      breathSeconds: 0,
    );

Future<void> _pump(WidgetTester tester, RuleItemDto rule) async {
  tester.view.physicalSize = const Size(1280, 2400);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
  await tester.pumpWidget(_wrap(Scaffold(
    body: AddBlockDialog(initialRule: rule, dialogMode: BlockDialogMode.timeOnly, isAndroidOverride: false),
  )));
  await tester.pumpAndSettle();
}

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  setUpAll(() => RustLib.initMock(api: FakeRustLibApi()));

  testWidgets('sched_edge_5: início = fim desabilita Salvar e mostra aviso', (tester) async {
    final prev = FlutterError.onError;
    FlutterError.onError = (d) {
      if (d.exceptionAsString().contains('ListTile background color')) return;
      prev?.call(d);
    };
    addTearDown(() => FlutterError.onError = prev);
    await _pump(tester, _rule('08:00', '08:00'));
    final save = tester.widget<FilledButton>(find.byKey(const ValueKey('rule_save_button')));
    expect(save.onPressed, isNull);
    expect(find.byKey(const ValueKey('rule_time_window_equal_warning')), findsOneWidget);
  });

  testWidgets('sched_edge_5b: janela 22–02 válida deixa Salvar habilitado', (tester) async {
    final prev = FlutterError.onError;
    FlutterError.onError = (d) {
      if (d.exceptionAsString().contains('ListTile background color')) return;
      prev?.call(d);
    };
    addTearDown(() => FlutterError.onError = prev);
    await _pump(tester, _rule('22:00', '02:00'));
    final save = tester.widget<FilledButton>(find.byKey(const ValueKey('rule_save_button')));
    expect(save.onPressed, isNotNull);
    expect(find.byKey(const ValueKey('rule_time_window_equal_warning')), findsNothing);
  });
}
