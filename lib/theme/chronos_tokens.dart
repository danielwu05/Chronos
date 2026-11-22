import 'dart:ui' show lerpDouble;

import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

enum ChronosShadow { none, soft, hardOffset }

/// WCAG 2.x contrast ratio between [a] and [b] using relative luminance.
double contrastRatio(Color a, Color b) {
  final l1 = a.computeLuminance();
  final l2 = b.computeLuminance();
  final lighter = l1 > l2 ? l1 : l2;
  final darker = l1 > l2 ? l2 : l1;
  return (lighter + 0.05) / (darker + 0.05);
}

@immutable
class ChronosStyleTokens extends ThemeExtension<ChronosStyleTokens> {
  final Color background;
  final Color sidebarBg;
  final Color headerBg;
  final Color cardBg;
  final Color mutedBg;
  final Color border;
  final Color text;
  final Color mutedText;
  final Color primary;
  final Color onPrimary;
  final Color accent;
  final Color success;
  final Color danger;
  final Color warning;
  final Color onDanger;
  final Color info;
  final Color focusRing;
  final String fontBody;
  final String fontDisplay;
  final String fontMono;
  final double radiusSm;
  final double radiusMd;
  final double radiusLg;
  final double borderWidth;
  final double density;
  final ChronosShadow shadow;
  final PhosphorIconsStyle iconWeight;

  const ChronosStyleTokens({
    required this.background,
    required this.sidebarBg,
    required this.headerBg,
    required this.cardBg,
    required this.mutedBg,
    required this.border,
    required this.text,
    required this.mutedText,
    required this.primary,
    required this.onPrimary,
    required this.accent,
    required this.success,
    required this.danger,
    required this.warning,
    required this.onDanger,
    required this.info,
    required this.focusRing,
    required this.fontBody,
    required this.fontDisplay,
    required this.fontMono,
    required this.radiusSm,
    required this.radiusMd,
    required this.radiusLg,
    required this.borderWidth,
    required this.density,
    required this.shadow,
    this.iconWeight = PhosphorIconsStyle.regular,
  });

  static ChronosStyleTokens of(BuildContext context) {
    final ext = Theme.of(context).extension<ChronosStyleTokens>();
    if (ext != null) return ext;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return isDark ? defaultDarkTokens : defaultLightTokens;
  }

  static const ChronosStyleTokens defaultLightTokens = ChronosStyleTokens(
    background: Color(0xFFFAFAFB),
    sidebarBg: Color(0xFFF4F5F7),
    headerBg: Color(0xFFFAFAFB),
    cardBg: Color(0xFFFFFFFF),
    mutedBg: Color(0xFFF1F5F9),
    border: Color(0xFFE5E7EB),
    text: Color(0xFF111827),
    mutedText: Color(0xFF525866),
    primary: Color(0xFF0F766E),
    onPrimary: Color(0xFFFFFFFF),
    accent: Color(0xFF14B8A6),
    success: Color(0xFF047857),
    danger: Color(0xFFDC2626),
    warning: Color(0xFFB45309),
    onDanger: Color(0xFFFFFFFF),
    info: Color(0xFF0369A1),
    focusRing: Color(0xFF0F766E),
    fontBody: 'Inter',
    fontDisplay: 'Inter',
    fontMono: 'GeistMono',
    radiusSm: 6,
    radiusMd: 8,
    radiusLg: 12,
    borderWidth: 1.0,
    density: 1.0,
    shadow: ChronosShadow.none,
    iconWeight: PhosphorIconsStyle.light,
  );

  static const ChronosStyleTokens defaultDarkTokens = ChronosStyleTokens(
    background: Color(0xFF0B0C0E),
    sidebarBg: Color(0xFF101216),
    headerBg: Color(0xFF0B0C0E),
    cardBg: Color(0xFF14161B),
    mutedBg: Color(0xFF1C1F26),
    border: Color(0xFF23262F),
    text: Color(0xFFF3F4F6),
    mutedText: Color(0xFF9CA3AF),
    primary: Color(0xFF2DD4BF),
    onPrimary: Color(0xFF042F2E),
    accent: Color(0xFF14B8A6),
    success: Color(0xFF34D399),
    danger: Color(0xFFF87171),
    warning: Color(0xFFFBBF24),
    onDanger: Color(0xFF2B0606),
    info: Color(0xFF38BDF8),
    focusRing: Color(0xFF5EEAD4),
    fontBody: 'Inter',
    fontDisplay: 'Inter',
    fontMono: 'GeistMono',
    radiusSm: 6,
    radiusMd: 8,
    radiusLg: 12,
    borderWidth: 1.0,
    density: 1.0,
    shadow: ChronosShadow.none,
    iconWeight: PhosphorIconsStyle.light,
  );

  @override
  ChronosStyleTokens copyWith({
    Color? background,
    Color? sidebarBg,
    Color? headerBg,
    Color? cardBg,
    Color? mutedBg,
    Color? border,
    Color? text,
    Color? mutedText,
    Color? primary,
    Color? onPrimary,
    Color? accent,
    Color? success,
    Color? danger,
    Color? warning,
    Color? onDanger,
    Color? info,
    Color? focusRing,
    String? fontBody,
    String? fontDisplay,
    String? fontMono,
    double? radiusSm,
    double? radiusMd,
    double? radiusLg,
    double? borderWidth,
    double? density,
    ChronosShadow? shadow,
    PhosphorIconsStyle? iconWeight,
  }) =>
      ChronosStyleTokens(
        background: background ?? this.background,
        sidebarBg: sidebarBg ?? this.sidebarBg,
        headerBg: headerBg ?? this.headerBg,
        cardBg: cardBg ?? this.cardBg,
        mutedBg: mutedBg ?? this.mutedBg,
        border: border ?? this.border,
        text: text ?? this.text,
        mutedText: mutedText ?? this.mutedText,
        primary: primary ?? this.primary,
        onPrimary: onPrimary ?? this.onPrimary,
        accent: accent ?? this.accent,
        success: success ?? this.success,
        danger: danger ?? this.danger,
        warning: warning ?? this.warning,
        onDanger: onDanger ?? this.onDanger,
        info: info ?? this.info,
        focusRing: focusRing ?? this.focusRing,
        fontBody: fontBody ?? this.fontBody,
        fontDisplay: fontDisplay ?? this.fontDisplay,
        fontMono: fontMono ?? this.fontMono,
        radiusSm: radiusSm ?? this.radiusSm,
        radiusMd: radiusMd ?? this.radiusMd,
        radiusLg: radiusLg ?? this.radiusLg,
        borderWidth: borderWidth ?? this.borderWidth,
        density: density ?? this.density,
        shadow: shadow ?? this.shadow,
        iconWeight: iconWeight ?? this.iconWeight,
      );

  @override
  ChronosStyleTokens lerp(ThemeExtension<ChronosStyleTokens>? other, double t) {
    if (other is! ChronosStyleTokens) return this;
    return ChronosStyleTokens(
      background: Color.lerp(background, other.background, t)!,
      sidebarBg: Color.lerp(sidebarBg, other.sidebarBg, t)!,
      headerBg: Color.lerp(headerBg, other.headerBg, t)!,
      cardBg: Color.lerp(cardBg, other.cardBg, t)!,
      mutedBg: Color.lerp(mutedBg, other.mutedBg, t)!,
      border: Color.lerp(border, other.border, t)!,
      text: Color.lerp(text, other.text, t)!,
      mutedText: Color.lerp(mutedText, other.mutedText, t)!,
      primary: Color.lerp(primary, other.primary, t)!,
      onPrimary: Color.lerp(onPrimary, other.onPrimary, t)!,
      accent: Color.lerp(accent, other.accent, t)!,
      success: Color.lerp(success, other.success, t)!,
      danger: Color.lerp(danger, other.danger, t)!,
      warning: Color.lerp(warning, other.warning, t)!,
      onDanger: Color.lerp(onDanger, other.onDanger, t)!,
      info: Color.lerp(info, other.info, t)!,
      focusRing: Color.lerp(focusRing, other.focusRing, t)!,
      fontBody: t < 0.5 ? fontBody : other.fontBody,
      fontDisplay: t < 0.5 ? fontDisplay : other.fontDisplay,
      fontMono: t < 0.5 ? fontMono : other.fontMono,
      radiusSm: lerpDouble(radiusSm, other.radiusSm, t)!,
      radiusMd: lerpDouble(radiusMd, other.radiusMd, t)!,
      radiusLg: lerpDouble(radiusLg, other.radiusLg, t)!,
      borderWidth: lerpDouble(borderWidth, other.borderWidth, t)!,
      density: lerpDouble(density, other.density, t)!,
      shadow: t < 0.5 ? shadow : other.shadow,
      iconWeight: t < 0.5 ? iconWeight : other.iconWeight,
    );
  }
}
