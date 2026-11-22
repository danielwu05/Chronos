import 'package:flutter/material.dart';

import 'breakpoints.dart';
import 'chronos_tokens.dart';

/// Phone widths get a tighter theme: desktop-sized type, icons and spacing made narrow
/// screens feel cramped. Medium/expanded widths keep the base theme untouched.
const double compactTextFactor = 0.9;
const double compactIconSize = 20;
const double compactDensityFactor = 0.85;
const double compactButtonHeight = 36;

TextStyle? _scaled(TextStyle? s) =>
    s?.fontSize == null ? s : s!.copyWith(fontSize: s.fontSize! * compactTextFactor);

/// Scales only roles that define a size (`TextTheme.apply` asserts on null sizes).
TextTheme _scaleTextTheme(TextTheme t) => t.copyWith(
      displayLarge: _scaled(t.displayLarge),
      displayMedium: _scaled(t.displayMedium),
      displaySmall: _scaled(t.displaySmall),
      headlineLarge: _scaled(t.headlineLarge),
      headlineMedium: _scaled(t.headlineMedium),
      headlineSmall: _scaled(t.headlineSmall),
      titleLarge: _scaled(t.titleLarge),
      titleMedium: _scaled(t.titleMedium),
      titleSmall: _scaled(t.titleSmall),
      bodyLarge: _scaled(t.bodyLarge),
      bodyMedium: _scaled(t.bodyMedium),
      bodySmall: _scaled(t.bodySmall),
      labelLarge: _scaled(t.labelLarge),
      labelMedium: _scaled(t.labelMedium),
      labelSmall: _scaled(t.labelSmall),
    );

final Expando<ThemeData> _compactThemeCache = Expando<ThemeData>('compactTheme');

ThemeData adaptThemeForBreakpoint(ThemeData base, ChronosBreakpoint bp) {
  if (bp != ChronosBreakpoint.compact) return base;

  final cached = _compactThemeCache[base];
  if (cached != null) return cached;

  final tokens = base.extension<ChronosStyleTokens>();
  ButtonStyle? shorter(ButtonStyle? s) =>
      s?.copyWith(minimumSize: const WidgetStatePropertyAll(Size(0, compactButtonHeight)));

  final adapted = base.copyWith(
    textTheme: _scaleTextTheme(base.textTheme),
    primaryTextTheme: _scaleTextTheme(base.primaryTextTheme),
    iconTheme: base.iconTheme.copyWith(size: compactIconSize),
    visualDensity: VisualDensity.compact,
    filledButtonTheme: FilledButtonThemeData(style: shorter(base.filledButtonTheme.style)),
    outlinedButtonTheme: OutlinedButtonThemeData(style: shorter(base.outlinedButtonTheme.style)),
    textButtonTheme: TextButtonThemeData(style: shorter(base.textButtonTheme.style)),
    extensions: [
      if (tokens != null) tokens.copyWith(density: tokens.density * compactDensityFactor),
      ...base.extensions.values.where((e) => e is! ChronosStyleTokens),
    ],
  );
  _compactThemeCache[base] = adapted;
  return adapted;
}

/// Wraps [child] (the app's navigator) so every route, dialogs included, gets the adapted theme.
class ChronosAdaptiveTheme extends StatelessWidget {
  final Widget child;
  const ChronosAdaptiveTheme({super.key, required this.child});

  @override
  Widget build(BuildContext context) {
    final bp = ChronosBreakpoint.of(context);
    if (bp != ChronosBreakpoint.compact) return child;
    return Theme(data: adaptThemeForBreakpoint(Theme.of(context), bp), child: child);
  }
}
