// ignore_for_file: avoid_print
import 'dart:io';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:chronos_app/main.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show ExternalLibrary;

Directory? _testDataDir;

ExternalLibrary? _resolveTestRustLibrary() {
  if (Platform.isAndroid || Platform.isIOS) return null;
  final bundled = resolveBundledRustLibraryPath();
  if (bundled != null && File(bundled).existsSync()) {
    return ExternalLibrary.open(bundled);
  }
  const fallbackDebug = 'rust/target/debug/librust_lib_chronos_app.so';
  if (File(fallbackDebug).existsSync()) {
    return ExternalLibrary.open(fallbackDebug);
  }
  const fallbackRelease = 'rust/target/release/librust_lib_chronos_app.so';
  if (File(fallbackRelease).existsSync()) {
    return ExternalLibrary.open(fallbackRelease);
  }
  return null;
}

Future<void> initQaTestEnvironment({bool onboarded = true, String locale = 'pt'}) async {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  if (!RustLib.instance.initialized) {
    await RustLib.init(externalLibrary: _resolveTestRustLibrary());
  }
  setChronosProfile(dev: true);

  _testDataDir ??= Directory.systemTemp.createTempSync('chronos_qa_test_');

  final ok = await setupDatabase(appDataDir: _testDataDir!.path);
  if (!ok) {
    throw StateError('Falha ao inicializar o banco de dados temporário em ${_testDataDir!.path}');
  }

  if (onboarded) {
    await saveOnboardingChoice(appMode: 'SELF_CONTROL', deviceRole: 'NONE');
  } else {
    await resetOnboardingState();
  }

  setAppLanguageCode(locale);
}

Future<void> pumpChronosApp(WidgetTester tester) async {
  homeTabNotifier.value = 0;
  await tester.pumpWidget(const ChronosApp(isDbReady: true));
  await tester.pumpAndSettle(const Duration(milliseconds: 500));
}

Future<void> switchToTab(WidgetTester tester, int tabIndex) async {
  homeTabNotifier.value = tabIndex;
  await tester.pumpAndSettle(const Duration(milliseconds: 300));
}

Future<void> takeQaScreenshot(IntegrationTestWidgetsFlutterBinding binding, String screenName, [WidgetTester? tester]) async {
  try {
    if (Platform.isAndroid) {
      try {
        await binding.convertFlutterSurfaceToImage();
        if (tester != null) {
          await tester.pumpAndSettle(const Duration(milliseconds: 200));
        }
      } catch (e) {
        print('AVISO convertFlutterSurfaceToImage ($screenName): $e');
      }
    }
    await binding.takeScreenshot(screenName);
  } catch (e) {
    print('ERRO ao capturar tela "$screenName": $e');
  }
}
