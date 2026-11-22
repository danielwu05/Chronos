import 'dart:ui' show PointerDeviceKind;
import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../theme/chronos_icons.dart';
import '../theme/chronos_tokens.dart';
import '../theme/theme_context.dart';

/// Reusable dropdown adhering to the Chronos app style:
/// - Follows active style tokens (cardBg, mutedBg, radiusSm, border, text, fontBody, shadow);
/// - Max menu height (default ~8 items, ~350px) with scrollable content;
/// - Desktop scroll configuration: mouse, trackpad and touch drag enabled;
/// - Invisible/clean scrollbar without default Material gray styling;
/// - Phosphor caret down icon matching the token iconWeight.
class ChronosDropdownFormField<T> extends StatelessWidget {
  final T? initialValue;
  final T? value;
  final List<DropdownMenuItem<T>> items;
  final ValueChanged<T?>? onChanged;
  final String? labelText;
  final String? hintText;
  final Widget? prefixIcon;
  final bool isExpanded;
  final bool isDense;
  final double? menuMaxHeight;
  final double? itemHeight;
  final Key? dropdownKey;
  final InputDecoration? decoration;

  const ChronosDropdownFormField({
    super.key,
    this.initialValue,
    this.value,
    required this.items,
    required this.onChanged,
    this.labelText,
    this.hintText,
    this.prefixIcon,
    this.isExpanded = true,
    this.isDense = true,
    this.menuMaxHeight = 350.0,
    this.itemHeight,
    this.dropdownKey,
    this.decoration,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final textStyle = (context.text.bodyMedium ?? const TextStyle()).copyWith(
      color: tokens.text,
      fontFamily: tokens.fontBody,
    );

    final inputDecoration = decoration ??
        InputDecoration(
          labelText: labelText,
          labelStyle: context.text.bodyMedium?.copyWith(
            color: tokens.mutedText,
            fontFamily: tokens.fontBody,
          ),
          hintText: hintText,
          hintStyle: context.text.bodyMedium?.copyWith(
            color: tokens.mutedText,
            fontFamily: tokens.fontBody,
          ),
          prefixIcon: prefixIcon,
          filled: true,
          fillColor: tokens.mutedBg,
          contentPadding: EdgeInsets.symmetric(
            horizontal: context.space(3),
            vertical: context.space(1),
          ),
          isDense: isDense,
          border: OutlineInputBorder(
            borderRadius: BorderRadius.all(
              Radius.circular(tokens.radiusSm),
            ),
            borderSide: BorderSide(
              color: tokens.border,
              width: tokens.borderWidth,
            ),
          ),
          enabledBorder: OutlineInputBorder(
            borderRadius: BorderRadius.all(
              Radius.circular(tokens.radiusSm),
            ),
            borderSide: BorderSide(
              color: tokens.border,
              width: tokens.borderWidth,
            ),
          ),
          focusedBorder: OutlineInputBorder(
            borderRadius: BorderRadius.all(
              Radius.circular(tokens.radiusSm),
            ),
            borderSide: BorderSide(
              color: tokens.focusRing,
              width: tokens.borderWidth > 1.0 ? tokens.borderWidth : 1.5,
            ),
          ),
        );

    final elevation = switch (tokens.shadow) {
      ChronosShadow.none => 0,
      ChronosShadow.soft => 2,
      ChronosShadow.hardOffset => 1,
    };

    final caretIcon = styledPhosphorIcon(PhosphorIcons.caretDown, tokens.iconWeight);

    return _ChronosScrollInheritedTheme(
      child: ScrollConfiguration(
        behavior: ScrollConfiguration.of(context).copyWith(
          scrollbars: false,
          dragDevices: const {
            PointerDeviceKind.touch,
            PointerDeviceKind.mouse,
            PointerDeviceKind.trackpad,
            PointerDeviceKind.stylus,
          },
        ),
        child: Theme(
          data: Theme.of(context).copyWith(
            canvasColor: tokens.cardBg,
            scrollbarTheme: const ScrollbarThemeData(
              thumbVisibility: WidgetStatePropertyAll(false),
              trackVisibility: WidgetStatePropertyAll(false),
              thickness: WidgetStatePropertyAll(0.0),
              thumbColor: WidgetStatePropertyAll(Colors.transparent),
              trackColor: WidgetStatePropertyAll(Colors.transparent),
              trackBorderColor: WidgetStatePropertyAll(Colors.transparent),
            ),
          ),
          child: DropdownButtonFormField<T>(
            key: dropdownKey,
            initialValue: initialValue ?? value,
            isDense: isDense,
            isExpanded: isExpanded,
            elevation: elevation,
            dropdownColor: tokens.cardBg,
            borderRadius: BorderRadius.circular(tokens.radiusSm),
            menuMaxHeight: menuMaxHeight,
            itemHeight: itemHeight,
            style: textStyle,
            icon: PhosphorIcon(
              caretIcon as dynamic,
              size: 16,
              color: tokens.mutedText,
            ),
            decoration: inputDecoration,
            items: items,
            onChanged: onChanged,
          ),
        ),
      ),
    );
  }
}

class _ChronosScrollInheritedTheme extends InheritedTheme {
  const _ChronosScrollInheritedTheme({required super.child});

  @override
  Widget wrap(BuildContext context, Widget child) {
    return ScrollConfiguration(
      behavior: ScrollConfiguration.of(context).copyWith(
        scrollbars: false,
        dragDevices: const {
          PointerDeviceKind.touch,
          PointerDeviceKind.mouse,
          PointerDeviceKind.trackpad,
          PointerDeviceKind.stylus,
        },
      ),
      child: _ChronosScrollInheritedTheme(child: child),
    );
  }

  @override
  bool updateShouldNotify(covariant InheritedWidget oldWidget) => false;
}
