import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

void main() {
  testWidgets('feedback snackbar text is legible on success/danger in all 16 themes', (tester) async {
    for (final spec in chronosStyleCatalog) {
      for (final brightness in Brightness.values) {
        late SnackBar ok;
        late SnackBar fail;
        await tester.pumpWidget(MaterialApp(
          theme: spec.toThemeData(brightness),
          home: Builder(builder: (context) {
            ok = context.feedbackSnackBar('ok', ok: true);
            fail = context.feedbackSnackBar('fail', ok: false);
            return const SizedBox.shrink();
          }),
        ));
        for (final bar in [ok, fail]) {
          final fg = (bar.content as Text).style!.color!;
          expect(contrastRatio(fg, bar.backgroundColor!), greaterThanOrEqualTo(3.0),
              reason: '${spec.id.name} ${brightness.name}');
        }
      }
    }
  });
}
