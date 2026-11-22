import 'package:flutter_test/flutter_test.dart';
import 'package:chronos_app/theme/chronos_styles.dart';

void main() {
  test('parseStyleId parses known ids and falls back to minimalSlate', () {
    expect(parseStyleId('aurora'), equals(ChronosStyleId.aurora));
    expect(parseStyleId('minimalSlate'), equals(ChronosStyleId.minimalSlate));
    expect(parseStyleId('highContrast'), equals(ChronosStyleId.highContrast));
    expect(parseStyleId('foo'), equals(ChronosStyleId.minimalSlate));
    expect(parseStyleId(''), equals(ChronosStyleId.minimalSlate));
    expect(parseStyleId(null), equals(ChronosStyleId.minimalSlate));
  });
}
