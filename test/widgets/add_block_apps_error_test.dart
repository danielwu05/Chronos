import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _AppsReportFakeApi extends FakeRustLibApi {
  InstalledAppsReportDto report = const InstalledAppsReportDto(
    apps: <InstalledAppDto>[],
    error: null,
  );

  @override
  Future<InstalledAppsReportDto> crateApiSimpleGetInstalledApplicationsReport() async =>
      report;
}

void main() {
  late _AppsReportFakeApi fakeApi;

  setUpAll(() {
    fakeApi = _AppsReportFakeApi();
    RustLib.initMock(api: fakeApi);
  });

  testWidgets('W-3: AddBlockDialog shows visible error and retry button when app discovery fails, then loads Windows apps', (tester) async {
    final prevLocale = appLocale.value;
    setAppLanguageCode('en-US');
    addTearDown(() => appLocale.value = prevLocale);
    fakeApi.rules = [];
    fakeApi.whitelistGroups = [];
    fakeApi.report = const InstalledAppsReportDto(
      apps: <InstalledAppDto>[],
      error: 'Start Menu unavailable',
    );

    tester.view.physicalSize = const Size(1366, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('en'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: const Scaffold(
          body: AddBlockDialog(),
        ),
      ),
    );
    await tester.pumpAndSettle();

    expect(find.byKey(const ValueKey('add_block_apps_load_error')), findsOneWidget);
    expect(find.textContaining('Start Menu unavailable'), findsOneWidget);
    expect(find.text('Try again'), findsOneWidget);

    fakeApi.report = const InstalledAppsReportDto(
      apps: [
        InstalledAppDto(
          id: 'notepad.exe',
          name: 'Notepad',
          exec: 'notepad.exe',
          iconName: 'Utilitários',
          iconPath: '',
        ),
        InstalledAppDto(
          id: 'msedge.exe',
          name: 'Microsoft Edge',
          exec: 'msedge.exe',
          iconName: 'Navegadores',
          iconPath: '',
        ),
      ],
      error: null,
    );

    final retryBtn = find.text('Try again');
    await tester.ensureVisible(retryBtn);
    await tester.tap(retryBtn);
    await tester.pumpAndSettle();

    expect(find.byKey(const ValueKey('add_block_apps_load_error')), findsNothing);
    expect(find.text('Notepad'), findsOneWidget);
    expect(find.text('notepad.exe'), findsOneWidget);
    expect(find.text('Microsoft Edge'), findsOneWidget);
    expect(find.text('msedge.exe'), findsOneWidget);
  });
}
