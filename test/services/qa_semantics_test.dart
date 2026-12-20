import 'package:chronos_app/services/app_profile.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('shouldForceQaSemantics', () {
    test('returns true in dev when CHRONOS_QA_SEMANTICS=1', () {
      expect(
        shouldForceQaSemantics(
          isDev: true,
          env: {'CHRONOS_QA_SEMANTICS': '1'},
        ),
        isTrue,
      );
    });

    test('returns false in release even when CHRONOS_QA_SEMANTICS=1', () {
      expect(
        shouldForceQaSemantics(
          isDev: false,
          env: {'CHRONOS_QA_SEMANTICS': '1'},
        ),
        isFalse,
      );
    });

    test('returns false in dev when variable is missing, 0, true, or empty', () {
      expect(shouldForceQaSemantics(isDev: true, env: {}), isFalse);
      expect(
        shouldForceQaSemantics(
          isDev: true,
          env: {'CHRONOS_QA_SEMANTICS': '0'},
        ),
        isFalse,
      );
      expect(
        shouldForceQaSemantics(
          isDev: true,
          env: {'CHRONOS_QA_SEMANTICS': 'true'},
        ),
        isFalse,
      );
      expect(
        shouldForceQaSemantics(
          isDev: true,
          env: {'CHRONOS_QA_SEMANTICS': ''},
        ),
        isFalse,
      );
    });
  });
}
