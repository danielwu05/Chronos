import 'package:flutter/material.dart';

import 'chronos_tokens.dart';

export 'theme_context.dart';

/// Color series for charts derived from style tokens:
/// `[primary, accent, success, warning, info]`.
List<Color> chartSeries(ChronosStyleTokens t) => [
      t.primary,
      t.accent,
      t.success,
      t.warning,
      t.info,
    ];

/// Builds a complete [ThemeData] mapped from [ChronosStyleTokens] and [Brightness].
///
/// Configures typography (Global Constraints scale), button heights (>= 40),
/// radii (radiusSm, radiusMd, radiusLg), shadows, focus rings, and all
/// standard Material 3 component themes used across Chronos.
ThemeData buildChronosTheme(ChronosStyleTokens t, Brightness brightness) {
  // Text/icon color with the best contrast over [bg]: the style's own text or background.
  Color legibleOn(Color bg) =>
      contrastRatio(t.text, bg) >= contrastRatio(t.background, bg) ? t.text : t.background;

  // Every slot is set explicitly: Material derives unset ones (e.g. secondaryContainer for tonal
  // buttons) from other colors, which produced unreadable combinations in some styles.
  final scheme = ColorScheme(
    brightness: brightness,
    primary: t.primary,
    onPrimary: t.onPrimary,
    primaryContainer: t.mutedBg,
    onPrimaryContainer: t.text,
    secondary: t.accent,
    onSecondary: legibleOn(t.accent),
    secondaryContainer: t.mutedBg,
    onSecondaryContainer: t.text,
    tertiary: t.info,
    onTertiary: legibleOn(t.info),
    tertiaryContainer: t.mutedBg,
    onTertiaryContainer: t.text,
    error: t.danger,
    onError: t.onDanger,
    errorContainer: t.mutedBg,
    onErrorContainer: t.text,
    surface: t.cardBg,
    onSurface: t.text,
    onSurfaceVariant: t.mutedText,
    outline: t.border,
    outlineVariant: t.border,
    surfaceContainerLowest: t.background,
    surfaceContainerLow: t.background,
    surfaceContainer: t.mutedBg,
    surfaceContainerHigh: t.mutedBg,
    surfaceContainerHighest: t.mutedBg,
    inverseSurface: t.text,
    onInverseSurface: t.background,
    inversePrimary: t.primary,
  );

  final elevation = switch (t.shadow) {
    ChronosShadow.none => 0.0,
    ChronosShadow.soft => 1.5,
    ChronosShadow.hardOffset => 0.0,
  };

  final textTheme = TextTheme(
    displayLarge: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 40,
      fontWeight: FontWeight.bold,
      color: t.text,
    ),
    displayMedium: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 36,
      fontWeight: FontWeight.bold,
      color: t.text,
    ),
    displaySmall: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 32,
      fontWeight: FontWeight.bold,
      color: t.text,
    ),
    headlineLarge: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 28,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    headlineMedium: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 26,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    headlineSmall: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 24,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    titleLarge: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 20,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    titleMedium: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 16,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    titleSmall: TextStyle(
      fontFamily: t.fontDisplay,
      fontSize: 14,
      fontWeight: FontWeight.w600,
      color: t.text,
    ),
    bodyLarge: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 14,
      fontWeight: FontWeight.normal,
      color: t.text,
    ),
    bodyMedium: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 13,
      fontWeight: FontWeight.normal,
      color: t.text,
    ),
    bodySmall: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 12,
      fontWeight: FontWeight.normal,
      color: t.mutedText,
    ),
    labelLarge: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 13,
      fontWeight: FontWeight.w500,
      color: t.text,
    ),
    labelMedium: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 12,
      fontWeight: FontWeight.w500,
      color: t.text,
    ),
    labelSmall: TextStyle(
      fontFamily: t.fontBody,
      fontSize: 11,
      fontWeight: FontWeight.w500,
      color: t.mutedText,
    ),
  );

  return ThemeData(
    useMaterial3: true,
    brightness: brightness,
    fontFamily: t.fontBody,
    colorScheme: scheme,
    scaffoldBackgroundColor: t.background,
    dividerColor: t.border,
    focusColor: t.focusRing,
    textTheme: textTheme,
    appBarTheme: AppBarTheme(
      backgroundColor: t.headerBg,
      foregroundColor: t.text,
      elevation: 0,
      scrolledUnderElevation: 0,
      titleTextStyle: TextStyle(
        fontFamily: t.fontDisplay,
        fontSize: 16,
        fontWeight: FontWeight.w600,
        color: t.text,
      ),
    ),
    cardTheme: CardThemeData(
      color: t.cardBg,
      elevation: elevation,
      shadowColor: Colors.black.withValues(
        alpha: brightness == Brightness.dark ? 0.35 : 0.08,
      ),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusMd),
        side: BorderSide(color: t.border, width: t.borderWidth),
      ),
      margin: EdgeInsets.zero,
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: t.cardBg,
      elevation: elevation,
      shadowColor: Colors.black.withValues(
        alpha: brightness == Brightness.dark ? 0.4 : 0.12,
      ),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusLg),
        side: BorderSide(color: t.border, width: t.borderWidth),
      ),
      titleTextStyle: TextStyle(
        fontFamily: t.fontDisplay,
        fontSize: 20,
        fontWeight: FontWeight.w600,
        color: t.text,
      ),
      contentTextStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        color: t.mutedText,
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: t.primary,
        foregroundColor: t.onPrimary,
        minimumSize: const Size(0, 40),
        elevation: elevation,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.radiusSm),
        ),
        textStyle: TextStyle(
          fontFamily: t.fontBody,
          fontSize: 13,
          fontWeight: FontWeight.w600,
        ),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: t.text,
        minimumSize: const Size(0, 40),
        side: BorderSide(color: t.border, width: t.borderWidth),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.radiusSm),
        ),
        textStyle: TextStyle(
          fontFamily: t.fontBody,
          fontSize: 13,
          fontWeight: FontWeight.w500,
        ),
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        foregroundColor: t.primary,
        minimumSize: const Size(0, 40),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.radiusSm),
        ),
        textStyle: TextStyle(
          fontFamily: t.fontBody,
          fontSize: 13,
          fontWeight: FontWeight.w500,
        ),
      ),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: IconButton.styleFrom(
        foregroundColor: t.text,
        minimumSize: const Size(40, 40),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(t.radiusSm),
        ),
      ),
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: t.cardBg,
      hoverColor: t.mutedBg,
      focusColor: t.mutedBg,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        borderSide: BorderSide(color: t.border, width: t.borderWidth),
      ),
      enabledBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        borderSide: BorderSide(color: t.border, width: t.borderWidth),
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        borderSide: BorderSide(
          color: t.focusRing,
          width: t.borderWidth > 1.0 ? t.borderWidth : 1.5,
        ),
      ),
      errorBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        borderSide: BorderSide(color: t.danger, width: t.borderWidth),
      ),
      focusedErrorBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        borderSide: BorderSide(
          color: t.danger,
          width: t.borderWidth > 1.0 ? t.borderWidth : 1.5,
        ),
      ),
      contentPadding: EdgeInsets.symmetric(
        horizontal: 12 * t.density,
        vertical: 10 * t.density,
      ),
      hintStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        color: t.mutedText,
      ),
      labelStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        color: t.text,
      ),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return t.mutedText.withValues(alpha: 0.5);
        }
        if (states.contains(WidgetState.selected)) {
          return t.onPrimary;
        }
        return t.mutedText;
      }),
      trackColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.disabled)) {
          return t.mutedBg.withValues(alpha: 0.5);
        }
        if (states.contains(WidgetState.selected)) {
          return t.primary;
        }
        return t.mutedBg;
      }),
      trackOutlineColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.focused)) {
          return t.focusRing;
        }
        return t.border;
      }),
      trackOutlineWidth: WidgetStatePropertyAll(t.borderWidth),
    ),
    checkboxTheme: CheckboxThemeData(
      fillColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return t.primary;
        }
        return t.cardBg;
      }),
      checkColor: WidgetStatePropertyAll(t.onPrimary),
      side: BorderSide(color: t.border, width: t.borderWidth),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusSm > 4 ? 4 : t.radiusSm),
      ),
    ),
    radioTheme: RadioThemeData(
      fillColor: WidgetStateProperty.resolveWith((states) {
        if (states.contains(WidgetState.selected)) {
          return t.primary;
        }
        return t.border;
      }),
    ),
    sliderTheme: SliderThemeData(
      activeTrackColor: t.primary,
      inactiveTrackColor: t.mutedBg,
      thumbColor: t.primary,
      overlayColor: t.primary.withValues(alpha: 0.15),
    ),
    chipTheme: ChipThemeData(
      backgroundColor: t.mutedBg,
      deleteIconColor: t.mutedText,
      disabledColor: t.mutedBg.withValues(alpha: 0.5),
      selectedColor: t.primary.withValues(alpha: 0.15),
      secondarySelectedColor: t.primary.withValues(alpha: 0.15),
      labelStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 12,
        color: t.text,
      ),
      secondaryLabelStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 12,
        color: t.primary,
      ),
      side: BorderSide(color: t.border, width: t.borderWidth),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
      ),
      padding: EdgeInsets.symmetric(
        horizontal: 8 * t.density,
        vertical: 4 * t.density,
      ),
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: t.cardBg,
      elevation: elevation,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(
          top: Radius.circular(t.radiusLg),
        ),
        side: BorderSide(color: t.border, width: t.borderWidth),
      ),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: t.text,
      contentTextStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        color: t.background,
      ),
      actionTextColor: t.accent,
      elevation: elevation,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        side: BorderSide(color: t.border, width: t.borderWidth),
      ),
      behavior: SnackBarBehavior.floating,
    ),
    tooltipTheme: TooltipThemeData(
      decoration: BoxDecoration(
        color: t.text,
        borderRadius: BorderRadius.circular(t.radiusSm),
        border: Border.all(color: t.border, width: t.borderWidth),
      ),
      textStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 11,
        color: t.background,
      ),
    ),
    listTileTheme: ListTileThemeData(
      contentPadding: EdgeInsets.symmetric(
        horizontal: 16 * t.density,
        vertical: 4 * t.density,
      ),
      tileColor: Colors.transparent,
      selectedTileColor: t.mutedBg,
      textColor: t.text,
      iconColor: t.mutedText,
      selectedColor: t.primary,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: t.headerBg,
      indicatorColor: t.primary.withValues(alpha: 0.15),
      elevation: elevation,
      labelTextStyle: WidgetStateProperty.resolveWith((states) {
        final isSelected = states.contains(WidgetState.selected);
        return TextStyle(
          fontFamily: t.fontBody,
          fontSize: 11,
          fontWeight: isSelected ? FontWeight.w600 : FontWeight.w500,
          color: isSelected ? t.primary : t.mutedText,
        );
      }),
      iconTheme: WidgetStateProperty.resolveWith((states) {
        final isSelected = states.contains(WidgetState.selected);
        return IconThemeData(
          color: isSelected ? t.primary : t.mutedText,
          size: 20,
        );
      }),
    ),
    navigationRailTheme: NavigationRailThemeData(
      backgroundColor: t.sidebarBg,
      indicatorColor: t.primary.withValues(alpha: 0.15),
      selectedLabelTextStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 11,
        fontWeight: FontWeight.w600,
        color: t.primary,
      ),
      unselectedLabelTextStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 11,
        fontWeight: FontWeight.w500,
        color: t.mutedText,
      ),
      selectedIconTheme: IconThemeData(
        color: t.primary,
        size: 20,
      ),
      unselectedIconTheme: IconThemeData(
        color: t.mutedText,
        size: 20,
      ),
    ),
    tabBarTheme: TabBarThemeData(
      labelColor: t.primary,
      unselectedLabelColor: t.mutedText,
      indicatorColor: t.primary,
      dividerColor: t.border,
      labelStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        fontWeight: FontWeight.w600,
      ),
      unselectedLabelStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        fontWeight: FontWeight.w500,
      ),
    ),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        backgroundColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.selected)) {
            return t.primary.withValues(alpha: 0.15);
          }
          return Colors.transparent;
        }),
        foregroundColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.selected)) {
            return t.primary;
          }
          return t.text;
        }),
        side: WidgetStatePropertyAll(
          BorderSide(color: t.border, width: t.borderWidth),
        ),
        shape: WidgetStatePropertyAll(
          RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(t.radiusSm),
          ),
        ),
      ),
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: t.primary,
      linearTrackColor: t.mutedBg,
      circularTrackColor: t.mutedBg,
    ),
    dividerTheme: DividerThemeData(
      color: t.border,
      thickness: t.borderWidth,
      space: 1.0,
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: t.cardBg,
      elevation: elevation > 0 ? elevation + 2 : 0,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(t.radiusSm),
        side: BorderSide(color: t.border, width: t.borderWidth),
      ),
      textStyle: TextStyle(
        fontFamily: t.fontBody,
        fontSize: 13,
        color: t.text,
      ),
    ),
    extensions: [t],
  );
}
