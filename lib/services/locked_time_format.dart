import 'package:chronos_app/src/rust/api/simple.dart' as rust_simple;
import 'package:flutter/foundation.dart';

@visibleForTesting
String Function(int utcSecs, String fmt)? debugFormatLockedTsOverride;

@visibleForTesting
int Function(int utcSecs)? debugLockedDayStartUtcOverride;

String _two(int n) => n.toString().padLeft(2, '0');

String _fallbackLocal(int utcSecs, String fmt) {
  if (fmt.isEmpty) return '';
  final d = DateTime.fromMillisecondsSinceEpoch(utcSecs * 1000);
  return fmt
      .replaceAll('%Y', d.year.toString().padLeft(4, '0'))
      .replaceAll('%m', _two(d.month))
      .replaceAll('%d', _two(d.day))
      .replaceAll('%H', _two(d.hour))
      .replaceAll('%M', _two(d.minute));
}

/// Formats `utcSecs` using `strftime`-style `fmt` in the locked timezone via Rust,
/// falling back to local [DateTime] in unit/widget tests without an initialized Rust core.
String formatLockedTs(int utcSecs, String fmt) {
  final override = debugFormatLockedTsOverride;
  if (override != null) return override(utcSecs, fmt);
  try {
    return rust_simple.formatLockedTs(utcSecs: utcSecs, fmt: fmt);
  } catch (_) {
    return _fallbackLocal(utcSecs, fmt);
  }
}

int _fallbackLocalDayStartUtc(int utcSecs) {
  final d = DateTime.fromMillisecondsSinceEpoch(utcSecs * 1000);
  return DateTime(d.year, d.month, d.day).millisecondsSinceEpoch ~/ 1000;
}

/// Returns the UTC epoch second for `00:00:00` of the local day containing
/// `utcSecs` in the locked timezone via Rust, falling back to local [DateTime]
/// midnight in unit/widget tests without an initialized Rust core.
int lockedDayStartUtc(int utcSecs) {
  final override = debugLockedDayStartUtcOverride;
  if (override != null) return override(utcSecs);
  try {
    return rust_simple.lockedDayStartUtc(utcSecs: utcSecs).toInt();
  } catch (_) {
    return _fallbackLocalDayStartUtc(utcSecs);
  }
}
