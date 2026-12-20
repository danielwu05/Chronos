import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/platform/windows_logoff_countdown.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  setUp(() => appLocale.value = const Locale('pt'));
  test('WindowsPlatformServices exposes windows name and base dir resolution', () {
    final services = WindowsPlatformServices();
    expect(services.name, 'windows');
    expect(services.autostartFilePath(), isNull);

    final dirs = WindowsPlatformServices.resolveBaseDirs(
      envOverride: const {
        'USERPROFILE': r'C:\Users\Alice',
        'LOCALAPPDATA': r'C:\Users\Alice\AppData\Local',
        'APPDATA': r'C:\Users\Alice\AppData\Roaming',
        'ProgramFiles': r'C:\Program Files',
        'ProgramFiles(x86)': r'C:\Program Files (x86)',
      },
    );
    expect(dirs.home, r'C:\Users\Alice');
    expect(dirs.localAppData, r'C:\Users\Alice\AppData\Local');
    expect(dirs.appData, r'C:\Users\Alice\AppData\Roaming');
    expect(dirs.programFiles, r'C:\Program Files');
    expect(dirs.programFilesX86, r'C:\Program Files (x86)');

    final overridden = WindowsPlatformServices.resolveBaseDirs(
      homeOverride: r'C:\Users\Bob',
    );
    expect(overridden.localAppData, r'C:\Users\Bob\AppData\Local');
    expect(overridden.appData, r'C:\Users\Bob\AppData\Roaming');
  });

  test('joinPath preserves separators and normalizes trailing/leading slashes', () {
    expect(
      WindowsPlatformServices.joinPath(r'C:\Users\Alice\', r'\AppData\Local/Google'),
      r'C:\Users\Alice\AppData\Local\Google',
    );
    expect(
      WindowsPlatformServices.joinPath('/tmp/win_home/', r'AppData\Local\Google'),
      '/tmp/win_home/AppData/Local/Google',
    );
  });

  test('autostart command formatting, reg args, and query parsing', () {
    expect(
      WindowsPlatformServices.formatAutostartCommand(r'C:\Program Files\Chronos\chronos_app.exe'),
      r'"C:\Program Files\Chronos\chronos_app.exe" --background',
    );
    expect(
      WindowsPlatformServices.formatAutostartCommand(r'  "C:\Chronos\chronos_app.exe"  '),
      r'"C:\Chronos\chronos_app.exe" --background',
    );
    expect(WindowsPlatformServices.formatAutostartCommand('   '), '');

    expect(
      WindowsPlatformServices.buildRegAddArgs(r'C:\Chronos\chronos_app.exe'),
      [
        'add',
        r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run',
        '/v',
        'Chronos',
        '/t',
        'REG_SZ',
        '/d',
        r'"C:\Chronos\chronos_app.exe" --background',
        '/f',
      ],
    );
    expect(
      WindowsPlatformServices.buildRegDeleteArgs(),
      [
        'delete',
        r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run',
        '/v',
        'Chronos',
        '/f',
      ],
    );

    const regQueryPresent = '''
HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run
    Chronos    REG_SZ    "C:\\Chronos\\chronos_app.exe" --background
''';
    expect(WindowsPlatformServices.parseRegQueryAutostartEnabled(regQueryPresent), isTrue);
    expect(WindowsPlatformServices.parseRegQueryAutostartEnabled(''), isFalse);
    expect(
      WindowsPlatformServices.parseRegQueryAutostartEnabled('ERROR: The system was unable to find the specified registry key or value.'),
      isFalse,
    );
  });

  test('autostart lifecycle, notifications, DND, and URL/file opening delegate cleanly', () async {
    final calls = <(String, List<String>, Map<String, String>?)>[];
    var autostartPresent = false;
    var toastsEnabled = '0x1';

    final services = WindowsPlatformServices(
      processRunner: (exe, args, {environment}) async {
        calls.add((exe, args, environment));
        if (exe == 'reg.exe' && args.first == 'add') {
          autostartPresent = true;
          return ProcessResult(0, 0, '', '');
        }
        if (exe == 'reg.exe' && args.first == 'delete') {
          if (!autostartPresent) {
            return ProcessResult(0, 1, '', 'ERROR: The system was unable to find the specified registry key or value.');
          }
          autostartPresent = false;
          return ProcessResult(0, 0, '', '');
        }
        if (exe == 'reg.exe' && args.first == 'query') {
          if (args.contains(WindowsPlatformServices.runRegistryValueName)) {
            return autostartPresent
                ? ProcessResult(
                    0,
                    0,
                    '    Chronos    REG_SZ    "C:\\Chronos\\chronos_app.exe" --background\r\n',
                    '',
                  )
                : ProcessResult(0, 1, '', 'Not found');
          }
          if (args.contains(WindowsPlatformServices.toastsEnabledValueName)) {
            return ProcessResult(
              0,
              0,
              '    NOC_GLOBAL_SETTING_TOASTS_ENABLED    REG_DWORD    $toastsEnabled\r\n',
              '',
            );
          }
        }
        return ProcessResult(0, 0, '', '');
      },
    );

    expect(await services.isAutostartEnabled(), isFalse);
    expect(await services.enableAutostart(executablePath: ''), isFalse);
    expect(await services.enableAutostart(executablePath: r'C:\Chronos\chronos_app.exe'), isTrue);
    expect(await services.isAutostartEnabled(), isTrue);
    expect(await services.disableAutostart(), isTrue);
    expect(await services.isAutostartEnabled(), isFalse);
    // Idempotent delete when missing:
    expect(await services.disableAutostart(), isTrue);

    expect(await services.isDoNotDisturbOn(), isFalse);
    toastsEnabled = '0x0';
    expect(await services.isDoNotDisturbOn(), isTrue);

    expect(
      await services.sendNotification(
        title: 'Aviso',
        body: 'Tempo acabou',
        urgency: 'critical',
        expireTimeMs: 2000,
      ),
      isTrue,
    );
    final notifCall = calls.last;
    expect(notifCall.$1, 'powershell.exe');
    expect(notifCall.$3?['CHRONOS_NOTIF_AUMID'], WindowsPlatformServices.appAumid);
    expect(
      notifCall.$3?['CHRONOS_NOTIF_XML'],
      '<toast duration="long"><visual><binding template="ToastGeneric"><text>Aviso</text><text>Tempo acabou</text></binding></visual></toast>',
    );
    expect(notifCall.$3?['CHRONOS_NOTIF_TITLE'], 'Aviso');
    expect(notifCall.$3?['CHRONOS_NOTIF_BODY'], 'Tempo acabou');
    expect(notifCall.$2.last, contains('ToastNotificationManager'));
    expect(notifCall.$2.last, contains("BalloonTipIcon = 'Error'"));

    expect(
      WindowsPlatformServices.buildToastXml(
        title: 'A & <B>',
        body: "C's \"D\"\x00",
        urgency: 'low',
      ),
      '<toast duration="short"><visual><binding template="ToastGeneric"><text>A &amp; &lt;B&gt;</text><text>C&apos;s &quot;D&quot;</text></binding></visual><audio silent="true"/></toast>',
    );

    expect(await services.openUrl('   '), isFalse);
    expect(await services.openFile(''), isFalse);
    expect(await services.openUrl('https://example.com'), isTrue);
    expect(calls.last.$3?['CHRONOS_OPEN_TARGET'], 'https://example.com');
    expect(await services.openFile(r'C:\Users\Alice\report.csv'), isTrue);
    expect(calls.last.$3?['CHRONOS_OPEN_TARGET'], r'C:\Users\Alice\report.csv');
  });

  test('browser profile discovery and Firefox policies path on Windows layout', () async {
    final tmp = Directory.systemTemp.createTempSync('chronos_win_browsers_');
    try {
      final chromeUserData = Directory('${tmp.path}/AppData/Local/Google/Chrome/User Data');
      Directory('${chromeUserData.path}/Default').createSync(recursive: true);
      Directory('${chromeUserData.path}/Profile 1').createSync(recursive: true);
      Directory('${chromeUserData.path}/System Profile').createSync(recursive: true);

      final firefoxCfg = Directory('${tmp.path}/AppData/Roaming/Mozilla/Firefox');
      firefoxCfg.createSync(recursive: true);

      final services = WindowsPlatformServices();
      final detected = await services.detectInstalledBrowsers(
        homeOverride: tmp.path,
        skipBinaryCheckForTest: true,
      );

      expect(detected.map((b) => b.id), containsAll(['chrome', 'firefox']));
      final chrome = detected.firstWhere((b) => b.id == 'chrome');
      expect(chrome.family, 'chromium');
      expect(chrome.isConfigured, isTrue);

      final profiles = services.discoverChromiumProfileDirs(chrome.configDir);
      final profileNames = profiles.map((d) => d.uri.pathSegments.lastWhere((s) => s.isNotEmpty)).toList();
      expect(profileNames, unorderedEquals(['Default', 'Profile 1']));

      final firefox = detected.firstWhere((b) => b.id == 'firefox');
      expect(firefox.family, 'firefox');
      expect(
        services.policyPathForBrowser(firefox),
        endsWith(r'Mozilla Firefox\distribution\policies.json'),
      );
      expect(
        WindowsPlatformServices.firefoxDistributionPolicyPath(r'C:\Program Files\Mozilla Firefox\firefox.exe'),
        r'C:\Program Files\Mozilla Firefox\distribution\policies.json',
      );

      expect(
        services.defaultChromiumConfigDirs(homeOverride: r'C:\Users\Alice'),
        containsAll([
          r'C:\Users\Alice\AppData\Local\Google\Chrome\User Data',
          r'C:\Users\Alice\AppData\Local\Microsoft\Edge\User Data',
        ]),
      );
      expect(
        services.firefoxConfigDirsFor(firefox, homeOverride: r'C:\Users\Alice'),
        contains(r'C:\Users\Alice\AppData\Roaming\Mozilla\Firefox'),
      );
      expect(
        services.allFirefoxConfigDirs(homeOverride: r'C:\Users\Alice'),
        contains(r'C:\Users\Alice\AppData\Roaming\Mozilla\Firefox'),
      );
    } finally {
      tmp.deleteSync(recursive: true);
    }
  });

  test('W2 Firefox policies.json and chronos-guard pipe request builders', () {
    expect(
      WindowsPlatformServices.pathToFileUrl(r'C:\ProgramData\Chronos\chronos-123456abcdef.xpi'),
      'file:///C:/ProgramData/Chronos/chronos-123456abcdef.xpi',
    );

    final policyJson = WindowsPlatformServices.buildFirefoxPoliciesJson(
      xpiPath: r'C:\ProgramData\Chronos\chronos-123456abcdef.xpi',
      disablePrivateBrowsing: true,
      dohProviderUrl: 'https://family.cloudflare-dns.com/dns-query',
    );
    final decoded = jsonDecode(policyJson) as Map<String, dynamic>;
    final policies = decoded['policies'] as Map<String, dynamic>;
    final extSettings = policies['ExtensionSettings'] as Map<String, dynamic>;
    final addon = extSettings[WindowsPlatformServices.firefoxAddonId] as Map<String, dynamic>;
    expect(addon['installation_mode'], 'force_installed');
    expect(addon['install_url'], 'file:///C:/ProgramData/Chronos/chronos-123456abcdef.xpi');
    expect(addon['private_browsing'], isTrue);
    expect(policies['DisablePrivateBrowsing'], isTrue);
    expect((policies['DNSOverHTTPS'] as Map<String, dynamic>)['Locked'], isTrue);

    final hostsLine = WindowsPlatformServices.buildApplyHostsRequestLine(['youtube.com', 'x.com']);
    expect(hostsLine.endsWith('\n'), isTrue);
    expect(jsonDecode(hostsLine.trim()), {
      'cmd': 'apply_hosts',
      'domains': ['youtube.com', 'x.com'],
    });

    final killLine = WindowsPlatformServices.buildKillProcessRequestLine(4242);
    expect(jsonDecode(killLine.trim()), {'cmd': 'kill_process', 'pid': 4242});

    final statusLine = WindowsPlatformServices.buildStatusRequestLine();
    expect(jsonDecode(statusLine.trim()), {'cmd': 'status'});

    final ffLine = WindowsPlatformServices.buildApplyFirefoxPolicyRequestLine(
      installDirs: [r'C:\Program Files\Mozilla Firefox'],
      xpiPath: r'C:\ProgramData\Chronos\chronos-signed.xpi',
    );
    expect(jsonDecode(ffLine.trim()), {
      'cmd': 'apply_firefox_policy',
      'install_dirs': [r'C:\Program Files\Mozilla Firefox'],
      'xpi_path': r'C:\ProgramData\Chronos\chronos-signed.xpi',
      'block_private_browsing': true,
      'remove': false,
    });
  });

  test('W4b store extension constants, contract/update pipe builders, and pipe client', () async {
    expect(WindowsPlatformServices.contractLogoffDelaySeconds, 60);
    expect(
      WindowsPlatformServices.chromeForcelistRegistryKey,
      r'HKLM\SOFTWARE\Policies\Google\Chrome\ExtensionInstallForcelist',
    );
    expect(
      WindowsPlatformServices.edgeForcelistRegistryKey,
      r'HKLM\SOFTWARE\Policies\Microsoft\Edge\ExtensionInstallForcelist',
    );
    expect(WindowsPlatformServices.chromeStoreExtensionId, isNotEmpty);
    expect(WindowsPlatformServices.edgeStoreExtensionId, isNotEmpty);
    expect(
      WindowsPlatformServices.chromeStoreUpdateUrl,
      'https://clients2.google.com/service/update2/crx',
    );
    expect(
      WindowsPlatformServices.edgeStoreUpdateUrl,
      'https://edge.microsoft.com/extensionwebstorebase/v1/crx',
    );

    expect(
      jsonDecode(
        WindowsPlatformServices.buildContractApplyRequestLine(
          mode: 'SELF_CONTROL',
          untilUtc: 2000,
          user: 'alice',
        ).trim(),
      ),
      {
        'cmd': 'contract_apply',
        'user': 'alice',
        'mode': 'SELF_CONTROL',
        'until_utc': 2000,
      },
    );
    expect(
      jsonDecode(
        WindowsPlatformServices.buildContractApplyRequestLine(
          mode: 'PARENTAL',
          user: 'alice',
          guardianToken: 'parent-secret',
        ).trim(),
      ),
      {
        'cmd': 'contract_apply',
        'user': 'alice',
        'mode': 'PARENTAL',
        'guardian_token': 'parent-secret',
      },
    );
    expect(
      jsonDecode(
        WindowsPlatformServices.buildContractStatusRequestLine(user: 'alice').trim(),
      ),
      {'cmd': 'contract_status', 'user': 'alice'},
    );
    expect(
      jsonDecode(
        WindowsPlatformServices.buildContractReleaseRequestLine(
          authorization: 'expired',
          user: 'alice',
        ).trim(),
      ),
      {
        'cmd': 'contract_release',
        'user': 'alice',
        'authorization': 'expired',
      },
    );
    expect(
      jsonDecode(
        WindowsPlatformServices.buildApplyStoreExtensionsRequestLine(
          chrome: true,
          edge: true,
          remove: false,
        ).trim(),
      ),
      {
        'cmd': 'apply_store_extensions',
        'chrome': true,
        'edge': true,
        'remove': false,
      },
    );
    expect(
      jsonDecode(
        WindowsPlatformServices.buildRunUpdateRequestLine(
          installerPath: r'C:\Temp\Chronos-Setup-1.4.0.exe',
          manifestJson: '{"version":"1.4.0"}',
          signatureB64: 'SIG',
        ).trim(),
      ),
      {
        'cmd': 'run_update',
        'installer_path': r'C:\Temp\Chronos-Setup-1.4.0.exe',
        'manifest_json': '{"version":"1.4.0"}',
        'signature_b64': 'SIG',
      },
    );

    final sent = <(String, String)>[];
    final services = WindowsPlatformServices(
      pipeSender: (pipe, line) async {
        sent.add((pipe, line));
        final req = jsonDecode(line.trim()) as Map<String, dynamic>;
        switch (req['cmd']) {
          case 'contract_apply':
            return jsonEncode({
              'ok': true,
              'message': 'contrato aplicado',
              'pending_logoff_seconds': 60,
            });
          case 'contract_status':
            return jsonEncode({
              'ok': true,
              'status': {
                'running': true,
                'version': '0.1.0',
                'hosts_active': false,
                'hosts_domains_count': 0,
                'firefox_policies_applied': <String>[],
                'contract_active': true,
                'contract_mode': 'SELF_CONTROL',
                'contract_user': 'alice',
                'contract_until_utc': 2000,
                'contract_remaining_seconds': 500,
                'pending_logoff_seconds': 55,
                'chrome_store_policy_applied': true,
                'edge_store_policy_applied': true,
              },
            });
          case 'contract_release':
          case 'apply_store_extensions':
          case 'run_update':
            return jsonEncode({'ok': true, 'message': 'ok'});
          default:
            return jsonEncode({'ok': false, 'message': 'unknown'});
        }
      },
    );

    final applyRes = await services.applyAdminContract(
      mode: 'SELF_CONTROL',
      untilUtc: 2000,
      user: 'alice',
    );
    expect(applyRes.success, isTrue);
    expect(applyRes.pendingLogoffSeconds, 60);

    final st = await services.getAdminContractStatus(user: 'alice');
    expect(st.active, isTrue);
    expect(st.mode, 'SELF_CONTROL');
    expect(st.pendingLogoffSeconds, 55);
    expect(st.chromeStorePolicyApplied, isTrue);
    expect(st.edgeStorePolicyApplied, isTrue);

    expect((await services.releaseAdminContract(authorization: 'expired')).success, isTrue);
    expect((await services.applyStoreExtensions()).success, isTrue);
    expect(
      (await services.runSilentUpdateViaGuard(
        installerPath: r'C:\Temp\Chronos-Setup-1.4.0.exe',
        manifestJson: '{}',
        signatureB64: 'SIG',
      ))
          .success,
      isTrue,
    );
    expect(sent.every((e) => e.$1 == WindowsPlatformServices.guardPipeName), isTrue);
  });

  testWidgets('WindowsContractLogoffDialog displays visible 60s countdown and ticks down', (tester) async {
    var finished = false;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: WindowsContractLogoffDialog(
            initialSeconds: 60,
            onCountdownFinished: () => finished = true,
          ),
        ),
      ),
    );

    expect(find.text('Logoff forçado em 60s'), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    expect(find.text('Logoff forçado em 59s'), findsOneWidget);
    await tester.pump(const Duration(seconds: 59));
    expect(find.text('Logoff forçado em 0s'), findsOneWidget);
    expect(finished, isTrue);
  });

  test('W5 pipe client covers status, apply_hosts, apply_firefox_policy, and kill_process', () async {
    final sent = <Map<String, dynamic>>[];
    final services = WindowsPlatformServices(
      pipeSender: (pipe, line) async {
        expect(pipe, WindowsPlatformServices.guardPipeName);
        final req = jsonDecode(line.trim()) as Map<String, dynamic>;
        sent.add(req);
        switch (req['cmd']) {
          case 'status':
            return jsonEncode({
              'ok': true,
              'status': {
                'running': true,
                'version': '1.4.0',
                'hosts_active': true,
                'hosts_domains_count': 2,
                'firefox_policies_applied': [
                  r'C:\Program Files\Mozilla Firefox\distribution\policies.json',
                ],
                'anti_cheat_active': false,
                'contract_active': true,
                'contract_mode': 'PARENTAL',
                'contract_user': 'alice',
                'contract_remaining_seconds': 0,
                'pending_logoff_seconds': 45,
                'chrome_store_policy_applied': true,
                'edge_store_policy_applied': false,
              },
            });
          case 'apply_hosts':
            return jsonEncode({'ok': true, 'message': 'hosts applied (2 entries)'});
          case 'apply_firefox_policy':
            return jsonEncode({'ok': true, 'message': 'applied 1 Firefox policies.json file(s)'});
          case 'kill_process':
            return jsonEncode({'ok': true, 'message': 'terminated PID 4242'});
          default:
            return jsonEncode({'ok': false, 'message': 'unknown'});
        }
      },
    );

    final st = await services.getGuardStatus();
    expect(st.ok, isTrue);
    expect(st.running, isTrue);
    expect(st.version, '1.4.0');
    expect(st.hostsActive, isTrue);
    expect(st.hostsDomainsCount, 2);
    expect(st.firefoxPoliciesApplied, hasLength(1));
    expect(st.contractActive, isTrue);
    expect(st.contractMode, 'PARENTAL');
    expect(st.pendingLogoffSeconds, 45);
    expect(st.chromeStorePolicyApplied, isTrue);
    expect(st.edgeStorePolicyApplied, isFalse);

    final hostsRes = await services.applyHosts(['youtube.com', 'x.com']);
    expect(hostsRes.success, isTrue);

    final ffRes = await services.applyFirefoxPolicy(
      installDirs: [r'C:\Program Files\Mozilla Firefox'],
      xpiPath: r'C:\ProgramData\Chronos\chronos-signed.xpi',
      blockPrivateBrowsing: true,
      caCertPath: r'C:\ProgramData\Chronos\ca.crt',
      pacFileUrl: 'http://127.0.0.1:4546/proxy.pac',
    );
    expect(ffRes.success, isTrue);

    final killRes = await services.killProcessViaGuard(4242);
    expect(killRes.success, isTrue);

    expect(sent.map((e) => e['cmd']).toList(), [
      'status',
      'apply_hosts',
      'apply_firefox_policy',
      'kill_process',
    ]);
    expect(sent[2]['ca_cert_path'], r'C:\ProgramData\Chronos\ca.crt');
    expect(sent[2]['pac_file_url'], 'http://127.0.0.1:4546/proxy.pac');
  });

  testWidgets('WindowsContractLogoffDialog localizes into English when delegates are provided', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('en'),
        home: const Scaffold(
          body: WindowsContractLogoffDialog(initialSeconds: 60),
        ),
      ),
    );
    await tester.pump();
    expect(find.text('Administrator contract activated'), findsOneWidget);
    expect(find.text('Forced sign-out in 60s'), findsOneWidget);
  });

  test('W-10: ChronosGuardService.contractStatus short-circuits instantly in dev mode on Windows without pipe IPC', () async {
    final prevWin = ChronosGuardService.isWindowsOverride;
    addTearDown(() {
      ChronosProfile.isDevOverride = null;
      ChronosGuardService.isWindowsOverride = prevWin;
    });
    ChronosProfile.isDevOverride = true;
    ChronosGuardService.isWindowsOverride = true;

    final sw = Stopwatch()..start();
    final st = await ChronosGuardService.contractStatus();
    sw.stop();

    expect(st.active, isFalse);
    expect(st.expired, isFalse);
    expect(st.mode, '');
    expect(sw.elapsedMilliseconds, lessThan(250));
  });

  test('EXT-REMOVE-W1: planAumidRegistryWrites decides DisplayName+IconUri writes idempotently and preserves spaces/accents', () {
    const exeWithSpacesAndAccents = r'C:\Usuários\João Silva\Chronos App\chronos_app.exe';

    // 1. Key absent (reg query exitCode != 0) -> writes both DisplayName and IconUri
    final absentPlan = WindowsPlatformServices.planAumidRegistryWrites(
      regQueryStdout: 'ERROR: The system was unable to find the specified registry key or value.',
      regQueryExitCode: 1,
      expectedDisplayName: 'Chronos',
      expectedIconUri: exeWithSpacesAndAccents,
    );
    expect(absentPlan.writeDisplayName, isTrue);
    expect(absentPlan.writeIconUri, isTrue);
    expect(absentPlan.displayName, 'Chronos');
    expect(absentPlan.iconUri, exeWithSpacesAndAccents);

    // 2. Key present and both values match -> writes nothing
    const presentStdout = '''
HKEY_CURRENT_USER\\Software\\Classes\\AppUserModelId\\Chronos.Focus.App
    DisplayName    REG_SZ    Chronos
    IconUri    REG_EXPAND_SZ    $exeWithSpacesAndAccents
''';
    final samePlan = WindowsPlatformServices.planAumidRegistryWrites(
      regQueryStdout: presentStdout,
      regQueryExitCode: 0,
      expectedDisplayName: 'Chronos',
      expectedIconUri: exeWithSpacesAndAccents,
    );
    expect(samePlan.writeDisplayName, isFalse);
    expect(samePlan.writeIconUri, isFalse);
    expect(samePlan.needsWrite, isFalse);

    // 3. IconUri points to another exe -> rewrites only IconUri
    const otherExeStdout = '''
HKEY_CURRENT_USER\\Software\\Classes\\AppUserModelId\\Chronos.Focus.App
    DisplayName    REG_SZ    Chronos
    IconUri    REG_EXPAND_SZ    C:\\Old\\chronos_app.exe
''';
    final changedExePlan = WindowsPlatformServices.planAumidRegistryWrites(
      regQueryStdout: otherExeStdout,
      regQueryExitCode: 0,
      expectedDisplayName: 'Chronos',
      expectedIconUri: exeWithSpacesAndAccents,
    );
    expect(changedExePlan.writeDisplayName, isFalse);
    expect(changedExePlan.writeIconUri, isTrue);
    expect(changedExePlan.iconUri, exeWithSpacesAndAccents);
  });

  test('EXT-REMOVE-W1: AUMID and DisplayName follow release vs dev profile and toast uses profile AUMID', () async {
    expect(WindowsPlatformServices.aumidForProfile(isDevOverride: false), 'Chronos.Focus.App');
    expect(WindowsPlatformServices.displayNameForProfile(isDevOverride: false), 'Chronos');
    expect(WindowsPlatformServices.aumidForProfile(isDevOverride: true), 'Chronos.Focus.App.Dev');
    expect(WindowsPlatformServices.displayNameForProfile(isDevOverride: true), 'Chronos (DEV)');

    final calls = <(String, List<String>, Map<String, String>?)>[];
    final devServices = WindowsPlatformServices(
      isDevOverride: true,
      processRunner: (exe, args, {environment}) async {
        calls.add((exe, args, environment));
        if (exe == 'reg.exe' && args.first == 'query') {
          return ProcessResult(0, 1, '', 'Not found');
        }
        return ProcessResult(0, 0, '', '');
      },
    );

    final ok = await devServices.sendNotification(
      title: 'Teste Dev',
      body: 'Corpo',
    );
    expect(ok, isTrue);

    final addCalls = calls.where((c) => c.$1 == 'reg.exe' && c.$2.first == 'add').toList();
    expect(addCalls.length, 2);
    expect(addCalls[0].$2[1], r'HKCU\Software\Classes\AppUserModelId\Chronos.Focus.App.Dev');
    expect(addCalls[0].$2, containsAllInOrder(['/v', 'DisplayName', '/t', 'REG_SZ', '/d', 'Chronos (DEV)']));
    expect(addCalls[1].$2[1], r'HKCU\Software\Classes\AppUserModelId\Chronos.Focus.App.Dev');
    expect(addCalls[1].$2, containsAllInOrder(['/v', 'IconUri', '/t', 'REG_EXPAND_SZ']));

    final psCall = calls.lastWhere((c) => c.$1 == 'powershell.exe');
    expect(psCall.$3?['CHRONOS_NOTIF_AUMID'], 'Chronos.Focus.App.Dev');
  });

  test('EXT-REMOVE-W1: sendNotification falls back directly to NotifyIcon balloon when registry write throws', () async {
    final calls = <(String, List<String>, Map<String, String>?)>[];
    final services = WindowsPlatformServices(
      processRunner: (exe, args, {environment}) async {
        calls.add((exe, args, environment));
        if (exe == 'reg.exe') {
          throw const ProcessException('reg.exe', ['query'], 'Access denied', 5);
        }
        return ProcessResult(0, 0, '', '');
      },
    );

    final ok = await services.sendNotification(
      title: 'Extensão removida',
      body: 'Reinstale a extensão',
      urgency: 'critical',
    );
    expect(ok, isTrue);

    final psCall = calls.lastWhere((c) => c.$1 == 'powershell.exe');
    final script = psCall.$2.last;
    expect(script, isNot(contains('ToastNotificationManager')));
    expect(script, contains('NotifyIcon'));
    expect(script, contains('ShowBalloonTip'));
  });

  test('EXT-REMOVE-W1: ensureAumidOnWindows does not call registry on non-Windows', () async {
    var processCalled = false;
    final services = WindowsPlatformServices(
      processRunner: (exe, args, {environment}) async {
        processCalled = true;
        return ProcessResult(0, 0, '', '');
      },
    );

    final res = await WindowsPlatformServices.ensureAumidOnWindows(
      isWindowsOverride: false,
      servicesOverride: services,
      executablePath: r'C:\Chronos\chronos_app.exe',
    );
    expect(res, isFalse);
    expect(processCalled, isFalse);
  });

  test('EXT-REMOVE-W1: buildToastXml includes reinstall protocol action when actionLabel and browserFamily are provided', () {
    final xml = WindowsPlatformServices.buildToastXml(
      title: 'Extensão ausente',
      body: 'Clique para reinstalar',
      urgency: 'critical',
      actionLabel: 'Reinstalar',
      browserFamily: 'edge',
      isDevOverride: false,
    );
    expect(xml, contains('<actions><action content="Reinstalar" arguments="chronos-action:reinstall?browser=edge" activationType="protocol"/></actions>'));
  });

  test('EXT-REMOVE-W3 / W-EXT-UNPACKED R3: buildToastXml uses custom protocol scheme without http link', () {
    final devXml = WindowsPlatformServices.buildToastXml(
      title: 'Extensão ausente',
      body: 'Reinstale no Edge',
      urgency: 'critical',
      actionLabel: 'Reinstalar & <agora>',
      browserFamily: 'edge',
      isDevOverride: true,
    );
    expect(
      devXml,
      contains(
        '<actions><action content="Reinstalar &amp; &lt;agora&gt;" arguments="chronos-dev-action:reinstall?browser=edge" activationType="protocol"/></actions>',
      ),
    );
    expect(devXml, isNot(contains('activationType="foreground"')));
    expect(devXml, isNot(contains('http://')));

    final releaseXml = WindowsPlatformServices.buildToastXml(
      title: 'Extensão ausente',
      body: 'Reinstale no Chrome',
      urgency: 'critical',
      actionLabel: 'Reinstalar extensão',
      browserFamily: 'Google Chrome',
      isDevOverride: false,
    );
    expect(
      releaseXml,
      contains(
        '<actions><action content="Reinstalar extensão" arguments="chronos-action:reinstall?browser=chrome" activationType="protocol"/></actions>',
      ),
    );
  });

  test('EXT-REMOVE-W3: buildToastXml rejects invalid or missing browserFamily before XML serialization', () {
    for (final bad in [null, '', 'foo', 'edge;rm', 'edge"><bad/>']) {
      final xml = WindowsPlatformServices.buildToastXml(
        title: 'Extensão ausente',
        body: 'Corpo',
        urgency: 'critical',
        actionLabel: 'Reinstalar extensão',
        browserFamily: bad,
        isDevOverride: true,
      );
      expect(xml, isNot(contains('<action')), reason: 'Should reject $bad');
      if (bad != null && bad.isNotEmpty) {
        expect(xml, isNot(contains(bad)), reason: 'Should not leak $bad into XML');
      }
    }
  });

  test('EXT-REMOVE-W3 / W-EXT-UNPACKED R3: sendNotification uses custom protocol action, avoids http/Wait-Event/BalloonTipClicked', () async {
    final calls = <(String, List<String>, Map<String, String>?)>[];
    final services = WindowsPlatformServices(
      isDevOverride: true,
      processRunner: (exe, args, {environment}) async {
        calls.add((exe, args, environment));
        if (exe == 'reg.exe' && args.isNotEmpty && args.first == 'query') {
          return ProcessResult(0, 1, '', 'Not found');
        }
        return ProcessResult(0, 0, '', '');
      },
    );

    final ok = await services.sendNotification(
      title: 'Extensão ausente',
      body: 'Extensão do Chronos ausente no Microsoft Edge.',
      urgency: 'critical',
      tag: 'ext-missing:edge',
      actionLabel: 'Reinstalar extensão',
      onAction: () {},
    );
    expect(ok, isTrue);

    final psCall = calls.lastWhere((c) => c.$1 == 'powershell.exe');
    final script = psCall.$2.last;
    final env = psCall.$3 ?? const {};
    expect(
      env['CHRONOS_NOTIF_XML'],
      contains('arguments="chronos-dev-action:reinstall?browser=edge" activationType="protocol"'),
    );
    expect(env['CHRONOS_NOTIF_XML'], isNot(contains('http://')));
    expect(env.containsKey('CHRONOS_NOTIF_REINSTALL_URL'), isFalse);
    expect(script, isNot(contains('Wait-Event')));
    expect(script, isNot(contains('BalloonTipClicked')));
    expect(script, isNot(contains('Start-Process')));
  });

  test('CONTRACT-USER T6: applyAdminContract, getAdminContractStatus, and releaseAdminContract send session USERNAME', () async {
    final sentPayloads = <Map<String, dynamic>>[];
    final services = WindowsPlatformServices(
      envOverride: const {'USERNAME': 'daniel'},
      pipeSender: (pipe, line) async {
        final decoded = jsonDecode(line.trim()) as Map<String, dynamic>;
        sentPayloads.add(decoded);
        switch (decoded['cmd']) {
          case 'contract_apply':
            return jsonEncode({
              'ok': true,
              'message': 'applied',
              'pending_logoff_seconds': 60,
            });
          case 'contract_status':
            return jsonEncode({
              'ok': true,
              'status': {
                'contract_active': true,
                'contract_mode': 'SELF_CONTROL',
                'contract_user': 'daniel',
                'contract_until_utc': 2000,
                'contract_remaining_seconds': 1000,
                'pending_logoff_seconds': 60,
              },
            });
          case 'contract_release':
            return jsonEncode({'ok': true, 'message': 'released'});
          default:
            return jsonEncode({'ok': false, 'message': 'unexpected'});
        }
      },
    );

    final applyRes = await services.applyAdminContract(
      mode: 'SELF_CONTROL',
      untilUtc: 2000,
    );
    expect(applyRes.success, isTrue);

    final stRes = await services.getAdminContractStatus();
    expect(stRes.active, isTrue);
    expect(stRes.user, 'daniel');

    final relRes = await services.releaseAdminContract(authorization: 'anti-cheat');
    expect(relRes.success, isTrue);

    expect(sentPayloads.length, 3);
    expect(sentPayloads[0]['cmd'], 'contract_apply');
    expect(sentPayloads[0]['user'], 'daniel');
    expect(sentPayloads[1]['cmd'], 'contract_status');
    expect(sentPayloads[1]['user'], 'daniel');
    expect(sentPayloads[2]['cmd'], 'contract_release');
    expect(sentPayloads[2]['user'], 'daniel');
  });
}
