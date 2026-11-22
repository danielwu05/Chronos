// ignore_for_file: non_const_argument_for_const_parameter
import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import 'theme_context.dart';

/// All shared glyphs used across the Chronos UI.
/// Each glyph resolves to its corresponding Phosphor icon in the active style weight.
enum ChronosGlyph {
  // Navigation tabs
  dashboard,
  chart,
  rules,
  settings,
  quarantine,
  database,

  // Branding & Status
  hourglass,
  lightning,
  shield,
  shieldCheck,
  shieldWarning,
  warning,
  warningCircle,
  info,
  question,
  check,
  checkCircle,
  prohibit,
  block,

  // Security & Locks
  lock,
  lockOpen,
  lockKey,
  key,
  skull,
  eye,
  eyeSlash,

  // Time & Session
  clock,
  timer,
  calendar,
  clockCountdown,
  hourglassSimple,

  // Common UI actions
  search,
  close,
  plus,
  refresh,
  edit,
  notepad,
  trash,
  moreVertical,
  copy,
  funnel,
  sliders,
  palette,
  layers,
  sparkle,
  bug,
  touch,
  tag,
  bell,
  coffee,
  fire,

  // Directional navigation
  arrowLeft,
  arrowRight,
  arrowUp,
  arrowDown,
  caretLeft,
  caretRight,
  caretUp,
  caretDown,

  // Media & Controls
  play,
  pause,
  stop,
  video,
  music,
  globe,
  appWindow,
  terminal,
  sun,
  moon,
  link,
  share,
}

/// Resolves any Phosphor [regularIcon] into the desired [PhosphorIconsStyle].
Object styledPhosphorIcon(IconData regularIcon, PhosphorIconsStyle style) {
  switch (style) {
    case PhosphorIconsStyle.regular:
      return regularIcon;
    case PhosphorIconsStyle.thin:
      return IconData(
        regularIcon.codePoint,
        fontFamily: 'PhosphorThin',
        fontPackage: 'phosphoricons_flutter',
        matchTextDirection: regularIcon.matchTextDirection,
      );
    case PhosphorIconsStyle.light:
      return IconData(
        regularIcon.codePoint,
        fontFamily: 'PhosphorLight',
        fontPackage: 'phosphoricons_flutter',
        matchTextDirection: regularIcon.matchTextDirection,
      );
    case PhosphorIconsStyle.bold:
      return IconData(
        regularIcon.codePoint,
        fontFamily: 'PhosphorBold',
        fontPackage: 'phosphoricons_flutter',
        matchTextDirection: regularIcon.matchTextDirection,
      );
    case PhosphorIconsStyle.fill:
      return IconData(
        regularIcon.codePoint,
        fontFamily: 'PhosphorFill',
        fontPackage: 'phosphoricons_flutter',
        matchTextDirection: regularIcon.matchTextDirection,
      );
    case PhosphorIconsStyle.duotone:
      return PhosphorDuotoneIconData(
        IconData(
          regularIcon.codePoint,
          fontFamily: 'PhosphorDuotone',
          fontPackage: 'phosphoricons_flutter',
          matchTextDirection: regularIcon.matchTextDirection,
        ),
        IconData(
          regularIcon.codePoint + 1,
          fontFamily: 'PhosphorDuotone',
          fontPackage: 'phosphoricons_flutter',
          matchTextDirection: regularIcon.matchTextDirection,
        ),
      );
  }
}

extension ChronosGlyphIcon on ChronosGlyph {
  static final List<List<Object?>> _iconCache = List.generate(
    ChronosGlyph.values.length,
    (_) => List<Object?>.filled(PhosphorIconsStyle.values.length, null),
  );

  /// Returns the Phosphor icon data or duotone data for this glyph in the specified [style].
  Object iconData([PhosphorIconsStyle style = PhosphorIconsStyle.regular]) {
    final row = _iconCache[index];
    return row[style.index] ??= styledPhosphorIcon(regularIcon, style);
  }

  /// Returns the base (regular style) [IconData] for this glyph.
  IconData get regularIcon {
    switch (this) {
      // Navigation
      case ChronosGlyph.dashboard:
        return PhosphorIcons.gauge;
      case ChronosGlyph.chart:
        return PhosphorIcons.chartBar;
      case ChronosGlyph.rules:
        return PhosphorIcons.listChecks;
      case ChronosGlyph.settings:
        return PhosphorIcons.gear;
      case ChronosGlyph.quarantine:
        return PhosphorIcons.radioactive;
      case ChronosGlyph.database:
        return PhosphorIcons.database;

      // Branding & Status
      case ChronosGlyph.hourglass:
        return PhosphorIcons.hourglass;
      case ChronosGlyph.lightning:
        return PhosphorIcons.lightning;
      case ChronosGlyph.shield:
        return PhosphorIcons.shield;
      case ChronosGlyph.shieldCheck:
        return PhosphorIcons.shieldCheck;
      case ChronosGlyph.shieldWarning:
        return PhosphorIcons.shieldWarning;
      case ChronosGlyph.warning:
        return PhosphorIcons.warning;
      case ChronosGlyph.warningCircle:
        return PhosphorIcons.warningCircle;
      case ChronosGlyph.info:
        return PhosphorIcons.info;
      case ChronosGlyph.question:
        return PhosphorIcons.question;
      case ChronosGlyph.check:
        return PhosphorIcons.check;
      case ChronosGlyph.checkCircle:
        return PhosphorIcons.checkCircle;
      case ChronosGlyph.prohibit:
      case ChronosGlyph.block:
        return PhosphorIcons.prohibit;

      // Security & Locks
      case ChronosGlyph.lock:
        return PhosphorIcons.lock;
      case ChronosGlyph.lockOpen:
        return PhosphorIcons.lockOpen;
      case ChronosGlyph.lockKey:
        return PhosphorIcons.lockKey;
      case ChronosGlyph.key:
        return PhosphorIcons.key;
      case ChronosGlyph.skull:
        return PhosphorIcons.skull;
      case ChronosGlyph.eye:
        return PhosphorIcons.eye;
      case ChronosGlyph.eyeSlash:
        return PhosphorIcons.eyeSlash;

      // Time & Session
      case ChronosGlyph.clock:
        return PhosphorIcons.clock;
      case ChronosGlyph.timer:
        return PhosphorIcons.timer;
      case ChronosGlyph.calendar:
        return PhosphorIcons.calendar;
      case ChronosGlyph.clockCountdown:
        return PhosphorIcons.clockCountdown;
      case ChronosGlyph.hourglassSimple:
        return PhosphorIcons.hourglassSimple;

      // UI Actions
      case ChronosGlyph.search:
        return PhosphorIcons.magnifyingGlass;
      case ChronosGlyph.close:
        return PhosphorIcons.x;
      case ChronosGlyph.plus:
        return PhosphorIcons.plus;
      case ChronosGlyph.refresh:
        return PhosphorIcons.arrowCounterClockwise;
      case ChronosGlyph.edit:
        return PhosphorIcons.pencilSimple;
      case ChronosGlyph.notepad:
        return PhosphorIcons.notepad;
      case ChronosGlyph.trash:
        return PhosphorIcons.trash;
      case ChronosGlyph.moreVertical:
        return PhosphorIcons.dotsThreeVertical;
      case ChronosGlyph.copy:
        return PhosphorIcons.copy;
      case ChronosGlyph.funnel:
        return PhosphorIcons.funnel;
      case ChronosGlyph.sliders:
        return PhosphorIcons.sliders;
      case ChronosGlyph.palette:
        return PhosphorIcons.palette;
      case ChronosGlyph.layers:
        return PhosphorIcons.stack;
      case ChronosGlyph.sparkle:
        return PhosphorIcons.sparkle;
      case ChronosGlyph.bug:
        return PhosphorIcons.bug;
      case ChronosGlyph.touch:
        return PhosphorIcons.handTap;
      case ChronosGlyph.tag:
        return PhosphorIcons.tag;
      case ChronosGlyph.bell:
        return PhosphorIcons.bell;
      case ChronosGlyph.coffee:
        return PhosphorIcons.coffee;
      case ChronosGlyph.fire:
        return PhosphorIcons.fire;

      // Directions
      case ChronosGlyph.arrowLeft:
        return PhosphorIcons.arrowLeft;
      case ChronosGlyph.arrowRight:
        return PhosphorIcons.arrowRight;
      case ChronosGlyph.arrowUp:
        return PhosphorIcons.arrowUp;
      case ChronosGlyph.arrowDown:
        return PhosphorIcons.arrowDown;
      case ChronosGlyph.caretLeft:
        return PhosphorIcons.caretLeft;
      case ChronosGlyph.caretRight:
        return PhosphorIcons.caretRight;
      case ChronosGlyph.caretUp:
        return PhosphorIcons.caretUp;
      case ChronosGlyph.caretDown:
        return PhosphorIcons.caretDown;

      // Media & System
      case ChronosGlyph.play:
        return PhosphorIcons.play;
      case ChronosGlyph.pause:
        return PhosphorIcons.pause;
      case ChronosGlyph.stop:
        return PhosphorIcons.stop;
      case ChronosGlyph.video:
        return PhosphorIcons.videoCamera;
      case ChronosGlyph.music:
        return PhosphorIcons.musicNotes;
      case ChronosGlyph.globe:
        return PhosphorIcons.globe;
      case ChronosGlyph.appWindow:
        return PhosphorIcons.appWindow;
      case ChronosGlyph.terminal:
        return PhosphorIcons.terminalWindow;
      case ChronosGlyph.sun:
        return PhosphorIcons.sun;
      case ChronosGlyph.moon:
        return PhosphorIcons.moon;
      case ChronosGlyph.link:
        return PhosphorIcons.link;
      case ChronosGlyph.share:
        return PhosphorIcons.shareNetwork;
    }
  }
}

/// Adaptive icon widget that renders the requested [ChronosGlyph] using the
/// active theme's [ChronosStyleTokens.iconWeight].
class ChronosIcon extends StatelessWidget {
  final ChronosGlyph glyph;
  final double? size;
  final Color? color;
  final PhosphorIconsStyle? style;

  const ChronosIcon(
    this.glyph, {
    super.key,
    this.size,
    this.color,
    this.style,
  });

  @override
  Widget build(BuildContext context) {
    final effectiveStyle = style ?? context.tokens.iconWeight;
    final iconData = glyph.iconData(effectiveStyle);
    return PhosphorIcon(
      iconData,
      size: size,
      color: color,
    );
  }
}
