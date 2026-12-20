import 'dart:convert';
import 'dart:io';
import 'dart:ui';

import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/extension_crx_core.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  setUp(() => appLocale.value = const Locale('pt'));

  group('EXT-VER: extensionVersionFromAppVersion', () {
    test('converts 1.3.0+6 to 1.3.0.6', () {
      expect(ExtensionPackager.extensionVersionFromAppVersion('1.3.0+6'), equals('1.3.0.6'));
    });

    test('converts 2.0.0 without build number to 2.0.0.0', () {
      expect(ExtensionPackager.extensionVersionFromAppVersion('2.0.0'), equals('2.0.0.0'));
    });

    test('throws clear error when build > 65535 (Chrome limit)', () {
      expect(
        () => ExtensionPackager.extensionVersionFromAppVersion('1.3.0+65536'),
        throwsA(
          isA<FormatException>().having(
            (e) => e.message,
            'message',
            contains('65535'),
          ),
        ),
      );
    });
  });

  group('EXT-VER: crxExtensionVersionFromAppVersion (Linux CRX)', () {
    test('strictly increasing 1.3.1-rc.1 < 1.3.1-rc.2 < 1.3.1 < 1.3.2-rc.1 and above old local bumps', () async {
      final tmpRoot = await Directory.systemTemp.createTemp('chronos_crx_ver_');
      addTearDown(() => tmpRoot.delete(recursive: true));
      await File('${tmpRoot.path}/pubspec.yaml').writeAsString(
        'name: chronos_app\nversion: 1.3.1+7\n',
        flush: true,
      );

      final vRc1 = ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1-rc.1', rootDir: tmpRoot.path);
      final vRc2 = ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1-rc.2', rootDir: tmpRoot.path);
      final vFinal = ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1', rootDir: tmpRoot.path);
      final vNext = ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.2-rc.1', rootDir: tmpRoot.path);

      expect(vRc1, equals('1.3.1.701'));
      expect(vRc2, equals('1.3.1.702'));
      expect(vFinal, equals('1.3.1.799'));
      expect(vNext, equals('1.3.2.1'));

      expect(ExtensionCrxCore.compareVersions(vRc1, '1.3.1.7'), greaterThan(0));
      expect(ExtensionCrxCore.compareVersions(vRc1, '1.3.1.8'), greaterThan(0));
      expect(ExtensionCrxCore.compareVersions(vRc1, vRc2), lessThan(0));
      expect(ExtensionCrxCore.compareVersions(vRc2, vFinal), lessThan(0));
      expect(ExtensionCrxCore.compareVersions(vFinal, vNext), lessThan(0));

      // Also without pubspec
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1-rc.1'), equals('1.3.1.1'));
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1-rc.2'), equals('1.3.1.2'));
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1'), equals('1.3.1.99'));
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.2-rc.1'), equals('1.3.2.1'));
    });

    test('rejects invalid pre-release tags (-rc.0, -rc.99, -rc.100, -beta.1)', () {
      for (final bad in [
        '1.3.1-rc.0',
        '1.3.1-rc.99',
        '1.3.1-rc.100',
        '1.3.1-beta.1',
        '1.3.1-rc',
        'bad-version',
      ]) {
        expect(
          () => ExtensionCrxCore.crxExtensionVersionFromAppVersion(bad),
          throwsA(isA<FormatException>()),
          reason: 'Expected rejection for $bad',
        );
      }
    });

    test('enforces 65535 fourth-part limit', () {
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1+654'), equals('1.3.1.65499'));
      expect(ExtensionCrxCore.crxExtensionVersionFromAppVersion('1.3.1-rc.35+655'), equals('1.3.1.65535'));
      for (final over in ['1.3.1+655', '1.3.1-rc.36+655', '1.3.1+65536', '65536.0.0']) {
        expect(
          () => ExtensionCrxCore.crxExtensionVersionFromAppVersion(over),
          throwsA(
            isA<FormatException>().having((e) => e.message, 'message', contains('65535')),
          ),
          reason: 'Expected 65535 limit error for $over',
        );
      }
    });

    test('getExpectedExtensionVersion stays coherent on Linux CRX (1.3.1.701) vs Windows (no CRX -> 1.3.1.7)', () async {
      final realRoot = ExtensionPackager.findProjectRoot()!;
      final tmpRoot = await Directory.systemTemp.createTemp('chronos_exp_ver_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_exp_home_');
      final tmpKeyDir = await Directory.systemTemp.createTemp('chronos_exp_key_');
      addTearDown(() async {
        if (tmpRoot.existsSync()) await tmpRoot.delete(recursive: true);
        if (tmpHome.existsSync()) await tmpHome.delete(recursive: true);
        if (tmpKeyDir.existsSync()) await tmpKeyDir.delete(recursive: true);
      });

      await File('${tmpRoot.path}/pubspec.yaml').writeAsString(
        'name: chronos_app\nversion: 1.3.1+7\n',
        flush: true,
      );
      final chromeSrc = Directory('${tmpRoot.path}/chronos_extension')..createSync(recursive: true);
      await File('$realRoot/chronos_extension/manifest.json').copy('${chromeSrc.path}/manifest.json');

      // Windows (no CRX in bundle): uses extensionVersionFromAppVersion(pubspec) -> 1.3.1.7
      expect(
        BrowserExtensionInstaller.getExpectedExtensionVersion(
          homeOverride: tmpHome.path,
          projectRootOverride: tmpRoot.path,
          guardConfPathOverride: '${tmpRoot.path}/missing_guard.conf',
        ),
        equals('1.3.1.7'),
      );

      // Linux release (CRX in bundle with 1.3.1.701): takes max -> 1.3.1.701
      final pem = File('${tmpKeyDir.path}/k.pem');
      final gen = await Process.run('openssl', [
        'genpkey',
        '-algorithm',
        'RSA',
        '-pkeyopt',
        'rsa_keygen_bits:2048',
        '-out',
        pem.path,
      ]);
      expect(gen.exitCode, equals(0));
      final built = await ExtensionCrxCore.buildCrx3FromSourceDir(
        srcChromeDir: chromeSrc,
        pemPath: pem.path,
        buildVersion: ExtensionCrxCore.crxExtensionVersionFromAppVersion(
          '1.3.1-rc.1',
          rootDir: tmpRoot.path,
        ),
      );
      await File('${tmpRoot.path}/chronos_extension.crx').writeAsBytes(built.crxBytes, flush: true);

      expect(
        BrowserExtensionInstaller.getExpectedExtensionVersion(
          homeOverride: tmpHome.path,
          projectRootOverride: tmpRoot.path,
          guardConfPathOverride: '${tmpRoot.path}/missing_guard.conf',
        ),
        equals('1.3.1.701'),
      );
    });
  });

  group('EXT-VER: packaging writes app version to both manifests', () {
    test('packageAll updates Chrome and Firefox manifest versions and keeps rest identical', () async {
      final realRoot = ExtensionPackager.findProjectRoot();
      expect(realRoot, isNotNull);

      final tmpRoot = await Directory.systemTemp.createTemp('chronos_ext_ver_root_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_ext_ver_home_');
      addTearDown(() async {
        if (tmpRoot.existsSync()) await tmpRoot.delete(recursive: true);
        if (tmpHome.existsSync()) await tmpHome.delete(recursive: true);
      });

      await File('${tmpRoot.path}/pubspec.yaml').writeAsString(
        'name: chronos_app\nversion: 1.3.0+6\n',
        flush: true,
      );

      final chromeSrc = Directory('${tmpRoot.path}/chronos_extension');
      final ffSrc = Directory('${tmpRoot.path}/chronos_extension_firefox');
      await chromeSrc.create(recursive: true);
      await ffSrc.create(recursive: true);

      final origChromeStr = await File('$realRoot/chronos_extension/manifest.json').readAsString();
      final origFfStr = await File('$realRoot/chronos_extension_firefox/manifest.json').readAsString();
      await File('${chromeSrc.path}/manifest.json').writeAsString(origChromeStr, flush: true);
      await File('${ffSrc.path}/manifest.json').writeAsString(origFfStr, flush: true);

      final res = await ExtensionPackager.packageAll(
        projectRootOverride: tmpRoot.path,
        homeDirOverride: tmpHome.path,
        forceRebuild: true,
      );
      expect(res.success, isTrue, reason: res.message);
      expect(res.version, equals('1.3.0.6'));

      // Check Chrome packaged manifest
      final pkgChromeFile = File('${tmpHome.path}/.local/share/chronos/extension/manifest.json');
      expect(pkgChromeFile.existsSync(), isTrue);
      final pkgChrome = jsonDecode(await pkgChromeFile.readAsString()) as Map<String, dynamic>;
      final origChrome = jsonDecode(origChromeStr) as Map<String, dynamic>;
      expect(pkgChrome['version'], equals('1.3.0.6'));
      for (final key in origChrome.keys) {
        if (key == 'version' || key == 'background') continue;
        expect(pkgChrome[key], equals(origChrome[key]), reason: 'Chrome key $key changed');
      }

      // Check Firefox packaged manifest inside XPI
      expect(res.xpiPath, isNotNull);
      final unzip = await Process.run('unzip', ['-p', res.xpiPath!, 'manifest.json']);
      expect(unzip.exitCode, equals(0), reason: '${unzip.stderr}');
      final pkgFf = jsonDecode(unzip.stdout.toString()) as Map<String, dynamic>;
      final origFf = jsonDecode(origFfStr) as Map<String, dynamic>;
      expect(pkgFf['version'], equals('1.3.0.6'));
      for (final key in origFf.keys) {
        if (key == 'version') continue;
        expect(pkgFf[key], equals(origFf[key]), reason: 'Firefox key $key changed');
      }
    });

    test('release without pubspec: packageAll and prepareUnpackedExtensionSync keep bundle version 1.3.0.6 over 1.3.0', () async {
      final realRoot = ExtensionPackager.findProjectRoot();
      expect(realRoot, isNotNull);

      final tmpRoot = await Directory.systemTemp.createTemp('chronos_ext_rel_root_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_ext_rel_home_');
      final tmpKeyDir = await Directory.systemTemp.createTemp('chronos_ext_rel_key_');
      addTearDown(() async {
        ExtensionPackager.debugResetTestFixedKey();
        if (tmpRoot.existsSync()) await tmpRoot.delete(recursive: true);
        if (tmpHome.existsSync()) await tmpHome.delete(recursive: true);
        if (tmpKeyDir.existsSync()) await tmpKeyDir.delete(recursive: true);
      });

      final testPem = File('${tmpKeyDir.path}/test_fixed.pem');
      final gen = await Process.run('openssl', [
        'genpkey',
        '-algorithm',
        'RSA',
        '-pkeyopt',
        'rsa_keygen_bits:2048',
        '-out',
        testPem.path,
      ]);
      expect(gen.exitCode, equals(0), reason: '${gen.stderr}');
      ExtensionPackager.debugSetTestFixedKeyFromPem(testPem.path);

      final chromeSrc = Directory('${tmpRoot.path}/chronos_extension');
      final ffSrc = Directory('${tmpRoot.path}/chronos_extension_firefox');
      await chromeSrc.create(recursive: true);
      await ffSrc.create(recursive: true);

      final origChrome = jsonDecode(
        await File('$realRoot/chronos_extension/manifest.json').readAsString(),
      ) as Map<String, dynamic>;
      final origFf = jsonDecode(
        await File('$realRoot/chronos_extension_firefox/manifest.json').readAsString(),
      ) as Map<String, dynamic>;
      origChrome['version'] = '1.3.0.6';
      origFf['version'] = '1.3.0.6';
      await File('${chromeSrc.path}/manifest.json').writeAsString(jsonEncode(origChrome), flush: true);
      await File('${ffSrc.path}/manifest.json').writeAsString(jsonEncode(origFf), flush: true);
      final builtCrx = await ExtensionCrxCore.buildCrx3FromSourceDir(
        srcChromeDir: chromeSrc,
        pemPath: testPem.path,
        buildVersion: '1.3.0.6',
      );
      await File('${tmpRoot.path}/chronos_extension.crx').writeAsBytes(builtCrx.crxBytes, flush: true);

      final res = await ExtensionPackager.packageAll(
        projectRootOverride: tmpRoot.path,
        homeDirOverride: tmpHome.path,
        appVersionOverride: '1.3.0',
        forceRebuild: true,
      );
      expect(res.success, isTrue, reason: res.message);
      expect(res.version, equals('1.3.0.6'));

      final unpacked = ExtensionPackager.prepareUnpackedExtensionSync(
        projectRootOverride: tmpRoot.path,
        homeDirOverride: tmpHome.path,
        appVersionOverride: '1.3.0',
      );
      expect(unpacked.version, equals('1.3.0.6'));
    });
  });

  group('EXT-VER: extension_reports.json version mismatch detection', () {
    final edge = DetectedBrowser(
      id: 'microsoft-edge',
      name: 'Microsoft Edge',
      family: 'chromium',
      executable: '/usr/bin/microsoft-edge',
      configDir: '',
    );

    test('reported version != packaged version -> outdated state', () async {
      final tmpDir = await Directory.systemTemp.createTemp('chronos_ext_rep_');
      addTearDown(() async {
        if (tmpDir.existsSync()) await tmpDir.delete(recursive: true);
      });
      final reportsFile = File('${tmpDir.path}/extension_reports.json');
      await reportsFile.writeAsString(
        jsonEncode({
          'edge': {'ver': '1.1.0', 'ts': 1700000000000},
        }),
        flush: true,
      );

      final outdated = BrowserExtensionInstaller.findOutdatedReportedBrowsers(
        packagedVersionOverride: '1.3.0.6',
        reportsPathOverride: reportsFile.path,
        isAndroidOverride: false,
      );
      expect(outdated, hasLength(1));
      expect(outdated.first.browserKey, equals('edge'));
      expect(outdated.first.reportedVersion, equals('1.1.0'));
      expect(outdated.first.packagedVersion, equals('1.3.0.6'));

      final st = BrowserExtensionInstaller.describeBrowserStatus(
        edge,
        isWindowsOverride: false,
        expectedVersionOverride: '1.3.0.6',
        reportedVersionsOverride: const {'edge': '1.1.0'},
      );
      expect(st.installed, isFalse);
      expect(st.statusLabel.toLowerCase(), contains('desatualizada'));
      expect(st.pendingMessage, contains('Extensão desatualizada no Microsoft Edge'));
    });

    test('reported version == packaged version -> nothing outdated', () async {
      final tmpDir = await Directory.systemTemp.createTemp('chronos_ext_rep_eq_');
      addTearDown(() async {
        if (tmpDir.existsSync()) await tmpDir.delete(recursive: true);
      });
      final reportsFile = File('${tmpDir.path}/extension_reports.json');
      await reportsFile.writeAsString(
        jsonEncode({
          'edge': {'ver': '1.3.0.6', 'ts': 1700000000000},
        }),
        flush: true,
      );

      final outdated = BrowserExtensionInstaller.findOutdatedReportedBrowsers(
        packagedVersionOverride: '1.3.0.6',
        reportsPathOverride: reportsFile.path,
        isAndroidOverride: false,
      );
      expect(outdated, isEmpty);
    });

    test('missing extension_reports.json -> nothing outdated', () async {
      final tmpDir = await Directory.systemTemp.createTemp('chronos_ext_rep_missing_');
      addTearDown(() async {
        if (tmpDir.existsSync()) await tmpDir.delete(recursive: true);
      });
      final missingPath = '${tmpDir.path}/extension_reports.json';

      final outdated = BrowserExtensionInstaller.findOutdatedReportedBrowsers(
        packagedVersionOverride: '1.3.0.6',
        reportsPathOverride: missingPath,
        isAndroidOverride: false,
      );
      expect(outdated, isEmpty);
    });

    test('release without pubspec: findOutdatedReportedBrowsers is empty when reported ver equals packaged version', () async {
      final realRoot = ExtensionPackager.findProjectRoot();
      expect(realRoot, isNotNull);

      final tmpRoot = await Directory.systemTemp.createTemp('chronos_ext_rel_rep_root_');
      final tmpHome = await Directory.systemTemp.createTemp('chronos_ext_rel_rep_home_');
      final tmpKeyDir = await Directory.systemTemp.createTemp('chronos_ext_rel_rep_key_');
      addTearDown(() async {
        ExtensionPackager.debugResetTestFixedKey();
        if (tmpRoot.existsSync()) await tmpRoot.delete(recursive: true);
        if (tmpHome.existsSync()) await tmpHome.delete(recursive: true);
        if (tmpKeyDir.existsSync()) await tmpKeyDir.delete(recursive: true);
      });

      final testPem = File('${tmpKeyDir.path}/test_fixed.pem');
      final gen = await Process.run('openssl', [
        'genpkey',
        '-algorithm',
        'RSA',
        '-pkeyopt',
        'rsa_keygen_bits:2048',
        '-out',
        testPem.path,
      ]);
      expect(gen.exitCode, equals(0), reason: '${gen.stderr}');
      ExtensionPackager.debugSetTestFixedKeyFromPem(testPem.path);

      final chromeSrc = Directory('${tmpRoot.path}/chronos_extension');
      final ffSrc = Directory('${tmpRoot.path}/chronos_extension_firefox');
      await chromeSrc.create(recursive: true);
      await ffSrc.create(recursive: true);

      final origChrome = jsonDecode(
        await File('$realRoot/chronos_extension/manifest.json').readAsString(),
      ) as Map<String, dynamic>;
      final origFf = jsonDecode(
        await File('$realRoot/chronos_extension_firefox/manifest.json').readAsString(),
      ) as Map<String, dynamic>;
      origChrome['version'] = '1.3.0.6';
      origFf['version'] = '1.3.0.6';
      await File('${chromeSrc.path}/manifest.json').writeAsString(jsonEncode(origChrome), flush: true);
      await File('${ffSrc.path}/manifest.json').writeAsString(jsonEncode(origFf), flush: true);
      final builtCrx = await ExtensionCrxCore.buildCrx3FromSourceDir(
        srcChromeDir: chromeSrc,
        pemPath: testPem.path,
        buildVersion: '1.3.0.6',
      );
      await File('${tmpRoot.path}/chronos_extension.crx').writeAsBytes(builtCrx.crxBytes, flush: true);

      final res = await ExtensionPackager.packageAll(
        projectRootOverride: tmpRoot.path,
        homeDirOverride: tmpHome.path,
        appVersionOverride: '1.3.0',
        forceRebuild: true,
      );
      expect(res.success, isTrue, reason: res.message);

      final reportsDir = Directory('${tmpHome.path}/.local/share/chronos');
      await reportsDir.create(recursive: true);
      await File('${reportsDir.path}/extension_reports.json').writeAsString(
        jsonEncode({
          'edge': {'ver': res.version, 'ts': 1700000000000},
        }),
        flush: true,
      );

      final outdated = BrowserExtensionInstaller.findOutdatedReportedBrowsers(
        homeOverride: tmpHome.path,
        projectRootOverride: tmpRoot.path,
        guardConfPathOverride: '${tmpRoot.path}/nonexistent_guard.conf',
        isAndroidOverride: false,
      );
      expect(outdated, isEmpty);
    });

    test('getExpectedExtensionVersion uses guardConfPathOverride when present', () async {
      final tmpDir = await Directory.systemTemp.createTemp('chronos_ext_guard_conf_');
      addTearDown(() async {
        if (tmpDir.existsSync()) await tmpDir.delete(recursive: true);
      });

      final guardConf = File('${tmpDir.path}/guard.conf');
      await guardConf.writeAsString('VERSION="9.9.9"\n', flush: true);

      final ver = BrowserExtensionInstaller.getExpectedExtensionVersion(
        homeOverride: tmpDir.path,
        projectRootOverride: tmpDir.path,
        guardConfPathOverride: guardConf.path,
      );
      expect(ver, '9.9.9');
    });
  });
}
