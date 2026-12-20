import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import 'support/fake_rust_api.dart';

class _LegacyWinFakeRustApi extends FakeRustLibApi {
  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.5,
        screenThresholdHentai: 0.5,
        screenThresholdSexy: 0.6,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => const [];
}

Future<String> _opensslUtf16LeExtensionId(String windowsPath) async {
  final units = windowsPath.codeUnits;
  final utf16Le = Uint8List(units.length * 2);
  for (int i = 0; i < units.length; i++) {
    final cu = units[i];
    utf16Le[i * 2] = cu & 0xff;
    utf16Le[i * 2 + 1] = (cu >> 8) & 0xff;
  }
  final proc = await Process.start('openssl', ['dgst', '-sha256', '-binary']);
  proc.stdin.add(utf16Le);
  await proc.stdin.close();
  final digest = await proc.stdout.fold<List<int>>([], (acc, chunk) => acc..addAll(chunk));
  final exitCode = await proc.exitCode;
  expect(exitCode, equals(0));
  return ExtensionPackager.extensionIdFromSpkiSha256(Uint8List.fromList(digest));
}

Future<({int status, String? allowOrigin})> _sendGet(
  HttpClient client,
  String baseUrl,
  String path, {
  String? origin,
}) async {
  final req = await client.openUrl('GET', Uri.parse('$baseUrl$path'));
  if (origin != null) {
    req.headers.set('Origin', origin);
  }
  final res = await req.close();
  await res.drain<void>();
  return (
    status: res.statusCode,
    allowOrigin: res.headers.value('access-control-allow-origin'),
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    RustLib.initMock(api: _LegacyWinFakeRustApi());
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDownAll(() async {
    await WebBlockServer.stop();
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
  });

  tearDown(() async {
    await WebBlockServer.stop();
    ChronosGuardService.isWindowsOverride = null;
    ChronosProfile.isDevOverride = null;
    WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
  });

  group('SEC-1 Rodada 3 - ID legado da pasta antiga no Windows', () {
    test('ID legado: caminho exato, espacos/acentos UTF-16LE e caminho vazio', () async {
      const qaExe = r'C:\Users\daniel\chronos-src\build\windows\x64\runner\Debug\chronos_app.exe';
      const qaLegacyAssets =
          r'C:\Users\daniel\chronos-src\build\windows\x64\runner\Debug\data\chronos_assets\chronos_extension';

      final resolvedDir = ExtensionPackager.resolveLegacyWindowsAssetsExtensionDir(
        executablePathOverride: qaExe,
      );
      expect(resolvedDir, equals(qaLegacyAssets));
      expect(
        ExtensionPackager.extensionIdFromWindowsPath(resolvedDir!),
        equals('cpcdmnfkdoafiocpgeiilpgiehlonpmf'),
      );

      // Capitalizacao real deve ser preservada (minuscula diferente muda o hash)
      expect(
        ExtensionPackager.extensionIdFromWindowsPath(qaLegacyAssets.toLowerCase()),
        isNot(equals('cpcdmnfkdoafiocpgeiilpgiehlonpmf')),
      );

      // Caminho com espacos e acentos: UTF-16LE SHA-256
      const accentedExe = r'C:\Program Files\Chronos é\chronos_app.exe';
      const accentedAssets =
          r'C:\Program Files\Chronos é\data\chronos_assets\chronos_extension';
      final resolvedAccented = ExtensionPackager.resolveLegacyWindowsAssetsExtensionDir(
        executablePathOverride: accentedExe,
      );
      expect(resolvedAccented, equals(accentedAssets));
      final expectedAccentedId = await _opensslUtf16LeExtensionId(accentedAssets);
      expect(
        ExtensionPackager.extensionIdFromWindowsPath(resolvedAccented!),
        equals(expectedAccentedId),
      );
      expect(ExtensionPackager.isValidChromeExtensionId(expectedAccentedId), isTrue);

      // Caminho vazio -> null / nenhum ID registrado
      expect(ExtensionPackager.extensionIdFromWindowsPath(''), isNull);
      expect(ExtensionPackager.extensionIdFromWindowsPath('   '), isNull);
      expect(
        ExtensionPackager.resolveLegacyWindowsAssetsExtensionDir(executablePathOverride: ''),
        isNull,
      );
      expect(
        ExtensionPackager.resolveLegacyWindowsAssetsExtensionDir(executablePathOverride: '   '),
        isNull,
      );
    });

    test('Inicializacao no Windows registra ID legado, nao duplica e recupera JSON corrompido', () async {
      final tmpData = await Directory.systemTemp.createTemp('chronos_win_legacy_reg_');
      try {
        const qaExe = r'C:\Users\daniel\chronos-src\build\windows\x64\runner\Debug\chronos_app.exe';
        final regFile = File('${tmpData.path}/${WebBlockServer.registeredExtensionIdsFileName}');

        // 1) Primeira inicializacao no Windows: grava o ID legado na lista
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: true,
            isAndroidOverride: false,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        expect(regFile.existsSync(), isTrue);
        final list1 = jsonDecode(regFile.readAsStringSync()) as List<dynamic>;
        expect(list1, equals(['cpcdmnfkdoafiocpgeiilpgiehlonpmf']));

        // 2) Rodar novamente nao duplica
        await WebBlockServer.stop();
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: true,
            isAndroidOverride: false,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        final list2 = jsonDecode(regFile.readAsStringSync()) as List<dynamic>;
        expect(list2, equals(['cpcdmnfkdoafiocpgeiilpgiehlonpmf']));

        // 3) Lista antiga corrompida -> recriada com o ID (sem crash)
        await WebBlockServer.stop();
        WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
        regFile.writeAsStringSync('{corrupted-json-not-a-list', flush: true);

        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: true,
            isAndroidOverride: false,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        final listRecovered = jsonDecode(regFile.readAsStringSync()) as List<dynamic>;
        expect(listRecovered, equals(['cpcdmnfkdoafiocpgeiilpgiehlonpmf']));

        // 4) Caminho vazio na inicializacao -> nenhum ID novo registrado
        await WebBlockServer.stop();
        WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
        if (regFile.existsSync()) regFile.deleteSync();
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: true,
            isAndroidOverride: false,
            executablePathOverride: '',
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        expect(regFile.existsSync(), isFalse);

        // 5) ChronosProfile.resolveDataDir no Windows aponta para LOCALAPPDATA (release e dev)
        expect(
          ChronosProfile.resolveDataDir(
            isWindows: true,
            isDev: true,
            env: {'LOCALAPPDATA': r'C:\Users\daniel\AppData\Local'},
          ),
          equals(r'C:\Users\daniel\AppData\Local\chronos-dev'),
        );
        expect(
          ChronosProfile.resolveDataDir(
            isWindows: true,
            isDev: false,
            env: {'LOCALAPPDATA': r'C:\Users\daniel\AppData\Local'},
          ),
          equals(r'C:\Users\daniel\AppData\Local\chronos'),
        );
      } finally {
        await tmpData.delete(recursive: true);
      }
    });

    test('Origem: ID legado retorna 200 em Dart, outro ID retorna 403, e guia continua na pasta nova com key', () async {
      final tmpData = await Directory.systemTemp.createTemp('chronos_win_origin_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_win_home_');
      final tmpBundle = await Directory.systemTemp.createTemp('chronos_win_bundle_');
      try {
        const qaExe = r'C:\Users\daniel\chronos-src\build\windows\x64\runner\Debug\chronos_app.exe';
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: true,
            isAndroidOverride: false,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

        final legacyRes = await _sendGet(
          client,
          baseUrl,
          '/api/status',
          origin: 'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
        );
        expect(legacyRes.status, HttpStatus.ok);
        expect(
          legacyRes.allowOrigin,
          equals('chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf'),
        );

        final otherRes = await _sendGet(
          client,
          baseUrl,
          '/api/status',
          origin: 'chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
        );
        expect(otherRes.status, HttpStatus.forbidden);
        expect(otherRes.allowOrigin, isNull);

        // Pasta antiga do bundle NAO recebe "key" e o guia continua apontando para a pasta nova com key.
        final legacyAssetDir = Directory('${tmpBundle.path}/data/chronos_assets/chronos_extension');
        await legacyAssetDir.create(recursive: true);
        await File('chronos_extension/manifest.json')
            .copy('${legacyAssetDir.path}/manifest.json');
        await File('chronos_extension/background.js')
            .copy('${legacyAssetDir.path}/background.js');

        await ExtensionPackager.prepareUnpackedExtension(
          projectRootOverride: '${tmpBundle.path}/data/chronos_assets',
          homeDirOverride: tmpHome.path,
          isWindowsOverride: true,
        );

        final legacyManifest = jsonDecode(
          File('${legacyAssetDir.path}/manifest.json').readAsStringSync(),
        ) as Map<String, dynamic>;
        expect(legacyManifest.containsKey('key'), isFalse);

        ChronosGuardService.isWindowsOverride = true;
        final guideDir = BrowserExtensionInstaller.getChromeExtensionDir(
          homeOverride: tmpHome.path,
          isWindowsOverride: true,
        );
        expect(guideDir, contains('AppData'));
        final guideManifest = jsonDecode(
          File('$guideDir/manifest.json').readAsStringSync(),
        ) as Map<String, dynamic>;
        expect(guideManifest['key'], isA<String>());
        expect(
          ExtensionPackager.extensionIdFromPublicKey(guideManifest['key'] as String),
          equals(ExtensionPackager.defaultChromeExtensionId),
        );
      } finally {
        await tmpData.delete(recursive: true);
        await tmpHome.delete(recursive: true);
        await tmpBundle.delete(recursive: true);
      }
    });

    test('Linux e Android: nada e registrado pelo caminho legado do Windows', () async {
      final tmpData = await Directory.systemTemp.createTemp('chronos_non_win_reg_');
      try {
        const qaExe = r'C:\Users\daniel\chronos-src\build\windows\x64\runner\Debug\chronos_app.exe';
        final regFile = File('${tmpData.path}/${WebBlockServer.registeredExtensionIdsFileName}');

        // Linux
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: false,
            isAndroidOverride: false,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        expect(regFile.existsSync(), isFalse);
        final linuxRes = await _sendGet(
          client,
          'http://127.0.0.1:${WebBlockServer.port}',
          '/api/status',
          origin: 'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
        );
        expect(linuxRes.status, HttpStatus.forbidden);

        // Android
        await WebBlockServer.stop();
        WebBlockServer.clearRegisteredChromeExtensionIdsForTest();
        expect(
          await WebBlockServer.start(
            port: 0,
            requireAuth: false,
            isWindowsOverride: false,
            isAndroidOverride: true,
            executablePathOverride: qaExe,
            dataDirOverride: tmpData.path,
          ),
          isTrue,
        );
        expect(regFile.existsSync(), isFalse);
        final androidRes = await _sendGet(
          client,
          'http://127.0.0.1:${WebBlockServer.port}',
          '/api/status',
          origin: 'chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf',
        );
        expect(androidRes.status, HttpStatus.forbidden);
      } finally {
        await tmpData.delete(recursive: true);
      }
    });
  });
}
