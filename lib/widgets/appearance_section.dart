import 'package:flutter/material.dart';

import '../l10n/app_localizations.dart';
import '../main.dart' show themeModeNotifier;
import '../services/chronos_daemon_service.dart';
import '../src/rust/api/simple.dart';
import '../theme/breakpoints.dart';
import '../theme/chronos_icons.dart';
import '../theme/chronos_styles.dart';
import 'chronos_card.dart';

/// Responsive Appearance section allowing the user to select the app's UI style
/// (from the 8 curated styles) and toggle ThemeMode (Light, Dark, System).
///
/// Starts collapsed, displaying on a single line: icon, "Aparência", the active
/// style and mode summary (e.g., "Aurora · Escuro"), and a chevron. Tapping the
/// header expands or collapses the section with animation. Expanded state is
/// preserved during the session.
class AppearanceSection extends StatefulWidget {
  final ValueChanged<String>? onStyleChanged;
  final ValueChanged<String>? onModeChanged;
  final bool forceExpanded;
  final bool initiallyExpanded;

  const AppearanceSection({
    super.key,
    this.onStyleChanged,
    this.onModeChanged,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
  });

  @override
  State<AppearanceSection> createState() => AppearanceSectionState();
}

class AppearanceSectionState extends State<AppearanceSection> {
  static bool? _sessionExpanded;
  late bool _isExpanded;

  /// Testes: o estado aberto/fechado é estático (dura a sessão) e vazaria entre testes.
  @visibleForTesting
  static void resetSessionState() => _sessionExpanded = null;

  @override
  void initState() {
    super.initState();
    _isExpanded = widget.forceExpanded || (_sessionExpanded ?? widget.initiallyExpanded);
    if (_isExpanded) {
      precacheStyleFonts();
    }
  }

  @override
  void didUpdateWidget(covariant AppearanceSection oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.forceExpanded != oldWidget.forceExpanded) {
      setState(() {
        if (widget.forceExpanded) {
          _isExpanded = true;
        } else {
          _isExpanded = _sessionExpanded ?? widget.initiallyExpanded;
        }
      });
      if (_isExpanded) {
        precacheStyleFonts();
      }
    }
  }

  void _toggleExpanded() {
    setState(() {
      _isExpanded = !_isExpanded;
      _sessionExpanded = _isExpanded;
    });
    if (_isExpanded) {
      precacheStyleFonts();
    }
  }

  void _changeThemeMode(String mode) {
    final next = switch (mode) {
      'light' => ThemeMode.light,
      'dark' => ThemeMode.dark,
      _ => ThemeMode.system,
    };
    if (themeModeNotifier.value == next) return;
    themeModeNotifier.value = next;
    if (widget.onModeChanged != null) {
      widget.onModeChanged!(mode);
    } else {
      ChronosDaemonEvents.instance.noteLocalAppearanceWrite(themeMode: mode);
      try {
        setThemeMode(mode: mode);
      } catch (_) {}
    }
  }

  void _selectStyle(ChronosStyleId id) {
    if (activeStyle.value == id) return;
    activeStyle.value = id;
    if (widget.onStyleChanged != null) {
      widget.onStyleChanged!(id.name);
    } else {
      ChronosDaemonEvents.instance.noteLocalAppearanceWrite(uiStyle: id.name);
      try {
        setUiStyle(style: id.name);
      } catch (_) {}
    }
  }

  String _modeLabel(ThemeMode mode, AppLocalizations tr) {
    return switch (mode) {
      ThemeMode.dark => tr.temaEscuroCurto,
      ThemeMode.light => tr.temaClaroCurto,
      ThemeMode.system => tr.sistema,
    };
  }

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final tokens = context.tokens;
    final breakpoint = ChronosBreakpoint.of(context);
    final crossAxisCount = switch (breakpoint) {
      ChronosBreakpoint.compact => 1,
      ChronosBreakpoint.medium => 2,
      ChronosBreakpoint.expanded => 4,
    };

    final disableAnimations =
        MediaQuery.maybeDisableAnimationsOf(context) ?? false;

    return ChronosCard(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          InkWell(
            onTap: _toggleExpanded,
            borderRadius: BorderRadius.circular(tokens.radiusMd),
            child: Padding(
              padding: EdgeInsets.all(context.space(4)),
              child: Row(
                children: [
                  ChronosIcon(
                    ChronosGlyph.palette,
                    color: tokens.primary,
                    size: context.space(5),
                  ),
                  SizedBox(width: context.space(2)),
                  // The current style drops below the title when both do not fit (narrow screen, large text).
                  Expanded(
                    child: Wrap(
                      spacing: context.space(2),
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Text(
                          tr.aparencia,
                          style: context.text.titleMedium?.copyWith(
                            color: tokens.text,
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        ValueListenableBuilder<ChronosStyleId>(
                          valueListenable: activeStyle,
                          builder: (context, currentStyle, _) {
                            return ValueListenableBuilder<ThemeMode>(
                              valueListenable: themeModeNotifier,
                              builder: (context, currentMode, _) {
                                final styleNameStr = styleName(tr, currentStyle);
                                final modeStr = _modeLabel(currentMode, tr);
                                return Text(
                                  '$styleNameStr · $modeStr',
                                  style: context.text.bodyMedium?.copyWith(
                                    color: tokens.mutedText,
                                  ),
                                  overflow: TextOverflow.ellipsis,
                                );
                              },
                            );
                          },
                        ),
                      ],
                    ),
                  ),
                  SizedBox(width: context.space(1)),
                  ChronosIcon(
                    _isExpanded ? ChronosGlyph.caretUp : ChronosGlyph.caretDown,
                    color: tokens.mutedText,
                    size: context.space(5),
                  ),
                ],
              ),
            ),
          ),
          AnimatedSize(
            duration: disableAnimations
                ? Duration.zero
                : const Duration(milliseconds: 250),
            curve: Curves.easeInOut,
            alignment: Alignment.topCenter,
            child: _isExpanded
                ? Padding(
                    padding: EdgeInsets.fromLTRB(
                      context.space(4),
                      0,
                      context.space(4),
                      context.space(4),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Divider(
                          color: tokens.border,
                          height: context.space(4),
                        ),
                        Text(
                          tr.personalizeOTemaVisualDoChronos,
                          style: context.text.bodyMedium?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        SizedBox(height: context.space(3)),
                        ValueListenableBuilder<ThemeMode>(
                          valueListenable: themeModeNotifier,
                          builder: (context, currentMode, _) {
                            final selectedMode = switch (currentMode) {
                              ThemeMode.light => 'light',
                              ThemeMode.dark => 'dark',
                              ThemeMode.system => 'system',
                            };

                            return SegmentedButton<String>(
                              segments: [
                                ButtonSegment(
                                  value: 'dark',
                                  icon: const ChronosIcon(ChronosGlyph.moon),
                                  label: Text(tr.modoEscuro),
                                ),
                                ButtonSegment(
                                  value: 'light',
                                  icon: const ChronosIcon(ChronosGlyph.sun),
                                  label: Text(tr.modoClaro),
                                ),
                                ButtonSegment(
                                  value: 'system',
                                  icon: const ChronosIcon(ChronosGlyph.sparkle),
                                  label: Text(tr.sistema),
                                ),
                              ],
                              selected: {selectedMode},
                              onSelectionChanged: (val) {
                                if (val.isNotEmpty) {
                                  _changeThemeMode(val.first);
                                }
                              },
                            );
                          },
                        ),
                        SizedBox(height: context.space(4)),
                        GridView.builder(
                          shrinkWrap: true,
                          physics: const NeverScrollableScrollPhysics(),
                          gridDelegate:
                              SliverGridDelegateWithFixedCrossAxisCount(
                            crossAxisCount: crossAxisCount,
                            crossAxisSpacing: context.space(3),
                            mainAxisSpacing: context.space(3),
                            mainAxisExtent: 184 * tokens.density,
                          ),
                          itemCount: chronosStyleCatalog.length,
                          itemBuilder: (context, index) {
                            final spec = chronosStyleCatalog[index];
                            final miniature = RepaintBoundary(
                              child: _StyleMiniature(spec: spec),
                            );
                            return ValueListenableBuilder<ChronosStyleId>(
                              valueListenable: activeStyle,
                              child: miniature,
                              builder: (context, currentStyle, child) {
                                return _StyleCard(
                                  spec: spec,
                                  isSelected: spec.id == currentStyle,
                                  miniature: child!,
                                  onTap: () => _selectStyle(spec.id),
                                );
                              },
                            );
                          },
                        ),
                      ],
                    ),
                  )
                : const SizedBox.shrink(),
          ),
        ],
      ),
    );
  }
}

class _StyleCard extends StatelessWidget {
  final ChronosStyleSpec spec;
  final bool isSelected;
  final Widget miniature;
  final VoidCallback onTap;

  const _StyleCard({
    required this.spec,
    required this.isSelected,
    required this.miniature,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final tokens = context.tokens;
    final name = styleName(tr, spec.id);
    final desc = styleDescription(tr, spec.id);

    return InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(tokens.radiusMd),
      child: Container(
        decoration: BoxDecoration(
          color: isSelected ? tokens.mutedBg : tokens.cardBg,
          borderRadius: BorderRadius.circular(tokens.radiusMd),
          border: Border.all(
            color: isSelected ? tokens.primary : tokens.border,
            width: isSelected ? tokens.borderWidth * 2 : tokens.borderWidth,
          ),
        ),
        padding: EdgeInsets.all(context.space(2)),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            miniature,
            SizedBox(height: context.space(2)),
            Row(
              children: [
                Expanded(
                  child: Text(
                    name,
                    style: context.text.titleMedium?.copyWith(
                      color: isSelected ? tokens.primary : tokens.text,
                      fontWeight: FontWeight.w600,
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (isSelected)
                  ChronosIcon(
                    ChronosGlyph.checkCircle,
                    size: context.space(4),
                    color: tokens.primary,
                  ),
              ],
            ),
            SizedBox(height: context.space(1)),
            Expanded(
              child: Text(
                desc,
                style: context.text.bodySmall?.copyWith(
                  color: tokens.mutedText,
                ),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _StyleMiniature extends StatelessWidget {
  final ChronosStyleSpec spec;

  const _StyleMiniature({required this.spec});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final miniatureHeight = context.space(8);

    return SizedBox(
      height: miniatureHeight,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        child: Container(
          decoration: BoxDecoration(
            border: Border.all(
              color: tokens.border,
              width: tokens.borderWidth,
            ),
            borderRadius: BorderRadius.circular(tokens.radiusSm),
          ),
          child: Row(
            children: [
              Expanded(
                child: _MiniatureHalf(
                  tokens: spec.light,
                  brightness: Brightness.light,
                ),
              ),
              Container(
                width: tokens.borderWidth,
                color: tokens.border,
              ),
              Expanded(
                child: _MiniatureHalf(
                  tokens: spec.dark,
                  brightness: Brightness.dark,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _MiniatureHalf extends StatelessWidget {
  final ChronosStyleTokens tokens;
  final Brightness brightness;

  const _MiniatureHalf({
    required this.tokens,
    required this.brightness,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      color: tokens.background,
      padding: EdgeInsets.all(context.space(1)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Container(
            height: context.space(2),
            decoration: BoxDecoration(
              color: tokens.headerBg,
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(
                color: tokens.border,
                width: tokens.borderWidth,
              ),
            ),
            padding: EdgeInsets.symmetric(horizontal: context.space(1)),
            alignment: Alignment.centerLeft,
            child: Container(
              width: context.space(2),
              height: context.space(1),
              decoration: BoxDecoration(
                color: tokens.primary,
                borderRadius: BorderRadius.circular(tokens.radiusSm),
              ),
            ),
          ),
          SizedBox(height: context.space(1)),
          Expanded(
            child: Container(
              decoration: BoxDecoration(
                color: tokens.cardBg,
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                border: Border.all(
                  color: tokens.border,
                  width: tokens.borderWidth,
                ),
              ),
              padding: EdgeInsets.all(context.space(1)),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                children: [
                  Container(
                    height: context.space(1),
                    width: double.infinity,
                    decoration: BoxDecoration(
                      color: tokens.text,
                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                    ),
                  ),
                  Container(
                    height: context.space(1),
                    width: context.space(4),
                    decoration: BoxDecoration(
                      color: tokens.mutedText,
                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                    ),
                  ),
                  Row(
                    children: [
                      Container(
                        width: context.space(2),
                        height: context.space(1),
                        decoration: BoxDecoration(
                          color: tokens.primary,
                          borderRadius: BorderRadius.circular(tokens.radiusSm),
                        ),
                      ),
                      SizedBox(width: context.space(1)),
                      Container(
                        width: context.space(2),
                        height: context.space(1),
                        decoration: BoxDecoration(
                          color: tokens.accent,
                          borderRadius: BorderRadius.circular(tokens.radiusSm),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
