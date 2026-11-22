import 'package:flutter/material.dart';

import 'chronos_tokens.dart';

extension ChronosThemeX on BuildContext {
  ChronosStyleTokens get tokens => ChronosStyleTokens.of(this);
  TextTheme get text => Theme.of(this).textTheme;

  /// Returns a 4-point spacing step (1..8) scaled by the active style's density.
  double space(int step) {
    assert(step >= 1 && step <= 8, 'space step must be between 1 and 8');
    const scale = <double>[4, 8, 12, 16, 20, 24, 32, 48];
    final idx = step.clamp(1, 8) - 1;
    return scale[idx] * tokens.density;
  }

  /// Most legible text color (the style's own text or background color) over [bg].
  Color onColor(Color bg) {
    final t = tokens;
    return contrastRatio(t.text, bg) >= contrastRatio(t.background, bg) ? t.text : t.background;
  }

  /// Feedback snackbar: success/danger background with legible text in every style.
  SnackBar feedbackSnackBar(
    String message, {
    required bool ok,
    SnackBarAction? action,
    Duration duration = const Duration(seconds: 4),
  }) {
    final bg = ok ? tokens.success : tokens.danger;
    return SnackBar(
      content: Text(message, style: TextStyle(color: onColor(bg))),
      backgroundColor: bg,
      action: action,
      duration: duration,
      // Flutter keeps snackbars that have an action (e.g. "Desfazer") until dismissed;
      // ours must still go away after [duration].
      persist: false,
    );
  }
}
