import 'package:chronos_app/services/app_profile.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  tearDown(() {
    ChronosProfile.isDevOverride = null;
  });

  test('qaTimescaleFor is ALWAYS 1 in release regardless of env var', () {
    expect(ChronosProfile.qaTimescaleFor(isDev: false, rawEnv: '60'), 1);
    expect(ChronosProfile.qaTimescaleFor(isDev: false, rawEnv: '3600'), 1);
    expect(ChronosProfile.qaTimescaleFor(isDev: false, rawEnv: null), 1);
  });

  test('qaTimescaleFor parses >= 1 in dev and falls back to 1 on invalid values', () {
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: '60'), 60);
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: ' 120 '), 120);
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: '0'), 1);
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: '-10'), 1);
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: 'abc'), 1);
    expect(ChronosProfile.qaTimescaleFor(isDev: true, rawEnv: null), 1);
  });

  test('qaTimescale and scaleDuration return unscaled values in release', () {
    ChronosProfile.isDevOverride = false;
    expect(ChronosProfile.qaTimescale, 1);
    expect(
      ChronosProfile.scaleDuration(const Duration(seconds: 60)),
      const Duration(seconds: 60),
    );
  });
}
