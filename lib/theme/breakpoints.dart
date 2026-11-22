import 'package:flutter/widgets.dart';

enum ChronosBreakpoint {
  compact,
  medium,
  expanded;

  static ChronosBreakpoint of(BuildContext context) {
    return forWidth(MediaQuery.sizeOf(context).width);
  }

  static ChronosBreakpoint forWidth(double width) {
    if (width < 600) {
      return ChronosBreakpoint.compact;
    } else if (width <= 1024) {
      return ChronosBreakpoint.medium;
    } else {
      return ChronosBreakpoint.expanded;
    }
  }
}
