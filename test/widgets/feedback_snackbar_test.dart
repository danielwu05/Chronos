import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

void main() {
  testWidgets('snackbar with an undo action disappears by itself after its duration', (tester) async {
    late BuildContext ctx;
    await tester.pumpWidget(MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
      home: Scaffold(body: Builder(builder: (c) {
        ctx = c;
        return const SizedBox();
      })),
    ));
    ScaffoldMessenger.of(ctx).showSnackBar(ctx.feedbackSnackBar(
      'removido',
      ok: true,
      duration: const Duration(seconds: 10),
      action: SnackBarAction(label: 'Desfazer', onPressed: () {}),
    ));
    await tester.pumpAndSettle(); // entrance animation done; the timer starts now
    expect(find.text('removido'), findsOneWidget);
    await tester.pump(const Duration(seconds: 11));
    await tester.pumpAndSettle();
    expect(find.text('removido'), findsNothing);
  });
}
