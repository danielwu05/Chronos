import 'dart:io';

import 'package:chronos_app/main.dart';
import 'package:chronos_app/platform/linux_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/screens/db_corrupt_screen.dart';
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

void main() {
  late FakeRustLibApi fakeApi;

  setUpAll(() {
    fakeApi = FakeRustLibApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    PlatformServices.setTestOverride(
      LinuxPlatformServices(
        processRunner: (_, _) async => ProcessResult(0, 1, '', ''),
      ),
    );
    appLocale.value = const Locale('pt');
    chronosDbPath = '/home/user/Documents/chronos.db';
    fakeApi.databaseHealthValue = 'ok';
    fakeApi.databaseBackupInfoValue = null;
    fakeApi.protectionStateOutsideDbValue = 'none';
    fakeApi.hasLoadedRulesSnapshotValue = false;
    fakeApi.setupDatabaseResult = true;
    fakeApi.isOnboardedValue = true;
    fakeApi.restoreError = null;
    fakeApi.startFreshError = null;
    fakeApi.setupCalls = 0;
    fakeApi.restoreCalls = 0;
    fakeApi.startFreshCalls = 0;
    fakeApi.reportDbCorruptTamperCalls = 0;
  });

  tearDown(() => PlatformServices.setTestOverride(null));

  Future<void> pumpCorruptApp(WidgetTester tester, {Size size = const Size(800, 800)}) async {
    tester.view.physicalSize = size;
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.runAsync(() async {
      await tester.pumpWidget(const ChronosApp(isDbReady: false));
      await Future<void>.delayed(const Duration(milliseconds: 80));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 50));
  }

  testWidgets(
      'E2-1: isDbReady=false with health corrupt:truncado shows DbCorruptScreen and not onboarding',
      (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    expect(find.byType(DbCorruptScreen), findsOneWidget);
    expect(find.text('Os dados do Chronos estão danificados'), findsOneWidget);
    expect(find.textContaining('truncado'), findsOneWidget);
    expect(find.textContaining('/home/user/Documents/chronos.db'), findsOneWidget);
    expect(find.byType(OnboardingScreen), findsNothing);
  });

  testWidgets(
      'E2-2: without valid backup Restore button is absent; with valid backup it appears with date',
      (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:cabeçalho inválido';
    fakeApi.databaseBackupInfoValue = null;

    await pumpCorruptApp(tester);
    expect(find.text('Restaurar backup automático'), findsNothing);

    // Remount with valid backup info
    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';

    await pumpCorruptApp(tester);
    expect(find.text('Restaurar backup automático'), findsOneWidget);
    expect(find.textContaining('06/12/2026 14:30 (chronos.db.bak)'), findsOneWidget);
  });

  testWidgets('E2-3: restore ok calls restoreDatabaseFromBackup and setupDatabase and leaves screen',
      (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester, size: const Size(1200, 800));
    expect(find.byType(DbCorruptScreen), findsOneWidget);

    await tester.runAsync(() async {
      await tester.tap(find.text('Restaurar backup automático'));
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));

    expect(fakeApi.restoreCalls, 1);
    expect(fakeApi.setupCalls, 1);
    expect(find.byType(DbCorruptScreen), findsNothing);
    expect(find.byType(HomeScreen), findsOneWidget);
  });

  testWidgets('E2-4: restore error shows message and stays on DbCorruptScreen', (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';
    fakeApi.restoreError = 'Nenhum backup automático válido encontrado';

    await pumpCorruptApp(tester);

    await tester.runAsync(() async {
      await tester.tap(find.text('Restaurar backup automático'));
      await Future<void>.delayed(const Duration(milliseconds: 80));
    });
    await tester.pump();

    expect(fakeApi.restoreCalls, 1);
    expect(fakeApi.setupCalls, 0);
    expect(find.byType(DbCorruptScreen), findsOneWidget);
    expect(find.textContaining('Nenhum backup automático válido encontrado'), findsOneWidget);
  });

  testWidgets('E2-5: start fresh asks confirmation; cancel does not call API; confirm goes to onboarding',
      (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    await tester.tap(find.text('Começar do zero'));
    await tester.pumpAndSettle();

    expect(find.text('Começar do zero?'), findsOneWidget);
    expect(
      find.textContaining('Suas regras e histórico deste aparelho serão perdidos'),
      findsOneWidget,
    );
    expect(find.textContaining('.corrupt-'), findsOneWidget);

    await tester.tap(find.text('Cancelar'));
    await tester.pumpAndSettle();

    expect(fakeApi.startFreshCalls, 0);
    expect(find.byType(DbCorruptScreen), findsOneWidget);

    await tester.tap(find.text('Começar do zero'));
    await tester.pumpAndSettle();

    final confirmButtons = find.descendant(
      of: find.byType(AlertDialog),
      matching: find.text('Começar do zero'),
    );
    await tester.runAsync(() async {
      await tester.tap(confirmButtons);
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));

    expect(fakeApi.startFreshCalls, 1);
    expect(find.byType(DbCorruptScreen), findsNothing);
    expect(find.byType(OnboardingScreen), findsOneWidget);
  });

  testWidgets('E2-retry: retry calls setupDatabase; stays on error and leaves on success',
      (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:disco indisponível';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    await tester.runAsync(() async {
      await tester.tap(find.text('Tentar de novo'));
      await Future<void>.delayed(const Duration(milliseconds: 80));
    });
    await tester.pump();

    expect(fakeApi.setupCalls, 1);
    expect(find.byType(DbCorruptScreen), findsOneWidget);
    expect(find.textContaining('Ainda não foi possível abrir o banco de dados'), findsOneWidget);

    fakeApi.databaseHealthValue = 'ok';
    fakeApi.setupDatabaseResult = true;

    await tester.runAsync(() async {
      await tester.tap(find.text('Tentar de novo'));
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));

    expect(fakeApi.setupCalls, 2);
    expect(find.byType(DbCorruptScreen), findsNothing);
    expect(find.byType(HomeScreen), findsOneWidget);
  });

  testWidgets('E2-8: isDbReady=false with health missing shows OnboardingScreen', (tester) async {
    fakeApi.databaseHealthValue = 'missing';

    await pumpCorruptApp(tester);

    expect(find.byType(OnboardingScreen), findsOneWidget);
    expect(find.text('Os dados do Chronos estão danificados'), findsNothing);
  });

  testWidgets('E2-9: renders without overflow at 400x800 and 1200x800', (tester) async {
    chronosDbPath =
        '/home/usuario_com_nome_bem_comprido/Documents/pasta_muito_longa/chronos-dev.db';
    fakeApi.databaseHealthValue = 'corrupt:PRAGMA quick_check falhou na página 42';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos-dev.db.bak)';
    fakeApi.restoreError = 'Erro simulado de restauração para testar quebra de linha no cartão';

    for (final size in const [Size(400, 800), Size(1200, 800)]) {
      await pumpCorruptApp(tester, size: size);
      await tester.runAsync(() async {
        await tester.tap(find.text('Restaurar backup automático'));
        await Future<void>.delayed(const Duration(milliseconds: 80));
      });
      await tester.pump();

      expect(tester.takeException(), isNull, reason: 'No overflow at $size');
      expect(find.byType(DbCorruptScreen), findsOneWidget);
      await tester.pumpWidget(const SizedBox.shrink());
      await tester.pump();
    }
  });

  testWidgets('E2-r2-1: restore reloads saved primary language from database', (tester) async {
    appLocale.value = const Locale('en');
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';
    fakeApi.setupDatabaseResult = true;
    await fakeApi.crateApiSimpleSetPrimaryLanguage(lang: 'pt-BR');

    await pumpCorruptApp(tester);
    expect(appLocale.value.languageCode, 'en');

    await tester.runAsync(() async {
      await tester.tap(find.text('Restore automatic backup')); // app em inglês neste teste
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));

    expect(fakeApi.restoreCalls, 1);
    expect(appLocale.value.languageCode, 'pt');
  });

  testWidgets('E2-r2-2: restore with empty saved language keeps current locale without error',
      (tester) async {
    appLocale.value = const Locale('en');
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';
    fakeApi.setupDatabaseResult = true;
    await fakeApi.crateApiSimpleSetPrimaryLanguage(lang: '');

    await pumpCorruptApp(tester);

    await tester.runAsync(() async {
      await tester.tap(find.text('Restore automatic backup')); // app em inglês neste teste
      await Future<void>.delayed(const Duration(milliseconds: 120));
    });
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 80));

    expect(tester.takeException(), isNull);
    expect(fakeApi.restoreCalls, 1);
    expect(appLocale.value.languageCode, 'en');
  });

  testWidgets(
      'E3a-1: ab:<t> hides Start fresh, shows reason with local date, keeps Restore and Retry',
      (tester) async {
    final untilUtc =
        DateTime.now().add(const Duration(hours: 3)).toUtc().millisecondsSinceEpoch ~/ 1000;
    final localDt = DateTime.fromMillisecondsSinceEpoch(untilUtc * 1000, isUtc: true).toLocal();
    String two(int n) => n.toString().padLeft(2, '0');
    final expectedDate =
        '${two(localDt.day)}/${two(localDt.month)}/${localDt.year} ${two(localDt.hour)}:${two(localDt.minute)}';

    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.databaseBackupInfoValue = '06/12/2026 14:30 (chronos.db.bak)';
    fakeApi.protectionStateOutsideDbValue = 'ab:$untilUtc';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    expect(find.text('Começar do zero'), findsNothing);
    expect(
      find.text('Indisponível enquanto o Anti-Burla estiver ativo (até $expectedDate).'),
      findsOneWidget,
    );
    expect(find.text('Restaurar backup automático'), findsOneWidget);
    expect(find.text('Tentar de novo'), findsOneWidget);
  });

  testWidgets('E3a-2: parental hides Start fresh and shows guardian message', (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.protectionStateOutsideDbValue = 'parental';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    expect(find.text('Começar do zero'), findsNothing);
    expect(find.text('Peça ao responsável.'), findsOneWidget);
    expect(find.text('Tentar de novo'), findsOneWidget);
  });

  testWidgets('E3a-3: unknown hides Start fresh and shows fail-closed message', (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.protectionStateOutsideDbValue = 'unknown';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    expect(find.text('Começar do zero'), findsNothing);
    expect(
      find.text('Indisponível: não foi possível confirmar que a proteção está desligada.'),
      findsOneWidget,
    );
    expect(find.text('Tentar de novo'), findsOneWidget);
  });

  testWidgets('E3a-4: none shows Start fresh (E2 regression)', (tester) async {
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.protectionStateOutsideDbValue = 'none';
    fakeApi.setupDatabaseResult = false;

    await pumpCorruptApp(tester);

    expect(find.text('Começar do zero'), findsOneWidget);
    expect(fakeApi.reportDbCorruptTamperCalls, 0);
  });

  testWidgets('E3a-android: fake MethodChannel reads AB/parental/error outside DB',
      (tester) async {
    const channel = MethodChannel('chronos/platform');
    String channelResult = 'ab:0';
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'getProtectionStateOutsideDb') {
        if (channelResult == 'THROW') {
          throw PlatformException(code: 'ERR', message: 'boom');
        }
        return channelResult;
      }
      return null;
    });
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
    });

    Future<void> pumpAndroidScreen() async {
      await tester.runAsync(() async {
        await tester.pumpWidget(
          MaterialApp(
            locale: const Locale('pt'),
            supportedLocales: AppLocalizations.supportedLocales,
            localizationsDelegates: AppLocalizations.localizationsDelegates,
            home: DbCorruptScreen(
              reason: 'truncado',
              dbPath: '/data/user/0/chronos/chronos.db',
              isAndroidOverride: true,
              onRetrySetup: () async => false,
              onStartedFresh: () async {},
            ),
          ),
        );
        await Future<void>.delayed(const Duration(milliseconds: 60));
      });
      await tester.pump();
    }

    // Android AB active
    await pumpAndroidScreen();
    expect(find.text('Começar do zero'), findsNothing);
    expect(find.text('Indisponível enquanto o Anti-Burla estiver ativo.'), findsOneWidget);
    expect(fakeApi.reportDbCorruptTamperCalls, 1);

    // Android parental active
    channelResult = 'parental';
    await tester.pumpWidget(const SizedBox.shrink());
    await pumpAndroidScreen();
    expect(find.text('Começar do zero'), findsNothing);
    expect(find.text('Peça ao responsável.'), findsOneWidget);

    // Android channel error -> fail-closed unknown
    channelResult = 'THROW';
    await tester.pumpWidget(const SizedBox.shrink());
    await pumpAndroidScreen();
    expect(find.text('Começar do zero'), findsNothing);
    expect(
      find.text('Indisponível: não foi possível confirmar que a proteção está desligada.'),
      findsOneWidget,
    );
  });

  testWidgets('E3b2-6: degraded rules active line appears only when snapshot is loaded',
      (tester) async {
    const activeMsg = 'Suas regras continuam valendo, com metade da cota, até restaurar.';
    fakeApi.databaseHealthValue = 'corrupt:truncado';
    fakeApi.protectionStateOutsideDbValue = 'ab:0';
    fakeApi.setupDatabaseResult = false;

    fakeApi.hasLoadedRulesSnapshotValue = false;
    await pumpCorruptApp(tester);
    expect(find.text(activeMsg), findsNothing);

    await tester.pumpWidget(const SizedBox.shrink());
    await tester.pump();
    fakeApi.hasLoadedRulesSnapshotValue = true;
    await pumpCorruptApp(tester);
    expect(find.text(activeMsg), findsOneWidget);
  });

  testWidgets('E3b4-widget: Android with loaded snapshot shows rules-active banner',
      (tester) async {
    const channel = MethodChannel('chronos/platform');
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (call) async {
      if (call.method == 'getProtectionStateOutsideDb') return 'ab:0';
      return null;
    });
    addTearDown(() {
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, null);
    });

    const activeMsg = 'Suas regras continuam valendo, com metade da cota, até restaurar.';
    fakeApi.hasLoadedRulesSnapshotValue = true;

    await tester.runAsync(() async {
      await tester.pumpWidget(
        MaterialApp(
          locale: const Locale('pt'),
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          home: DbCorruptScreen(
            reason: 'truncado',
            dbPath: '/data/user/0/chronos/chronos.db',
            isAndroidOverride: true,
            onRetrySetup: () async => false,
            onStartedFresh: () async {},
          ),
        ),
      );
      await Future<void>.delayed(const Duration(milliseconds: 60));
    });
    await tester.pump();

    expect(find.text(activeMsg), findsOneWidget);
  });
}
