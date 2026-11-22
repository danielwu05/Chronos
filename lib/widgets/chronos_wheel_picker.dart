import 'dart:ui' show PointerDeviceKind;

import 'package:flutter/cupertino.dart';

import '../theme/theme_context.dart';

/// Wheel picker (hours/minutes/days) that behaves on desktop too:
/// - keeps its own scroll controller (a controller re-created on every rebuild made the
///   wheel jump back while dragging);
/// - can be dragged with the mouse/trackpad, not only scrolled with the wheel;
/// - no scrollbar; selection band and text follow the active style.
class ChronosWheelPicker extends StatefulWidget {
  final int itemCount;
  final int initialIndex;
  final String Function(int index) label;
  final ValueChanged<int> onChanged;
  final double width;
  final double itemExtent;

  const ChronosWheelPicker({
    super.key,
    required this.itemCount,
    required this.initialIndex,
    required this.label,
    required this.onChanged,
    this.width = 90,
    this.itemExtent = 36,
  });

  @override
  State<ChronosWheelPicker> createState() => _ChronosWheelPickerState();
}

class _ChronosWheelPickerState extends State<ChronosWheelPicker> {
  late final FixedExtentScrollController _controller =
      FixedExtentScrollController(initialItem: widget.initialIndex.clamp(0, widget.itemCount - 1));

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return SizedBox(
      width: widget.width,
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
        child: CupertinoPicker(
          scrollController: _controller,
          itemExtent: widget.itemExtent,
          selectionOverlay: CupertinoPickerDefaultSelectionOverlay(
            background: tokens.primary.withValues(alpha: 0.14),
          ),
          onSelectedItemChanged: widget.onChanged,
          children: List.generate(
            widget.itemCount,
            (i) => Center(
              child: Text(
                widget.label(i),
                style: (context.text.titleLarge ?? const TextStyle()).copyWith(
                  color: tokens.text,
                  fontFamily: tokens.fontMono,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
