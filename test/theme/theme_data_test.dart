import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

void main() {
  group('ThemeData complete setup for all 16 themes', () {
    for (final spec in chronosStyleCatalog) {
      for (final brightness in Brightness.values) {
        final label = '${spec.id.name} (${brightness.name})';

        test('buildChronosTheme matches spec for $label', () {
          final t = spec.tokens(brightness);
          final theme = buildChronosTheme(t, brightness);

          // 1. Typography font families
          expect(
            theme.textTheme.bodyMedium?.fontFamily,
            equals(t.fontBody),
            reason: '$label bodyMedium fontFamily',
          );
          expect(
            theme.textTheme.titleLarge?.fontFamily,
            equals(t.fontDisplay),
            reason: '$label titleLarge fontFamily',
          );

          // 2. Global Constraints text scale sizes
          expect(
            theme.textTheme.displaySmall?.fontSize,
            equals(32.0),
            reason: '$label displaySmall size',
          );
          expect(
            theme.textTheme.headlineSmall?.fontSize,
            equals(24.0),
            reason: '$label headlineSmall size',
          );
          expect(
            theme.textTheme.titleLarge?.fontSize,
            equals(20.0),
            reason: '$label titleLarge size',
          );
          expect(
            theme.textTheme.titleMedium?.fontSize,
            equals(16.0),
            reason: '$label titleMedium size',
          );
          expect(
            theme.textTheme.bodyLarge?.fontSize,
            equals(14.0),
            reason: '$label bodyLarge size',
          );
          expect(
            theme.textTheme.bodyMedium?.fontSize,
            equals(13.0),
            reason: '$label bodyMedium size',
          );
          expect(
            theme.textTheme.bodySmall?.fontSize,
            equals(12.0),
            reason: '$label bodySmall size',
          );
          expect(
            theme.textTheme.labelSmall?.fontSize,
            equals(11.0),
            reason: '$label labelSmall size',
          );

          // 3. Non-null component themes
          expect(
            theme.filledButtonTheme.style,
            isNotNull,
            reason: '$label filledButtonTheme.style',
          );
          expect(
            theme.outlinedButtonTheme.style,
            isNotNull,
            reason: '$label outlinedButtonTheme.style',
          );
          expect(
            theme.textButtonTheme.style,
            isNotNull,
            reason: '$label textButtonTheme.style',
          );
          expect(
            theme.iconButtonTheme.style,
            isNotNull,
            reason: '$label iconButtonTheme.style',
          );
          expect(
            theme.inputDecorationTheme.border,
            isNotNull,
            reason: '$label inputDecorationTheme.border',
          );
          expect(theme.switchTheme, isNotNull, reason: '$label switchTheme');
          expect(theme.checkboxTheme, isNotNull, reason: '$label checkboxTheme');
          expect(theme.radioTheme, isNotNull, reason: '$label radioTheme');
          expect(theme.sliderTheme, isNotNull, reason: '$label sliderTheme');
          expect(theme.chipTheme, isNotNull, reason: '$label chipTheme');
          expect(theme.cardTheme, isNotNull, reason: '$label cardTheme');
          expect(theme.dialogTheme, isNotNull, reason: '$label dialogTheme');
          expect(
            theme.bottomSheetTheme,
            isNotNull,
            reason: '$label bottomSheetTheme',
          );
          expect(
            theme.snackBarTheme,
            isNotNull,
            reason: '$label snackBarTheme',
          );
          expect(theme.tooltipTheme, isNotNull, reason: '$label tooltipTheme');
          expect(
            theme.listTileTheme,
            isNotNull,
            reason: '$label listTileTheme',
          );
          expect(
            theme.navigationBarTheme,
            isNotNull,
            reason: '$label navigationBarTheme',
          );
          expect(
            theme.navigationRailTheme,
            isNotNull,
            reason: '$label navigationRailTheme',
          );
          expect(theme.tabBarTheme, isNotNull, reason: '$label tabBarTheme');
          expect(
            theme.segmentedButtonTheme,
            isNotNull,
            reason: '$label segmentedButtonTheme',
          );
          expect(
            theme.progressIndicatorTheme,
            isNotNull,
            reason: '$label progressIndicatorTheme',
          );
          expect(theme.dividerTheme, isNotNull, reason: '$label dividerTheme');
          expect(
            theme.popupMenuTheme,
            isNotNull,
            reason: '$label popupMenuTheme',
          );

          // 4. Border radius
          final cardShape = theme.cardTheme.shape as RoundedRectangleBorder?;
          expect(
            cardShape?.borderRadius,
            equals(BorderRadius.circular(t.radiusMd)),
            reason: '$label cardTheme radius',
          );

          final dialogShape =
              theme.dialogTheme.shape as RoundedRectangleBorder?;
          expect(
            dialogShape?.borderRadius,
            equals(BorderRadius.circular(t.radiusLg)),
            reason: '$label dialogTheme radius',
          );

          final filledShape = theme.filledButtonTheme.style?.shape
              ?.resolve({}) as RoundedRectangleBorder?;
          expect(
            filledShape?.borderRadius,
            equals(BorderRadius.circular(t.radiusSm)),
            reason: '$label filledButtonTheme radius',
          );

          final outlinedShape = theme.outlinedButtonTheme.style?.shape
              ?.resolve({}) as RoundedRectangleBorder?;
          expect(
            outlinedShape?.borderRadius,
            equals(BorderRadius.circular(t.radiusSm)),
            reason: '$label outlinedButtonTheme radius',
          );

          final textShape = theme.textButtonTheme.style?.shape
              ?.resolve({}) as RoundedRectangleBorder?;
          expect(
            textShape?.borderRadius,
            equals(BorderRadius.circular(t.radiusSm)),
            reason: '$label textButtonTheme radius',
          );

          // 5. Button minimum height == 40
          expect(
            theme.filledButtonTheme.style?.minimumSize?.resolve({})?.height,
            equals(40.0),
            reason: '$label filledButton minimum height',
          );
          expect(
            theme.outlinedButtonTheme.style?.minimumSize?.resolve({})?.height,
            equals(40.0),
            reason: '$label outlinedButton minimum height',
          );
          expect(
            theme.textButtonTheme.style?.minimumSize?.resolve({})?.height,
            equals(40.0),
            reason: '$label textButton minimum height',
          );
          expect(
            theme.iconButtonTheme.style?.minimumSize?.resolve({})?.height,
            equals(40.0),
            reason: '$label iconButton minimum height',
          );

          // 6. spec.toThemeData delegates to buildChronosTheme
          final delegatedTheme = spec.toThemeData(brightness);
          expect(
            delegatedTheme.scaffoldBackgroundColor,
            equals(theme.scaffoldBackgroundColor),
          );
          expect(delegatedTheme.extension<ChronosStyleTokens>(), equals(t));
        });
      }
    }
  });
}
