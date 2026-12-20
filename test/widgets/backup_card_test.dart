import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/api/backup.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/backup_card.dart';
import 'package:chronos_app/widgets/collapsible_section.dart';

import '../support/fake_rust_api.dart';

Widget _wrap(Widget child) {
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    home: Scaffold(
      body: SingleChildScrollView(
        child: child,
      ),
    ),
  );
}

class _BackupFakeApi extends FakeRustLibApi {
  List<BackupFileDto> backupFiles = [];
  BackupResult? exportResult;
  BackupResult? importResult;
  bool exportCalled = false;
  String? lastImportedPath;

  void reset() {
    backupFiles = [];
    exportResult = null;
    importResult = null;
    exportCalled = false;
    lastImportedPath = null;
  }

  @override
  Future<List<BackupFileDto>> crateApiBackupListBackupFiles() async => backupFiles;

  @override
  Future<BackupResult> crateApiBackupExportSettingsToFile() async {
    exportCalled = true;
    return exportResult ??
        BackupResult(
          success: true,
          message: 'ok',
          path: '/home/user/Documents/chronos-backup-20261120-1500.json',
          rulesCount: PlatformInt64Util.from(3),
          whitelistGroupsCount: PlatformInt64Util.from(2),
          configCount: PlatformInt64Util.from(5),
        );
  }

  @override
  Future<BackupResult> crateApiBackupImportSettingsFromFile({
    required String path,
  }) async {
    lastImportedPath = path;
    return importResult ??
        BackupResult(
          success: true,
          message: 'ok',
          path: path,
          rulesCount: PlatformInt64Util.from(3),
          whitelistGroupsCount: PlatformInt64Util.from(2),
          configCount: PlatformInt64Util.from(5),
        );
  }
}

void main() {
  final fake = _BackupFakeApi();

  setUpAll(() {
    RustLib.initMock(api: fake);
  });

  setUp(() {
    CollapsibleSectionState.resetSessionState();
    fake.reset();
    appLocale.value = const Locale('pt');
  });

  group('BackupCard widget tests', () {
    testWidgets('a lista mostra os arquivos do fake', (tester) async {
      fake.backupFiles = [
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261120-1200.json',
          fileName: 'chronos-backup-20261120-1200.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(4096),
        ),
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261119-0900.json',
          fileName: 'chronos-backup-20261119-0900.json',
          modifiedUtc: PlatformInt64Util.from(1795100000),
          sizeBytes: PlatformInt64Util.from(2048),
        ),
      ];

      await tester.pumpWidget(_wrap(const BackupCard()));
      await tester.pumpAndSettle();

      expect(find.text('chronos-backup-20261120-1200.json'), findsOneWidget);
      expect(find.text('chronos-backup-20261119-0900.json'), findsOneWidget);
      expect(find.textContaining('4.0 KB'), findsOneWidget);
      expect(find.textContaining('2.0 KB'), findsOneWidget);
    });

    testWidgets('exportar mostra o caminho retornado', (tester) async {
      const exportedPath = '/home/user/Documents/chronos-backup-20261120-1500.json';
      fake.exportResult = BackupResult(
        success: true,
        message: 'ok',
        path: exportedPath,
        rulesCount: PlatformInt64Util.from(3),
        whitelistGroupsCount: PlatformInt64Util.from(2),
        configCount: PlatformInt64Util.from(5),
      );

      await tester.pumpWidget(_wrap(const BackupCard()));
      await tester.pumpAndSettle();

      // Clica em Exportar configurações
      await tester.tap(find.widgetWithText(FilledButton, tr.exportarConfiguracoes));
      await tester.pumpAndSettle();

      expect(fake.exportCalled, isTrue);

      // O caminho retornado deve ser exibido tanto no banner quanto no SnackBar
      final expectedMsg = tr.backupExportadoPara(exportedPath);
      expect(find.text(expectedMsg), findsWidgets);
    });

    testWidgets('importar um arquivo mostra o resumo', (tester) async {
      fake.backupFiles = [
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261120-1200.json',
          fileName: 'chronos-backup-20261120-1200.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(4096),
        ),
      ];
      fake.importResult = BackupResult(
        success: true,
        message: 'ok',
        path: '/home/user/Documents/chronos-backup-20261120-1200.json',
        rulesCount: PlatformInt64Util.from(4),
        whitelistGroupsCount: PlatformInt64Util.from(2),
        configCount: PlatformInt64Util.from(7),
      );

      bool importedCallbackCalled = false;
      await tester.pumpWidget(
        _wrap(
          BackupCard(
            onImported: () => importedCallbackCalled = true,
          ),
        ),
      );
      await tester.pumpAndSettle();

      // Clica em Importar configurações no item da lista
      await tester.tap(find.widgetWithText(OutlinedButton, tr.importarConfiguracoes));
      await tester.pumpAndSettle();

      // Confirma que o diálogo de confirmação apareceu
      expect(find.byType(AlertDialog), findsOneWidget);
      expect(find.text(tr.confirmarImportacaoBackup), findsOneWidget);

      // Clica no botão de confirmação no diálogo
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.widgetWithText(FilledButton, tr.importarConfiguracoes),
        ),
      );
      await tester.pumpAndSettle();

      expect(fake.lastImportedPath, '/home/user/Documents/chronos-backup-20261120-1200.json');
      expect(importedCallbackCalled, isTrue);

      // Verifica exibição do resumo
      final expectedSummary = tr.backupResumoImportado(4, 2, 7);
      expect(find.text(expectedSummary), findsOneWidget);
    });

    testWidgets('importar com o fake devolvendo falha (Anti-Burla ativo) mostra a mensagem de erro', (tester) async {
      fake.backupFiles = [
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261120-1200.json',
          fileName: 'chronos-backup-20261120-1200.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(4096),
        ),
      ];

      const errorMsg = 'Anti-burla ativo: importação bloqueada pelo sistema';
      fake.importResult = BackupResult(
        success: false,
        message: errorMsg,
        path: '/home/user/Documents/chronos-backup-20261120-1200.json',
        rulesCount: PlatformInt64Util.from(0),
        whitelistGroupsCount: PlatformInt64Util.from(0),
        configCount: PlatformInt64Util.from(0),
      );

      await tester.pumpWidget(_wrap(const BackupCard()));
      await tester.pumpAndSettle();

      // Clica em Importar configurações no item da lista
      await tester.tap(find.widgetWithText(OutlinedButton, tr.importarConfiguracoes));
      await tester.pumpAndSettle();

      // Confirma importação no diálogo
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.widgetWithText(FilledButton, tr.importarConfiguracoes),
        ),
      );
      await tester.pumpAndSettle();

      // Verifica que a mensagem de erro foi exibida
      expect(find.text(errorMsg), findsOneWidget);
      expect(find.byType(SnackBar), findsOneWidget);
    });

    testWidgets('com antiCheatActive=true, mostra aviso e desabilita importação', (tester) async {
      fake.backupFiles = [
        BackupFileDto(
          path: '/home/user/Documents/chronos-backup-20261120-1200.json',
          fileName: 'chronos-backup-20261120-1200.json',
          modifiedUtc: PlatformInt64Util.from(1795200000),
          sizeBytes: PlatformInt64Util.from(4096),
        ),
      ];

      await tester.pumpWidget(_wrap(const BackupCard(antiCheatActive: true)));
      await tester.pumpAndSettle();

      // Verifica aviso de anti-burla ativo
      expect(find.text(tr.antiBurlaAtivoImportacaoBloqueada), findsOneWidget);

      // Botão de importação deve estar desabilitado
      final importBtn = tester.widget<OutlinedButton>(
        find.widgetWithText(OutlinedButton, tr.importarConfiguracoes),
      );
      expect(importBtn.onPressed, isNull);
    });

    testWidgets('mostra caminhos reais da plataforma sem ~/ ou /home/user e suporta seletor de arquivo', (tester) async {
      const winDocs = r'C:\Users\Alice\Documents';
      const winDownloads = r'C:\Users\Alice\Downloads';
      const winExample = r'C:\Users\Alice\Documents\chronos-backup-20261120-1200.json';
      String? importedPickedPath;

      await tester.pumpWidget(
        _wrap(
          BackupCard(
            getBackupPathsFn: () async => const BackupPathsDto(
              exportDir: winDocs,
              searchDirs: [winDocs, winDownloads],
              examplePath: winExample,
            ),
            pickBackupFileFn: () async => r'C:\Users\Alice\Downloads\chronos-backup-picked.json',
            importFn: (p) async {
              importedPickedPath = p;
              return BackupResult(
                success: true,
                message: 'ok',
                path: p,
                rulesCount: PlatformInt64Util.from(1),
                whitelistGroupsCount: PlatformInt64Util.from(0),
                configCount: PlatformInt64Util.from(2),
              );
            },
          ),
        ),
      );
      await tester.pumpAndSettle();

      expect(find.textContaining('~/'), findsNothing);
      expect(find.textContaining('/home/user/'), findsNothing);
      expect(find.textContaining(winDocs), findsWidgets);
      expect(find.textContaining(winDownloads), findsWidgets);
      expect(find.text(winExample), findsOneWidget);

      await tester.tap(find.widgetWithText(OutlinedButton, tr.escolherArquivoBackup));
      await tester.pumpAndSettle();
      expect(find.byType(AlertDialog), findsOneWidget);
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.widgetWithText(FilledButton, tr.importarConfiguracoes),
        ),
      );
      await tester.pumpAndSettle();
      expect(importedPickedPath, r'C:\Users\Alice\Downloads\chronos-backup-picked.json');
    });
  });
}
