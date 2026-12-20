import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _FakeAndroidPillPlatform extends AndroidPlatformServices {
  bool hideWhenAppOpen = false;
  int resetPositionCalls = 0;

  @override
  Future<bool> getPillHideWhenAppOpen() async => hideWhenAppOpen;

  @override
  Future<bool> setPillHideWhenAppOpen(bool enabled) async {
    hideWhenAppOpen = enabled;
    return true;
  }

  @override
  Future<bool> resetPillPosition() async {
    resetPositionCalls++;
    return true;
  }
}

class _PillFakeRustApi extends FakeRustLibApi {
  bool pillEnabled = true;
  FocusFiltersDto? savedFilters;

  @override
  bool crateApiSimpleGetDesktopPillEnabled() => pillEnabled;

  @override
  Future<ActionFeedback> crateApiSimpleSetDesktopPillEnabled({
    required bool enabled,
  }) async {
    pillEnabled = enabled;
    return const ActionFeedback(success: true, message: 'ok');
  }

  @override
  Future<ActionFeedback> crateApiSimpleSetFocusFilters({
    required FocusFiltersDto filters,
  }) async {
    savedFilters = filters;
    return const ActionFeedback(success: true, message: 'ok');
  }
}

void main() {
  late _PillFakeRustApi fakeApi;
  late _FakeAndroidPillPlatform fakeAndroid;

  setUp(() {
    fakeApi = _PillFakeRustApi();
    fakeAndroid = _FakeAndroidPillPlatform();
    RustLib.initMock(api: fakeApi);
    appLocale.value = const Locale('pt');
  });

  tearDown(() {
    RustLib.dispose();
  });

  testWidgets('Android pill settings section renders, persists toggles/sliders, resets position, and matches search',
      (tester) async {
    tester.view.physicalSize = const Size(1280, 1400);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          supportedLocales: AppLocalizations.supportedLocales,
          locale: const Locale('pt'),
          theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.dark),
          home: Scaffold(
            body: GeneralSettingsView(
              isAndroidOverride: true,
              androidPlatformOverride: fakeAndroid,
              onResetOnboarding: () {},
              onSettingsChanged: () {},
            ),
          ),
        ),
      );
      for (var i = 0; i < 20; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 30));
        await tester.pump();
        if (find.byKey(const Key('android_pill_enabled_switch')).evaluate().isNotEmpty) {
          break;
        }
      }
    });
    await tester.pumpAndSettle();

    expect(find.text(tr.pilulaFlutuanteAndroid), findsOneWidget);
    expect(find.text(tr.pilulaNaAreaDeTrabalho), findsNothing);

    final hideAppSwitch = find.byKey(const Key('android_pill_hide_when_app_open_switch'));
    await tester.ensureVisible(hideAppSwitch);
    await tester.pump();
    expect(tester.widget<SwitchListTile>(hideAppSwitch).value, isFalse);

    await tester.tap(hideAppSwitch);
    await tester.pumpAndSettle();
    expect(tester.widget<SwitchListTile>(hideAppSwitch).value, isTrue);
    expect(fakeAndroid.hideWhenAppOpen, isTrue);

    final eyeSwitch = find.byKey(const Key('android_pill_hide_to_eye_switch'));
    await tester.ensureVisible(eyeSwitch);
    await tester.pump();
    await tester.tap(eyeSwitch);
    await tester.pumpAndSettle();
    expect(fakeApi.savedFilters?.hudHideToEye, isTrue);

    expect(find.byKey(const Key('android_pill_alpha_slider')), findsOneWidget);
    expect(find.byKey(const Key('android_pill_scale_slider')), findsOneWidget);

    final resetBtn = find.byKey(const Key('android_pill_reset_position_button'));
    await tester.ensureVisible(resetBtn);
    await tester.pump();
    await tester.tap(resetBtn);
    await tester.pumpAndSettle();
    expect(fakeAndroid.resetPositionCalls, 1);

    final enabledSwitch = find.byKey(const Key('android_pill_enabled_switch'));
    await tester.ensureVisible(enabledSwitch);
    await tester.pump();
    await tester.tap(enabledSwitch);
    await tester.pumpAndSettle();
    expect(fakeApi.pillEnabled, isFalse);

    // Search filter finds the Android pill option.
    await tester.enterText(find.byType(TextField).first, 'Pílula flutuante');
    await tester.pump();
    expect(enabledSwitch, findsOneWidget);

    await tester.pumpWidget(const SizedBox.shrink());
    for (var i = 0; i < 6; i++) {
      await tester.pump(const Duration(seconds: 2));
    }
  });
}
