import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/adaptive_theme.dart';
import 'package:chronos_app/theme/breakpoints.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

void main() {
  test('compact width shrinks type, icons, density and buttons; wider widths unchanged', () {
    for (final spec in chronosStyleCatalog) {
      final base = spec.toThemeData(Brightness.light);
      final compact = adaptThemeForBreakpoint(base, ChronosBreakpoint.compact);
      expect(compact.textTheme.bodyMedium!.fontSize, closeTo(13 * compactTextFactor, 0.001));
      expect(compact.textTheme.labelSmall!.fontSize, closeTo(11 * compactTextFactor, 0.001));
      expect(compact.iconTheme.size, compactIconSize);
      expect(compact.visualDensity, VisualDensity.compact);
      expect(compact.extension<ChronosStyleTokens>()!.density,
          closeTo(base.extension<ChronosStyleTokens>()!.density * compactDensityFactor, 0.0001));
      expect(compact.filledButtonTheme.style!.minimumSize!.resolve({})!.height, compactButtonHeight);
      // Style identity is preserved (fonts/colors untouched).
      expect(compact.textTheme.bodyMedium!.fontFamily, base.textTheme.bodyMedium!.fontFamily);
      expect(compact.colorScheme, base.colorScheme);

      expect(identical(adaptThemeForBreakpoint(base, ChronosBreakpoint.medium), base), isTrue);
      expect(identical(adaptThemeForBreakpoint(base, ChronosBreakpoint.expanded), base), isTrue);
    }
  });

  testWidgets('ChronosAdaptiveTheme applies by window width', (tester) async {
    double? size;
    Widget app() => MaterialApp(
          theme: chronosStyleCatalog.first.toThemeData(Brightness.light),
          builder: (context, child) => ChronosAdaptiveTheme(child: child!),
          home: Builder(builder: (context) {
            size = Theme.of(context).textTheme.bodyMedium!.fontSize;
            return const SizedBox();
          }),
        );
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    tester.view.physicalSize = const Size(400, 800);
    await tester.pumpWidget(app());
    expect(size, closeTo(13 * compactTextFactor, 0.001));

    tester.view.physicalSize = const Size(1366, 768);
    await tester.pumpWidget(app());
    expect(size, 13);
  });
}
