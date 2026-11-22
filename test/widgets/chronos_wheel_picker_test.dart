import 'dart:ui' show PointerDeviceKind;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/chronos_wheel_picker.dart';

void main() {
  testWidgets('mouse drag changes the value and keeps it after rebuilds; no scrollbar', (tester) async {
    var value = 0;
    await tester.pumpWidget(MaterialApp(
      theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
      home: Scaffold(
        body: Center(
          child: StatefulBuilder(
            builder: (context, setState) => SizedBox(
              height: 180,
              child: ChronosWheelPicker(
                itemCount: 13,
                initialIndex: 0,
                label: (i) => '$i h',
                // Rebuild on every change, like the real dialogs (this used to reset the wheel).
                onChanged: (i) => setState(() => value = i),
              ),
            ),
          ),
        ),
      ),
    ));

    await tester.drag(find.byType(ChronosWheelPicker), const Offset(0, -110), kind: PointerDeviceKind.mouse);
    await tester.pumpAndSettle();
    expect(value, greaterThanOrEqualTo(2), reason: 'dragging with the mouse must move the wheel');

    final settled = value;
    await tester.pump();
    expect(value, settled, reason: 'a rebuild must not reset the wheel');
    expect(find.byType(Scrollbar), findsNothing);
    expect(find.byType(RawScrollbar), findsNothing);
  });
}
