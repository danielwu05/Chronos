import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

/// Prohibited hardcoded styling patterns:
/// - `Colors.*` except `Colors.transparent`
/// - `Color(0x...`
/// - `fontSize: <digit>`
/// - `BorderRadius.circular(<digit>`
final List<Pattern> prohibitedPatterns = [
  RegExp(r'Colors\.(?!transparent\b)'),
  RegExp(r'Color\(0x'),
  RegExp(r'fontSize:\s*\d'),
  RegExp(r'BorderRadius\.circular\(\s*\d'),
];

/// Files currently pending migration to token-based styles (Phase 2).
///
/// Every file in this set MUST violate at least one prohibited pattern.
/// When a file is migrated and ceases to violate, it MUST be removed from this set.
const Set<String> pendingFiles = {};

void main() {
  test('style lint: no prohibited hardcoded style rules outside pendingFiles', () {
    final libDir = Directory('lib');
    expect(libDir.existsSync(), isTrue, reason: 'lib directory must exist');

    final violatingFiles = <String>{};
    final violationsByFile = <String, List<String>>{};

    final files = libDir
        .listSync(recursive: true)
        .whereType<File>()
        .where((f) => f.path.endsWith('.dart'))
        .toList();

    for (final file in files) {
      final normalizedPath = file.path.replaceAll('\\', '/');
      final cleanPath = normalizedPath.startsWith('./')
          ? normalizedPath.substring(2)
          : normalizedPath;

      // Exclude lib/theme/, lib/src/rust/, lib/l10n/
      if (cleanPath.startsWith('lib/theme/') ||
          cleanPath.startsWith('lib/src/rust/') ||
          cleanPath.startsWith('lib/l10n/')) {
        continue;
      }

      final lines = file.readAsLinesSync();
      final fileViolations = <String>[];

      for (var i = 0; i < lines.length; i++) {
        final line = lines[i];
        for (final pattern in prohibitedPatterns) {
          if (pattern is RegExp && pattern.hasMatch(line)) {
            fileViolations.add(
              'Line ${i + 1}: ${line.trim()} (pattern: ${pattern.pattern})',
            );
          }
        }
      }

      if (fileViolations.isNotEmpty) {
        violatingFiles.add(cleanPath);
        violationsByFile[cleanPath] = fileViolations;
      }
    }

    // Task 6 constraint: appearance_section.dart, chronos_scaffold.dart must not be in pendingFiles
    expect(
      pendingFiles.contains('lib/widgets/appearance_section.dart'),
      isFalse,
      reason: 'lib/widgets/appearance_section.dart must not be in pendingFiles',
    );
    expect(
      pendingFiles.contains('lib/widgets/chronos_scaffold.dart'),
      isFalse,
      reason: 'lib/widgets/chronos_scaffold.dart must not be in pendingFiles',
    );

    final unallowedViolations = violatingFiles.difference(pendingFiles);
    final sortedViolatingList = violatingFiles.toList()..sort();

    // Assertion (a): no files outside pendingFiles violate
    expect(
      unallowedViolations,
      isEmpty,
      reason: 'Violations found outside pendingFiles:\n'
          '${unallowedViolations.map((f) => '$f:\n  ${violationsByFile[f]?.join('\n  ')}').join('\n')}\n\n'
          'All violating files (${sortedViolatingList.length}):\n'
          '${sortedViolatingList.map((f) => "  '$f',").join('\n')}',
    );

    // Assertion (b): every file in pendingFiles still violates
    final noLongerViolating = pendingFiles.difference(violatingFiles);
    expect(
      noLongerViolating,
      isEmpty,
      reason: 'Files in pendingFiles that no longer violate and must be removed:\n'
          '${noLongerViolating.join('\n')}',
    );
  });
}
