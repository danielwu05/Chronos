import 'package:flutter/material.dart';

import '../theme/chronos_tokens.dart';
import '../theme/theme_context.dart';

/// A styled Chronos card adhering to the active [ChronosStyleTokens].
///
/// Reads card styling from [ThemeData.cardTheme]. When the active style specifies
/// [ChronosShadow.hardOffset] (such as Brutalist), it paints a crisp, unblurred
/// shadow offset by (4, 4) using [ChronosStyleTokens.text].
class ChronosCard extends StatelessWidget {
  final Widget child;
  final EdgeInsetsGeometry? padding;
  final VoidCallback? onTap;
  final Color? color;
  final ShapeBorder? shape;
  final Clip? clipBehavior;
  final EdgeInsetsGeometry? margin;

  const ChronosCard({
    super.key,
    required this.child,
    this.padding,
    this.onTap,
    this.color,
    this.shape,
    this.clipBehavior,
    this.margin,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final isHardOffset = tokens.shadow == ChronosShadow.hardOffset;

    Widget content = child;
    if (padding != null) {
      content = Padding(padding: padding!, child: content);
    }

    if (onTap != null) {
      content = InkWell(
        onTap: onTap,
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        child: content,
      );
    }

    Widget card = Card(
      color: color,
      shape: shape,
      clipBehavior:
          clipBehavior ?? (onTap != null ? Clip.antiAlias : Clip.none),
      margin: margin,
      child: content,
    );

    if (isHardOffset) {
      card = DecoratedBox(
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(tokens.radiusMd),
          boxShadow: [
            BoxShadow(
              color: tokens.text,
              offset: const Offset(4, 4),
              blurRadius: 0,
              spreadRadius: 0,
            ),
          ],
        ),
        child: card,
      );
    }

    return card;
  }
}
