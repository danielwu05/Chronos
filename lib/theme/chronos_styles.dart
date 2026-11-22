import 'dart:async';

import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../l10n/app_localizations.dart';
import 'chronos_icons.dart';
import 'chronos_tokens.dart';
import 'chronos_theme.dart';

export 'package:phosphoricons_flutter/phosphoricons_flutter.dart';
export 'chronos_tokens.dart';
export 'chronos_theme.dart';

/// Eight curated UI directions (each supporting both Light and Dark mode).
enum ChronosStyleId {
  minimalSlate,
  iosClean,
  techOps,
  warmStudio,
  brutalist,
  playful,
  aurora,
  highContrast,
}

/// Active UI style applied across the entire app.
final ValueNotifier<ChronosStyleId> activeStyle =
    ValueNotifier<ChronosStyleId>(ChronosStyleId.minimalSlate);

/// Parses a persisted style id string, falling back to [ChronosStyleId.minimalSlate].
ChronosStyleId parseStyleId(String? s) {
  if (s == null || s.isEmpty) return ChronosStyleId.minimalSlate;
  for (final id in ChronosStyleId.values) {
    if (id.name == s) return id;
  }
  return ChronosStyleId.minimalSlate;
}

class ChronosStyleSpec {
  final ChronosStyleId id;
  final String name;
  final String categoryTag;
  final String tagline;
  final IconData icon;
  final ChronosStyleTokens light;
  final ChronosStyleTokens dark;

  const ChronosStyleSpec({
    required this.id,
    required this.name,
    required this.categoryTag,
    required this.tagline,
    required this.icon,
    required this.light,
    required this.dark,
  });

  ChronosStyleTokens tokens(Brightness brightness) =>
      brightness == Brightness.dark ? dark : light;

  static final Map<(ChronosStyleId, Brightness), ThemeData> _themeCache = {};

  ThemeData toThemeData(Brightness brightness) => _themeCache.putIfAbsent(
        (id, brightness),
        () => buildChronosTheme(tokens(brightness), brightness),
      );
}

const List<ChronosStyleSpec> chronosStyleCatalog = [
  // 1. Minimalista (Linear / Things 3): superfícies neutras, borda hairline, sem sombra, raio 8.
  ChronosStyleSpec(
    id: ChronosStyleId.minimalSlate,
    name: 'Minimalista',
    categoryTag: 'LINEAR / CLEAN',
    tagline: 'Superfícies neutras, respiro amplo, bordas finas e zero ruído visual',
    icon: Icons.crop_square_outlined,
    light: ChronosStyleTokens(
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
      accent: Color(0xFF0D9488),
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
    ),
    dark: ChronosStyleTokens(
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
    ),
  ),

  // 2. Estilo iOS: listas agrupadas, raio 16, azul sistema.
  ChronosStyleSpec(
    id: ChronosStyleId.iosClean,
    name: 'Estilo iOS',
    categoryTag: 'APPLE / SCREEN TIME',
    tagline: 'Cartões agrupados, cantos suaves, azul sistema e leitura limpa',
    icon: Icons.phone_iphone_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFF2F2F7),
      sidebarBg: Color(0xFFEBEBF0),
      headerBg: Color(0xFFF2F2F7),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFE5E5EA),
      border: Color(0xFFD1D1D6),
      text: Color(0xFF1C1C1E),
      mutedText: Color(0xFF5C5C60),
      primary: Color(0xFF0062CC),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFF248A3D),
      success: Color(0xFF1F7A34),
      danger: Color(0xFFC91C17),
      warning: Color(0xFFA85500),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF0071A4),
      focusRing: Color(0xFF0062CC),
      fontBody: 'Manrope',
      fontDisplay: 'Manrope',
      fontMono: 'GeistMono',
      radiusSm: 10,
      radiusMd: 16,
      radiusLg: 20,
      borderWidth: 0.6,
      density: 1.0,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.regular,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF000000),
      sidebarBg: Color(0xFF111113),
      headerBg: Color(0xFF000000),
      cardBg: Color(0xFF1C1C1E),
      mutedBg: Color(0xFF2C2C2E),
      border: Color(0xFF38383A),
      text: Color(0xFFFFFFFF),
      mutedText: Color(0xFFAEAEB2),
      primary: Color(0xFF3898FF),
      onPrimary: Color(0xFF001429),
      accent: Color(0xFF63E6E2),
      success: Color(0xFF30D158),
      danger: Color(0xFFFF6961),
      warning: Color(0xFFFFB340),
      onDanger: Color(0xFF240303),
      info: Color(0xFF64D2FF),
      focusRing: Color(0xFF64B5FF),
      fontBody: 'Manrope',
      fontDisplay: 'Manrope',
      fontMono: 'GeistMono',
      radiusSm: 10,
      radiusMd: 16,
      radiusLg: 20,
      borderWidth: 0.6,
      density: 1.0,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.regular,
    ),
  ),

  // 3. Tecnológico: painel de operações, raio 4, verde/ciano sobre grafite.
  ChronosStyleSpec(
    id: ChronosStyleId.techOps,
    name: 'Tecnológico',
    categoryTag: 'TELEMETRY / CYBER',
    tagline: 'Painel de operações sobre grafite, raio 4 e leitura técnica precisa',
    icon: Icons.memory_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFF0F4F8),
      sidebarBg: Color(0xFFE6EDF5),
      headerBg: Color(0xFFFFFFFF),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFE2E8F0),
      border: Color(0xFFCBD5E1),
      text: Color(0xFF0F172A),
      mutedText: Color(0xFF475569),
      primary: Color(0xFF0369A1),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFF059669),
      success: Color(0xFF047857),
      danger: Color(0xFFBE123C),
      warning: Color(0xFFB45309),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF0284C7),
      focusRing: Color(0xFF0369A1),
      fontBody: 'Geist',
      fontDisplay: 'JetBrainsMono',
      fontMono: 'JetBrainsMono',
      radiusSm: 4,
      radiusMd: 4,
      radiusLg: 8,
      borderWidth: 1.0,
      density: 0.95,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.thin,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF080C12),
      sidebarBg: Color(0xFF0D131D),
      headerBg: Color(0xFF0D131D),
      cardBg: Color(0xFF121926),
      mutedBg: Color(0xFF1A2436),
      border: Color(0xFF24344D),
      text: Color(0xFFF1F5F9),
      mutedText: Color(0xFF94A3B8),
      primary: Color(0xFF22D3EE),
      onPrimary: Color(0xFF042F3D),
      accent: Color(0xFF34D399),
      success: Color(0xFF4ADE80),
      danger: Color(0xFFFB7185),
      warning: Color(0xFFFBBF24),
      onDanger: Color(0xFF2B050D),
      info: Color(0xFF38BDF8),
      focusRing: Color(0xFF67E8F9),
      fontBody: 'Geist',
      fontDisplay: 'JetBrainsMono',
      fontMono: 'JetBrainsMono',
      radiusSm: 4,
      radiusMd: 4,
      radiusLg: 8,
      borderWidth: 1.0,
      density: 0.95,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.thin,
    ),
  ),

  // 4. Warm Studio: tons terrosos, papel quente, raio 12, sombra suave.
  ChronosStyleSpec(
    id: ChronosStyleId.warmStudio,
    name: 'Warm Studio',
    categoryTag: 'CALM EDITORIAL',
    tagline: 'Tons terrosos, papel quente, cantos de 12px e sombra suave',
    icon: Icons.wb_twilight_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFFAF7F2),
      sidebarBg: Color(0xFFF3EEE6),
      headerBg: Color(0xFFFAF7F2),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFF0EAE0),
      border: Color(0xFFE4DDD1),
      text: Color(0xFF1C1917),
      mutedText: Color(0xFF57534E),
      primary: Color(0xFFB45309),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFF0D9488),
      success: Color(0xFF15803D),
      danger: Color(0xFFB91C1C),
      warning: Color(0xFFA16207),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF0369A1),
      focusRing: Color(0xFFB45309),
      fontBody: 'Nunito',
      fontDisplay: 'Sora',
      fontMono: 'GeistMono',
      radiusSm: 8,
      radiusMd: 12,
      radiusLg: 16,
      borderWidth: 1.0,
      density: 1.0,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.regular,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF151311),
      sidebarBg: Color(0xFF1B1815),
      headerBg: Color(0xFF1B1815),
      cardBg: Color(0xFF211E1A),
      mutedBg: Color(0xFF2C2823),
      border: Color(0xFF38322C),
      text: Color(0xFFF5F5F4),
      mutedText: Color(0xFFA8A29E),
      primary: Color(0xFFF59E0B),
      onPrimary: Color(0xFF1C1917),
      accent: Color(0xFF4ADE80),
      success: Color(0xFF22C55E),
      danger: Color(0xFFF87171),
      warning: Color(0xFFFBBF24),
      onDanger: Color(0xFF2B0606),
      info: Color(0xFF38BDF8),
      focusRing: Color(0xFFFBBF24),
      fontBody: 'Nunito',
      fontDisplay: 'Sora',
      fontMono: 'GeistMono',
      radiusSm: 8,
      radiusMd: 12,
      radiusLg: 16,
      borderWidth: 1.0,
      density: 1.0,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.regular,
    ),
  ),

  // 5. Brutalista: raio 0, borda 2px, sombra deslocada dura, amarelo/preto.
  ChronosStyleSpec(
    id: ChronosStyleId.brutalist,
    name: 'Brutalista',
    categoryTag: 'NEO-BRUTAL / RAW',
    tagline: 'Quinas retas, borda de 2px, sombra dura e contraste amarelo/preto',
    icon: Icons.bolt_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFF4F1E8),
      sidebarBg: Color(0xFFEAE5D5),
      headerBg: Color(0xFFF4F1E8),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFE4DEC9),
      border: Color(0xFF09090B),
      text: Color(0xFF09090B),
      mutedText: Color(0xFF3F3F46),
      primary: Color(0xFF09090B),
      onPrimary: Color(0xFFFACC15),
      accent: Color(0xFF2563EB),
      success: Color(0xFF15803D),
      danger: Color(0xFFDC2626),
      warning: Color(0xFFB45309),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF1D4ED8),
      focusRing: Color(0xFF09090B),
      fontBody: 'SpaceGrotesk',
      fontDisplay: 'SpaceGrotesk',
      fontMono: 'JetBrainsMono',
      radiusSm: 0,
      radiusMd: 0,
      radiusLg: 0,
      borderWidth: 2.0,
      density: 1.0,
      shadow: ChronosShadow.hardOffset,
      iconWeight: PhosphorIconsStyle.bold,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF09090B),
      sidebarBg: Color(0xFF121216),
      headerBg: Color(0xFF09090B),
      cardBg: Color(0xFF18181B),
      mutedBg: Color(0xFF27272A),
      border: Color(0xFFFACC15),
      text: Color(0xFFFAFAFA),
      mutedText: Color(0xFFD4D4D8),
      primary: Color(0xFFFDE047),
      onPrimary: Color(0xFF09090B),
      accent: Color(0xFF60A5FA),
      success: Color(0xFF4ADE80),
      danger: Color(0xFFFB7185),
      warning: Color(0xFFFBBF24),
      onDanger: Color(0xFF1F0308),
      info: Color(0xFF38BDF8),
      focusRing: Color(0xFFFDE047),
      fontBody: 'SpaceGrotesk',
      fontDisplay: 'SpaceGrotesk',
      fontMono: 'JetBrainsMono',
      radiusSm: 0,
      radiusMd: 0,
      radiusLg: 0,
      borderWidth: 2.0,
      density: 1.0,
      shadow: ChronosShadow.hardOffset,
      iconWeight: PhosphorIconsStyle.bold,
    ),
  ),

  // 6. Lúdico: pastéis, raio 20, densidade folgada.
  ChronosStyleSpec(
    id: ChronosStyleId.playful,
    name: 'Lúdico',
    categoryTag: 'PASTEL / FRIENDLY',
    tagline: 'Tons pastéis acolhedores, cantos arredondados e respiro generoso',
    icon: Icons.celebration_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFFFF8F3),
      sidebarBg: Color(0xFFFCEEE6),
      headerBg: Color(0xFFFFF8F3),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFF3E8FF),
      border: Color(0xFFE2D4F0),
      text: Color(0xFF2E1065),
      mutedText: Color(0xFF5B4B7A),
      primary: Color(0xFF7C3AED),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFFDB2777),
      success: Color(0xFF047857),
      danger: Color(0xFFBE123C),
      warning: Color(0xFFB45309),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF0369A1),
      focusRing: Color(0xFF7C3AED),
      fontBody: 'Fredoka',
      fontDisplay: 'Fredoka',
      fontMono: 'GeistMono',
      radiusSm: 14,
      radiusMd: 20,
      radiusLg: 24,
      borderWidth: 1.2,
      density: 1.1,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.fill,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF1A1426),
      sidebarBg: Color(0xFF221A33),
      headerBg: Color(0xFF1A1426),
      cardBg: Color(0xFF28203B),
      mutedBg: Color(0xFF352B4D),
      border: Color(0xFF4B3D6B),
      text: Color(0xFFFAF5FF),
      mutedText: Color(0xFFC4B5FD),
      primary: Color(0xFFC4B5FD),
      onPrimary: Color(0xFF1E1038),
      accent: Color(0xFFF9A8D4),
      success: Color(0xFF6EE7B7),
      danger: Color(0xFFFDA4AF),
      warning: Color(0xFFFCD34D),
      onDanger: Color(0xFF2E0510),
      info: Color(0xFF7DD3FC),
      focusRing: Color(0xFFF9A8D4),
      fontBody: 'Fredoka',
      fontDisplay: 'Fredoka',
      fontMono: 'GeistMono',
      radiusSm: 14,
      radiusMd: 20,
      radiusLg: 24,
      borderWidth: 1.2,
      density: 1.1,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.fill,
    ),
  ),

  // 7. Aurora: azul-noite profundo e violeta, superfícies em camadas, raio 12.
  ChronosStyleSpec(
    id: ChronosStyleId.aurora,
    name: 'Aurora',
    categoryTag: 'MIDNIGHT / VIOLET',
    tagline: 'Azul-noite profundo e violeta em camadas luminosas, raio 12',
    icon: Icons.nights_stay_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFF3F4FC),
      sidebarBg: Color(0xFFE8EAFA),
      headerBg: Color(0xFFF3F4FC),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFE4E7F7),
      border: Color(0xFFC7CEE8),
      text: Color(0xFF11183C),
      mutedText: Color(0xFF4B5580),
      primary: Color(0xFF6D28D9),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFF0284C7),
      success: Color(0xFF047857),
      danger: Color(0xFFBE123C),
      warning: Color(0xFFB45309),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF0369A1),
      focusRing: Color(0xFF6D28D9),
      fontBody: 'Geist',
      fontDisplay: 'Sora',
      fontMono: 'GeistMono',
      radiusSm: 8,
      radiusMd: 12,
      radiusLg: 16,
      borderWidth: 1.0,
      density: 1.0,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.duotone,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF070B1A),
      sidebarBg: Color(0xFF0C1229),
      headerBg: Color(0xFF0C1229),
      cardBg: Color(0xFF121A36),
      mutedBg: Color(0xFF1B254B),
      border: Color(0xFF2A386B),
      text: Color(0xFFF1F5FF),
      mutedText: Color(0xFFA5B4FC),
      primary: Color(0xFFA78BFA),
      onPrimary: Color(0xFF14082E),
      accent: Color(0xFF38BDF8),
      success: Color(0xFF34D399),
      danger: Color(0xFFFB7185),
      warning: Color(0xFFFBBF24),
      onDanger: Color(0xFF28050D),
      info: Color(0xFF60A5FA),
      focusRing: Color(0xFFC4B5FD),
      fontBody: 'Geist',
      fontDisplay: 'Sora',
      fontMono: 'GeistMono',
      radiusSm: 8,
      radiusMd: 12,
      radiusLg: 16,
      borderWidth: 1.0,
      density: 1.0,
      shadow: ChronosShadow.soft,
      iconWeight: PhosphorIconsStyle.duotone,
    ),
  ),

  // 8. Alto Contraste: contraste >= 7:1, borda 2px, foco bem visível, alvos maiores.
  ChronosStyleSpec(
    id: ChronosStyleId.highContrast,
    name: 'Alto Contraste',
    categoryTag: 'AAA / ACCESSIBILITY',
    tagline: 'Contraste mínimo 7:1, bordas de 2px, foco nítido e tipografia hiperlegível',
    icon: Icons.contrast_outlined,
    light: ChronosStyleTokens(
      background: Color(0xFFFFFFFF),
      sidebarBg: Color(0xFFF2F2F2),
      headerBg: Color(0xFFFFFFFF),
      cardBg: Color(0xFFFFFFFF),
      mutedBg: Color(0xFFE6E6E6),
      border: Color(0xFF000000),
      text: Color(0xFF000000),
      mutedText: Color(0xFF262626),
      primary: Color(0xFF0033CC),
      onPrimary: Color(0xFFFFFFFF),
      accent: Color(0xFF005A32),
      success: Color(0xFF005A2B),
      danger: Color(0xFF990000),
      warning: Color(0xFF7A3E00),
      onDanger: Color(0xFFFFFFFF),
      info: Color(0xFF003E7E),
      focusRing: Color(0xFF002299),
      fontBody: 'AtkinsonHyperlegible',
      fontDisplay: 'AtkinsonHyperlegible',
      fontMono: 'JetBrainsMono',
      radiusSm: 6,
      radiusMd: 8,
      radiusLg: 12,
      borderWidth: 2.0,
      density: 1.1,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.bold,
    ),
    dark: ChronosStyleTokens(
      background: Color(0xFF000000),
      sidebarBg: Color(0xFF0A0A0A),
      headerBg: Color(0xFF000000),
      cardBg: Color(0xFF0D0D0D),
      mutedBg: Color(0xFF1A1A1A),
      border: Color(0xFFFFFFFF),
      text: Color(0xFFFFFFFF),
      mutedText: Color(0xFFE5E5E5),
      primary: Color(0xFF70C4FF),
      onPrimary: Color(0xFF000000),
      accent: Color(0xFF4ADE80),
      success: Color(0xFF00E676),
      danger: Color(0xFFFF8A80),
      warning: Color(0xFFFFD54F),
      onDanger: Color(0xFF000000),
      info: Color(0xFF80D8FF),
      focusRing: Color(0xFFFFE600),
      fontBody: 'AtkinsonHyperlegible',
      fontDisplay: 'AtkinsonHyperlegible',
      fontMono: 'JetBrainsMono',
      radiusSm: 6,
      radiusMd: 8,
      radiusLg: 12,
      borderWidth: 2.0,
      density: 1.1,
      shadow: ChronosShadow.none,
      iconWeight: PhosphorIconsStyle.bold,
    ),
  ),
];

ChronosStyleSpec styleSpecFor(ChronosStyleId id) =>
    chronosStyleCatalog.firstWhere((s) => s.id == id);

/// Returns the localized display name for a given [ChronosStyleId].
String styleName(AppLocalizations tr, ChronosStyleId id) {
  switch (id) {
    case ChronosStyleId.minimalSlate:
      return tr.styleMinimalSlateName;
    case ChronosStyleId.iosClean:
      return tr.styleIosCleanName;
    case ChronosStyleId.techOps:
      return tr.styleTechOpsName;
    case ChronosStyleId.warmStudio:
      return tr.styleWarmStudioName;
    case ChronosStyleId.brutalist:
      return tr.styleBrutalistName;
    case ChronosStyleId.playful:
      return tr.stylePlayfulName;
    case ChronosStyleId.aurora:
      return tr.styleAuroraName;
    case ChronosStyleId.highContrast:
      return tr.styleHighContrastName;
  }
}

/// Returns the localized short description for a given [ChronosStyleId].
String styleDescription(AppLocalizations tr, ChronosStyleId id) {
  switch (id) {
    case ChronosStyleId.minimalSlate:
      return tr.styleMinimalSlateDesc;
    case ChronosStyleId.iosClean:
      return tr.styleIosCleanDesc;
    case ChronosStyleId.techOps:
      return tr.styleTechOpsDesc;
    case ChronosStyleId.warmStudio:
      return tr.styleWarmStudioDesc;
    case ChronosStyleId.brutalist:
      return tr.styleBrutalistDesc;
    case ChronosStyleId.playful:
      return tr.stylePlayfulDesc;
    case ChronosStyleId.aurora:
      return tr.styleAuroraDesc;
    case ChronosStyleId.highContrast:
      return tr.styleHighContrastDesc;
  }
}

bool _styleFontsPrecached = false;

/// Warms the bundled text and Phosphor icon fonts used by all 8 styles once per
/// session so switching styles never pauses to parse TTFs on the UI thread.
void precacheStyleFonts() {
  if (_styleFontsPrecached) return;
  _styleFontsPrecached = true;

  final families = <String>{};
  for (final spec in chronosStyleCatalog) {
    families
      ..add(spec.light.fontBody)
      ..add(spec.light.fontDisplay)
      ..add(spec.light.fontMono);
  }
  final tasks = <TextStyle>[];
  for (final family in families) {
    for (final weight in const [
      FontWeight.w400,
      FontWeight.w500,
      FontWeight.w600,
      FontWeight.w700,
    ]) {
      tasks.add(TextStyle(fontFamily: family, fontWeight: weight, fontSize: 13));
    }
  }
  for (final style in PhosphorIconsStyle.values) {
    final data = ChronosGlyph.palette.iconData(style);
    final IconData icon = data is PhosphorDuotoneIconData ? data.primary : data as IconData;
    final family = icon.fontPackage != null
        ? 'packages/${icon.fontPackage}/${icon.fontFamily}'
        : icon.fontFamily;
    if (family != null) {
      tasks.add(TextStyle(fontFamily: family, fontSize: 16));
    }
  }

  Future<void> warmBatch(int start) async {
    const batchSize = 6;
    final end = (start + batchSize).clamp(0, tasks.length);
    for (var i = start; i < end; i++) {
      final tp = TextPainter(
        text: TextSpan(text: 'Aa', style: tasks[i]),
        textDirection: TextDirection.ltr,
      )..layout();
      tp.dispose();
    }
    if (end < tasks.length) {
      scheduleMicrotask(() => warmBatch(end));
    }
  }

  scheduleMicrotask(() => warmBatch(0));
}

