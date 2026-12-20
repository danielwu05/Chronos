import 'dart:async';
import 'dart:convert';
import 'dart:io';

import '../services/app_profile.dart';
import '../services/browser_extension_guard.dart';
import '../src/rust/api/simple.dart';
import 'platform_services.dart';

typedef WinProcessRunner = Future<ProcessResult> Function(
  String executable,
  List<String> arguments, {
  Map<String, String>? environment,
});

typedef WinPipeSender = Future<String> Function(String pipeName, String requestLine);

enum _BaseKind { localAppData, appData }

class _WinBrowserSpec {
  final String id;
  final String name;
  final String family;
  final List<String> relProgramPaths;
  final List<String> relLocalExePaths;
  final _BaseKind configBase;
  final List<String> relConfigDirs;
  final String? defaultPolicyPath;

  const _WinBrowserSpec({
    required this.id,
    required this.name,
    required this.family,
    required this.relProgramPaths,
    this.relLocalExePaths = const [],
    required this.configBase,
    required this.relConfigDirs,
    this.defaultPolicyPath,
  });
}

/// Resolved Windows base folders used for browser discovery.
class WinBaseDirs {
  final String home;
  final String localAppData;
  final String appData;
  final String programFiles;
  final String programFilesX86;

  const WinBaseDirs({
    required this.home,
    required this.localAppData,
    required this.appData,
    required this.programFiles,
    required this.programFilesX86,
  });
}

/// Decision of which `HKCU\Software\Classes\AppUserModelId\<AUMID>` values
/// need to be written so WinRT toast notifications work without an installer.
class AumidRegistryWritePlan {
  final bool writeDisplayName;
  final bool writeIconUri;
  final String displayName;
  final String iconUri;

  const AumidRegistryWritePlan({
    required this.writeDisplayName,
    required this.writeIconUri,
    required this.displayName,
    required this.iconUri,
  });

  bool get needsWrite => writeDisplayName || writeIconUri;
}

/// Decision of which `HKCU\Software\Classes\<scheme>` and `shell\open\command`
/// registry values must be written for the custom toast action URI scheme.
class ActionProtocolRegistryWritePlan {
  final bool writeDescription;
  final bool writeUrlProtocol;
  final bool writeCommand;
  final String description;
  final String command;

  const ActionProtocolRegistryWritePlan({
    required this.writeDescription,
    required this.writeUrlProtocol,
    required this.writeCommand,
    required this.description,
    required this.command,
  });

  bool get needsWrite => writeDescription || writeUrlProtocol || writeCommand;
}

/// Windows implementation of [PlatformServices] (WinRT `ToastNotificationManager` with
/// AUMID and `NotifyIcon` balloon fallback, DND registry check, `Start-Process` URL/file
/// opening, Windows browser profile/policy discovery, and `HKCU\...\Run` autostart).
class WindowsPlatformServices extends PlatformServices {
  static const String appAumid = 'Chronos.Focus.App';
  static const String devAppAumid = 'Chronos.Focus.App.Dev';
  static const String appDisplayName = 'Chronos';
  static const String devAppDisplayName = 'Chronos (DEV)';
  static const String actionScheme = 'chronos-action';
  static const String devActionScheme = 'chronos-dev-action';
  static const String actionProtocolDescription = 'URL:Chronos Action Protocol';
  static const String devActionProtocolDescription =
      'URL:Chronos Action (DEV) Protocol';
  static const String runRegistryKey =
      r'HKCU\Software\Microsoft\Windows\CurrentVersion\Run';
  static const String runRegistryValueName = 'Chronos';
  static const String notificationsRegKey =
      r'HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings';
  static const String toastsEnabledValueName = 'NOC_GLOBAL_SETTING_TOASTS_ENABLED';
  static const String guardPipeName = r'\\.\pipe\chronos-guard';
  static const String firefoxAddonId = 'chronos-focus@chronos.local';
  static const String hostsBeginMarker = '# >>> CHRONOS GUARD HOSTS BEGIN >>>';
  static const String hostsEndMarker = '# <<< CHRONOS GUARD HOSTS END <<<';
  static const int contractLogoffDelaySeconds = 60;

  /// Placeholder store IDs until publication on Chrome Web Store / Microsoft Edge Add-ons.
  static const String chromeStoreExtensionId = 'jmbcpjljbgjabggbblfajojeahficjgi';
  static const String chromeStoreUpdateUrl =
      'https://clients2.google.com/service/update2/crx';
  static const String chromeForcelistRegistryKey =
      r'HKLM\SOFTWARE\Policies\Google\Chrome\ExtensionInstallForcelist';

  static const String edgeStoreExtensionId = 'jmbcpjljbgjabggbblfajojeahficjgi';
  static const String edgeStoreUpdateUrl =
      'https://edge.microsoft.com/extensionwebstorebase/v1/crx';
  static const String edgeForcelistRegistryKey =
      r'HKLM\SOFTWARE\Policies\Microsoft\Edge\ExtensionInstallForcelist';

  final WinProcessRunner _runProcess;
  final bool _hasCustomProcessRunner;
  final WinPipeSender? pipeSender;
  final Map<String, String>? envOverride;
  final bool? isDevOverride;
  bool _aumidEnsured = false;
  bool _actionProtocolEnsured = false;

  WindowsPlatformServices({
    WinProcessRunner? processRunner,
    this.pipeSender,
    this.envOverride,
    this.isDevOverride,
  }) : _runProcess = processRunner ?? _defaultProcessRunner,
       _hasCustomProcessRunner = processRunner != null;

  Future<String> _sendPipe(String pipeName, String requestLine) async {
    final override = pipeSender;
    if (override != null) {
      return override(pipeName, requestLine);
    }
    if (!_hasCustomProcessRunner && Platform.isWindows) {
      final res = await windowsGuardPipeRequest(
        pipeName: pipeName,
        requestLine: requestLine,
      );
      if (!res.ok) {
        throw ProcessException(
          pipeName,
          const ['named-pipe'],
          res.error,
          1,
        );
      }
      return res.response.trim();
    }
    final shortName = pipeName.replaceFirst(RegExp(r'^\\\\\.\\pipe\\'), '');
    const script = r'''
$pipe = [System.IO.Pipes.NamedPipeClientStream]::new('.', $env:CHRONOS_PIPE_NAME, [System.IO.Pipes.PipeDirection]::InOut)
try {
  $pipe.Connect(3000)
  $writer = [System.IO.StreamWriter]::new($pipe, [System.Text.UTF8Encoding]::new($false), 4096, $true)
  $writer.AutoFlush = $true
  $writer.Write($env:CHRONOS_PIPE_REQ)
  $reader = [System.IO.StreamReader]::new($pipe, [System.Text.Encoding]::UTF8, $false, 4096, $true)
  $resp = $reader.ReadLine()
  if ($null -eq $resp) { throw "empty response from chronos-guard pipe" }
  Write-Output $resp
} finally {
  $pipe.Dispose()
}''';
    final r = await _runProcess(
      'powershell.exe',
      ['-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-Command', script],
      environment: {
        'CHRONOS_PIPE_NAME': shortName,
        'CHRONOS_PIPE_REQ': requestLine,
      },
    ).timeout(const Duration(seconds: 6));
    if (r.exitCode != 0) {
      throw ProcessException(
        'powershell.exe',
        const ['-Command', 'NamedPipeClientStream'],
        r.stderr.toString().trim(),
        r.exitCode,
      );
    }
    return r.stdout.toString().trim();
  }

  static Future<ProcessResult> _defaultProcessRunner(
    String executable,
    List<String> arguments, {
    Map<String, String>? environment,
  }) {
    return Process.run(executable, arguments, environment: environment);
  }

  static const List<_WinBrowserSpec> _browserSpecs = [
    _WinBrowserSpec(
      id: 'chrome',
      name: 'Google Chrome',
      family: 'chromium',
      relProgramPaths: [r'Google\Chrome\Application\chrome.exe'],
      relLocalExePaths: [r'Google\Chrome\Application\chrome.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'Google\Chrome\User Data'],
    ),
    _WinBrowserSpec(
      id: 'chrome-beta',
      name: 'Google Chrome Beta',
      family: 'chromium',
      relProgramPaths: [r'Google\Chrome Beta\Application\chrome.exe'],
      relLocalExePaths: [r'Google\Chrome Beta\Application\chrome.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'Google\Chrome Beta\User Data'],
    ),
    _WinBrowserSpec(
      id: 'chromium',
      name: 'Chromium',
      family: 'chromium',
      relProgramPaths: [r'Chromium\Application\chrome.exe'],
      relLocalExePaths: [r'Chromium\Application\chrome.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'Chromium\User Data'],
    ),
    _WinBrowserSpec(
      id: 'brave',
      name: 'Brave Browser',
      family: 'chromium',
      relProgramPaths: [r'BraveSoftware\Brave-Browser\Application\brave.exe'],
      relLocalExePaths: [r'BraveSoftware\Brave-Browser\Application\brave.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'BraveSoftware\Brave-Browser\User Data'],
    ),
    _WinBrowserSpec(
      id: 'edge',
      name: 'Microsoft Edge',
      family: 'chromium',
      relProgramPaths: [r'Microsoft\Edge\Application\msedge.exe'],
      relLocalExePaths: [r'Microsoft\Edge\Application\msedge.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'Microsoft\Edge\User Data'],
    ),
    _WinBrowserSpec(
      id: 'vivaldi',
      name: 'Vivaldi',
      family: 'chromium',
      relProgramPaths: [r'Vivaldi\Application\vivaldi.exe'],
      relLocalExePaths: [r'Vivaldi\Application\vivaldi.exe'],
      configBase: _BaseKind.localAppData,
      relConfigDirs: [r'Vivaldi\User Data'],
    ),
    _WinBrowserSpec(
      id: 'opera',
      name: 'Opera',
      family: 'chromium',
      relProgramPaths: [r'Opera\launcher.exe'],
      relLocalExePaths: [r'Programs\Opera\opera.exe', r'Programs\Opera\launcher.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: [r'Opera Software\Opera Stable'],
    ),
    _WinBrowserSpec(
      id: 'firefox',
      name: 'Firefox',
      family: 'firefox',
      relProgramPaths: [r'Mozilla Firefox\firefox.exe'],
      relLocalExePaths: [r'Mozilla Firefox\firefox.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: [r'Mozilla\Firefox'],
      defaultPolicyPath: r'C:\Program Files\Mozilla Firefox\distribution\policies.json',
    ),
    _WinBrowserSpec(
      id: 'librewolf',
      name: 'LibreWolf',
      family: 'firefox',
      relProgramPaths: [r'LibreWolf\librewolf.exe'],
      relLocalExePaths: [r'LibreWolf\librewolf.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: ['librewolf', 'LibreWolf'],
      defaultPolicyPath: r'C:\Program Files\LibreWolf\distribution\policies.json',
    ),
    _WinBrowserSpec(
      id: 'zen',
      name: 'Zen Browser',
      family: 'firefox',
      relProgramPaths: [r'Zen Browser\zen.exe'],
      relLocalExePaths: [r'Zen Browser\zen.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: ['zen'],
      defaultPolicyPath: r'C:\Program Files\Zen Browser\distribution\policies.json',
    ),
    _WinBrowserSpec(
      id: 'floorp',
      name: 'Floorp',
      family: 'firefox',
      relProgramPaths: [r'Ablaze Floorp\floorp.exe'],
      relLocalExePaths: [r'Ablaze Floorp\floorp.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: ['Floorp'],
      defaultPolicyPath: r'C:\Program Files\Ablaze Floorp\distribution\policies.json',
    ),
    _WinBrowserSpec(
      id: 'waterfox',
      name: 'Waterfox',
      family: 'firefox',
      relProgramPaths: [r'Waterfox\waterfox.exe'],
      relLocalExePaths: [r'Waterfox\waterfox.exe'],
      configBase: _BaseKind.appData,
      relConfigDirs: ['Waterfox'],
      defaultPolicyPath: r'C:\Program Files\Waterfox\distribution\policies.json',
    ),
  ];

  @override
  String get name => 'windows';

  /// Joins [base] and [relative], preserving `/` for Unix test temp dirs and `\`
  /// for Windows drive/UNC paths.
  static String joinPath(String base, String relative) {
    final sep = base.startsWith('/') ? '/' : r'\';
    final cleanBase = base.replaceAll(RegExp(r'[\\/]+$'), '');
    final cleanRel = relative
        .replaceAll(RegExp(r'^[\\/]+'), '')
        .replaceAll(sep == '/' ? r'\' : '/', sep);
    if (cleanBase.isEmpty) return cleanRel;
    if (cleanRel.isEmpty) return cleanBase;
    return '$cleanBase$sep$cleanRel';
  }

  /// Resolves Windows user/system directories cleanly from environment or test overrides.
  static WinBaseDirs resolveBaseDirs({
    String? homeOverride,
    String? localAppDataOverride,
    String? appDataOverride,
    String? programFilesOverride,
    String? programFilesX86Override,
    Map<String, String>? envOverride,
  }) {
    final env = envOverride ?? Platform.environment;
    final home = homeOverride ??
        env['USERPROFILE'] ??
        env['HOME'] ??
        r'C:\Users\Default';
    final localAppData = localAppDataOverride ??
        (homeOverride == null ? env['LOCALAPPDATA'] : null) ??
        joinPath(home, r'AppData\Local');
    final appData = appDataOverride ??
        (homeOverride == null ? env['APPDATA'] : null) ??
        joinPath(home, r'AppData\Roaming');
    final programFiles = programFilesOverride ??
        env['ProgramFiles'] ??
        env['PROGRAMFILES'] ??
        r'C:\Program Files';
    final programFilesX86 = programFilesX86Override ??
        env['ProgramFiles(x86)'] ??
        env['PROGRAMFILES(X86)'] ??
        r'C:\Program Files (x86)';

    return WinBaseDirs(
      home: home,
      localAppData: localAppData,
      appData: appData,
      programFiles: programFiles,
      programFilesX86: programFilesX86,
    );
  }

  /// Builds the `HKCU\...\Run` command line with quoted executable path and `--background`.
  static String formatAutostartCommand(String executablePath) {
    var clean = executablePath.trim();
    if (clean.length >= 2 && clean.startsWith('"') && clean.endsWith('"')) {
      clean = clean.substring(1, clean.length - 1).trim();
    }
    if (clean.isEmpty) return '';
    return '"$clean" --background';
  }

  static List<String> buildRegAddArgs(String executablePath) => [
        'add',
        runRegistryKey,
        '/v',
        runRegistryValueName,
        '/t',
        'REG_SZ',
        '/d',
        formatAutostartCommand(executablePath),
        '/f',
      ];

  static List<String> buildRegDeleteArgs() => [
        'delete',
        runRegistryKey,
        '/v',
        runRegistryValueName,
        '/f',
      ];

  static List<String> buildRegQueryArgs() => [
        'query',
        runRegistryKey,
        '/v',
        runRegistryValueName,
      ];

  static bool parseRegQueryAutostartEnabled(String stdout) {
    final line = stdout.split(RegExp(r'\r?\n')).firstWhere(
          (l) => l.contains(runRegistryValueName) && l.contains('REG_SZ'),
          orElse: () => '',
        );
    if (line.isEmpty) return false;
    final idx = line.indexOf('REG_SZ');
    if (idx < 0) return false;
    final val = line.substring(idx + 6).trim();
    return val.isNotEmpty;
  }

  static bool parseDndRegQuery(String stdout) {
    for (final line in stdout.split(RegExp(r'\r?\n'))) {
      if (!line.contains(toastsEnabledValueName)) continue;
      final parts = line.trim().split(RegExp(r'\s+'));
      if (parts.isEmpty) continue;
      final val = parts.last.toLowerCase();
      if (val == '0x0' || val == '0') return true;
    }
    return false;
  }

  static String? firefoxDistributionPolicyPath(String executablePath) {
    final trimmed = executablePath.trim();
    if (trimmed.isEmpty) return null;
    final sep = trimmed.contains(r'\') ? r'\' : '/';
    final lastSep = trimmed.lastIndexOf(RegExp(r'[\\/]'));
    if (lastSep <= 0) return null;
    final dir = trimmed.substring(0, lastSep);
    return '$dir${sep}distribution${sep}policies.json';
  }

  /// Converts a Windows (`C:\ProgramData\Chronos\chronos.xpi`) or Unix path into a
  /// `file:///` URI for Firefox Enterprise `policies.json`.
  static String pathToFileUrl(String path) {
    final trimmed = path.trim();
    if (trimmed.startsWith('file://') ||
        trimmed.startsWith('http://') ||
        trimmed.startsWith('https://')) {
      return trimmed;
    }
    final normalized = trimmed.replaceAll(r'\', '/').replaceFirst(RegExp('^/+'), '');
    return 'file:///$normalized';
  }

  /// Builds the JSON payload for `<Firefox Install Dir>\distribution\policies.json`
  /// pointing to the Mozilla-signed XPI.
  static String buildFirefoxPoliciesJson({
    required String xpiPath,
    bool disablePrivateBrowsing = true,
    String? dohProviderUrl,
    String addonId = firefoxAddonId,
  }) {
    final policies = <String, dynamic>{};
    if (xpiPath.trim().isNotEmpty) {
      policies['ExtensionSettings'] = {
        addonId: {
          'installation_mode': 'force_installed',
          'install_url': pathToFileUrl(xpiPath),
          'private_browsing': true,
        },
      };
    }
    if (disablePrivateBrowsing) {
      policies['DisablePrivateBrowsing'] = true;
    }
    if (dohProviderUrl != null && dohProviderUrl.trim().isNotEmpty) {
      policies['DNSOverHTTPS'] = {
        'Enabled': true,
        'ProviderURL': dohProviderUrl.trim(),
        'Fallback': false,
        'Locked': true,
      };
    }
    const encoder = JsonEncoder.withIndent('  ');
    return '${encoder.convert({'policies': policies})}\n';
  }

  /// Builds a single-line JSON IPC request for `\\.\pipe\chronos-guard`.
  static String buildGuardRequestLine(Map<String, dynamic> request) {
    return '${jsonEncode(request)}\n';
  }

  static String buildApplyHostsRequestLine(List<String> domains) =>
      buildGuardRequestLine({'cmd': 'apply_hosts', 'domains': domains});

  static String buildKillProcessRequestLine(int pid) =>
      buildGuardRequestLine({'cmd': 'kill_process', 'pid': pid});

  static String buildStatusRequestLine() =>
      buildGuardRequestLine({'cmd': 'status'});

  static String buildApplyFirefoxPolicyRequestLine({
    List<String> installDirs = const [],
    String? xpiPath,
    bool blockPrivateBrowsing = true,
    String? dohProviderUrl,
    String? caCertPath,
    String? pacFileUrl,
    bool remove = false,
  }) =>
      buildGuardRequestLine({
        'cmd': 'apply_firefox_policy',
        'install_dirs': installDirs,
        'xpi_path': ?xpiPath,
        'block_private_browsing': blockPrivateBrowsing,
        'doh_provider_url': ?dohProviderUrl,
        'ca_cert_path': ?caCertPath,
        'pac_file_url': ?pacFileUrl,
        'remove': remove,
      });

  static String buildContractApplyRequestLine({
    required String mode,
    int? untilUtc,
    String? user,
    String? guardianToken,
  }) =>
      buildGuardRequestLine({
        'cmd': 'contract_apply',
        'user': ?user,
        'mode': mode,
        'until_utc': ?untilUtc,
        'guardian_token': ?guardianToken,
      });

  static String buildContractStatusRequestLine({String? user}) =>
      buildGuardRequestLine({
        'cmd': 'contract_status',
        'user': ?user,
      });

  static String buildContractReleaseRequestLine({
    required String authorization,
    String? user,
  }) =>
      buildGuardRequestLine({
        'cmd': 'contract_release',
        'user': ?user,
        'authorization': authorization,
      });

  static String buildApplyStoreExtensionsRequestLine({
    bool chrome = true,
    bool edge = true,
    bool remove = false,
  }) =>
      buildGuardRequestLine({
        'cmd': 'apply_store_extensions',
        'chrome': chrome,
        'edge': edge,
        'remove': remove,
      });

  static String buildRunUpdateRequestLine({
    required String installerPath,
    required String manifestJson,
    required String signatureB64,
  }) =>
      buildGuardRequestLine({
        'cmd': 'run_update',
        'installer_path': installerPath,
        'manifest_json': manifestJson,
        'signature_b64': signatureB64,
      });

  Future<Map<String, dynamic>> sendGuardRequest(
    Map<String, dynamic> request, {
    String pipeName = guardPipeName,
  }) async {
    final raw = await _sendPipe(pipeName, buildGuardRequestLine(request));
    final decoded = jsonDecode(raw.trim());
    if (decoded is Map<String, dynamic>) {
      return decoded;
    }
    throw const FormatException('Resposta inválida do serviço chronos-guard');
  }

  Future<({
    bool ok,
    bool running,
    String version,
    bool hostsActive,
    int hostsDomainsCount,
    List<String> firefoxPoliciesApplied,
    String? ownerSid,
    bool antiCheatActive,
    String? antiCheatMode,
    bool contractActive,
    String? contractMode,
    String? contractUser,
    int? contractUntilUtc,
    int contractRemainingSeconds,
    int? pendingLogoffSeconds,
    bool chromeStorePolicyApplied,
    bool edgeStorePolicyApplied,
  })> getGuardStatus() async {
    const empty = (
      ok: false,
      running: false,
      version: '',
      hostsActive: false,
      hostsDomainsCount: 0,
      firefoxPoliciesApplied: <String>[],
      ownerSid: null,
      antiCheatActive: false,
      antiCheatMode: null,
      contractActive: false,
      contractMode: null,
      contractUser: null,
      contractUntilUtc: null,
      contractRemainingSeconds: 0,
      pendingLogoffSeconds: null,
      chromeStorePolicyApplied: false,
      edgeStorePolicyApplied: false,
    );
    try {
      final resp = await sendGuardRequest({'cmd': 'status'});
      if (resp['ok'] != true) return empty;
      final st = resp['status'];
      if (st is! Map<String, dynamic>) return empty;
      final ffRaw = st['firefox_policies_applied'];
      final ffList = ffRaw is List
          ? ffRaw.map((e) => e.toString()).where((e) => e.isNotEmpty).toList()
          : const <String>[];
      return (
        ok: true,
        running: st['running'] == true,
        version: st['version']?.toString() ?? '',
        hostsActive: st['hosts_active'] == true,
        hostsDomainsCount: (st['hosts_domains_count'] as num?)?.toInt() ?? 0,
        firefoxPoliciesApplied: ffList,
        ownerSid: st['owner_sid']?.toString(),
        antiCheatActive: st['anti_cheat_active'] == true,
        antiCheatMode: st['anti_cheat_mode']?.toString(),
        contractActive: st['contract_active'] == true,
        contractMode: st['contract_mode']?.toString(),
        contractUser: st['contract_user']?.toString(),
        contractUntilUtc: (st['contract_until_utc'] as num?)?.toInt(),
        contractRemainingSeconds:
            (st['contract_remaining_seconds'] as num?)?.toInt() ?? 0,
        pendingLogoffSeconds: (st['pending_logoff_seconds'] as num?)?.toInt(),
        chromeStorePolicyApplied: st['chrome_store_policy_applied'] == true,
        edgeStorePolicyApplied: st['edge_store_policy_applied'] == true,
      );
    } catch (_) {
      return empty;
    }
  }

  Future<({bool success, String message})> applyHosts(List<String> domains) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'apply_hosts',
        'domains': domains,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Hosts atualizado.' : 'Falha ao atualizar hosts.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> applyFirefoxPolicy({
    List<String> installDirs = const [],
    String? xpiPath,
    bool blockPrivateBrowsing = true,
    String? dohProviderUrl,
    String? caCertPath,
    String? pacFileUrl,
    bool remove = false,
  }) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'apply_firefox_policy',
        'install_dirs': installDirs,
        'xpi_path': ?xpiPath,
        'block_private_browsing': blockPrivateBrowsing,
        'doh_provider_url': ?dohProviderUrl,
        'ca_cert_path': ?caCertPath,
        'pac_file_url': ?pacFileUrl,
        'remove': remove,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok
              ? 'Política do Firefox aplicada.'
              : 'Falha ao aplicar política do Firefox.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> killProcessViaGuard(int pid) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'kill_process',
        'pid': pid,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Processo encerrado.' : 'Falha ao encerrar processo.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  String? _resolveContractUser(String? user) {
    if (user != null) return user;
    final env = envOverride ?? Platform.environment;
    final sessionUser = (env['USERNAME'] ?? '').trim();
    return sessionUser.isEmpty ? null : sessionUser;
  }

  Future<({bool success, String message, int? pendingLogoffSeconds})> applyAdminContract({
    required String mode,
    int? untilUtc,
    String? user,
    String? guardianToken,
  }) async {
    try {
      final effectiveUser = _resolveContractUser(user);
      final resp = await sendGuardRequest({
        'cmd': 'contract_apply',
        'user': ?effectiveUser,
        'mode': mode,
        'until_utc': ?untilUtc,
        'guardian_token': ?guardianToken,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Contrato aplicado.' : 'Falha ao aplicar contrato.');
      final pending = (resp['pending_logoff_seconds'] as num?)?.toInt();
      return (success: ok, message: msg, pendingLogoffSeconds: pending);
    } catch (e) {
      return (success: false, message: '$e', pendingLogoffSeconds: null);
    }
  }

  Future<({
    bool active,
    String? mode,
    String? user,
    int? untilUtc,
    int remainingSeconds,
    int? pendingLogoffSeconds,
    bool chromeStorePolicyApplied,
    bool edgeStorePolicyApplied,
  })> getAdminContractStatus({String? user}) async {
    const empty = (
      active: false,
      mode: null,
      user: null,
      untilUtc: null,
      remainingSeconds: 0,
      pendingLogoffSeconds: null,
      chromeStorePolicyApplied: false,
      edgeStorePolicyApplied: false,
    );
    try {
      final effectiveUser = _resolveContractUser(user);
      final resp = await sendGuardRequest({
        'cmd': 'contract_status',
        'user': ?effectiveUser,
      });
      if (resp['ok'] != true) return empty;
      final st = resp['status'];
      if (st is! Map<String, dynamic>) return empty;
      return (
        active: st['contract_active'] == true,
        mode: st['contract_mode']?.toString(),
        user: st['contract_user']?.toString(),
        untilUtc: (st['contract_until_utc'] as num?)?.toInt(),
        remainingSeconds: (st['contract_remaining_seconds'] as num?)?.toInt() ?? 0,
        pendingLogoffSeconds: (st['pending_logoff_seconds'] as num?)?.toInt(),
        chromeStorePolicyApplied: st['chrome_store_policy_applied'] == true,
        edgeStorePolicyApplied: st['edge_store_policy_applied'] == true,
      );
    } catch (_) {
      return empty;
    }
  }

  Future<({bool success, String message})> releaseAdminContract({
    required String authorization,
    String? user,
  }) async {
    try {
      final effectiveUser = _resolveContractUser(user);
      final resp = await sendGuardRequest({
        'cmd': 'contract_release',
        'user': ?effectiveUser,
        'authorization': authorization,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Contrato encerrado.' : 'Falha ao encerrar contrato.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> applyStoreExtensions({
    bool chrome = true,
    bool edge = true,
    bool remove = false,
  }) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'apply_store_extensions',
        'chrome': chrome,
        'edge': edge,
        'remove': remove,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Políticas de extensão aplicadas.' : 'Falha ao aplicar políticas.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> setIncognito(bool blocked) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'set_incognito',
        'blocked': blocked,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok
              ? (blocked ? 'Guia anônima bloqueada.' : 'Guia anônima liberada.')
              : 'Falha ao atualizar política de guia anônima.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> setGuest(bool blocked) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'set_guest',
        'blocked': blocked,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok
              ? (blocked ? 'Modo convidado bloqueado.' : 'Modo convidado liberado.')
              : 'Falha ao atualizar política de modo convidado.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  Future<({bool success, String message})> runSilentUpdateViaGuard({
    required String installerPath,
    required String manifestJson,
    required String signatureB64,
  }) async {
    try {
      final resp = await sendGuardRequest({
        'cmd': 'run_update',
        'installer_path': installerPath,
        'manifest_json': manifestJson,
        'signature_b64': signatureB64,
      });
      final ok = resp['ok'] == true;
      final msg = resp['message']?.toString() ??
          (ok ? 'Atualização iniciada pelo serviço.' : 'Falha ao iniciar atualização.');
      return (success: ok, message: msg);
    } catch (e) {
      return (success: false, message: '$e');
    }
  }

  /// Escapes XML special characters and strips illegal XML 1.0 control characters.
  static String escapeToastXml(String s) {
    final buf = StringBuffer();
    for (final rune in s.runes) {
      switch (rune) {
        case 0x26:
          buf.write('&amp;');
        case 0x3C:
          buf.write('&lt;');
        case 0x3E:
          buf.write('&gt;');
        case 0x22:
          buf.write('&quot;');
        case 0x27:
          buf.write('&apos;');
        default:
          if (rune == 0x09 || rune == 0x0A || rune == 0x0D || rune >= 0x20) {
            buf.writeCharCode(rune);
          }
      }
    }
    return buf.toString();
  }

  /// Extracts a validated browser family from an `ext-missing:<family>` tag.
  static String? browserFamilyFromTag(String? tag) {
    if (tag == null) return null;
    const prefix = 'ext-missing:';
    if (!tag.startsWith(prefix)) return null;
    return normalizeSupportedBrowserFamily(tag.substring(prefix.length));
  }

  /// Returns the Windows API port for the active profile (4545 release, 5545 dev).
  static int apiPortForProfile({int? apiPort, bool? isDevOverride}) {
    return apiPort ?? ((isDevOverride ?? ChronosProfile.isDev) ? 5545 : 4545);
  }

  /// Returns the custom URI scheme for toast actions (`chronos-action` in
  /// release, `chronos-dev-action` in dev).
  static String actionSchemeForProfile({bool? isDevOverride}) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    return isDev ? devActionScheme : actionScheme;
  }

  /// Returns the registry description for the custom URI scheme.
  static String actionProtocolDescriptionForProfile({bool? isDevOverride}) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    return isDev ? devActionProtocolDescription : actionProtocolDescription;
  }

  /// HKCU registry key path for custom URI [scheme].
  static String actionProtocolRegistryKey(String scheme) =>
      'HKCU\\Software\\Classes\\$scheme';

  /// HKCU registry key path for custom URI [scheme] `shell\open\command`.
  static String actionProtocolCommandRegistryKey(String scheme) =>
      'HKCU\\Software\\Classes\\$scheme\\shell\\open\\command';

  /// Builds the custom protocol URI for reinstalling the extension of [browserFamily].
  static String? reinstallProtocolUriForBrowser(
    String? browserFamily, {
    bool? isDevOverride,
  }) {
    if (browserFamily == null) return null;
    final fam = normalizeSupportedBrowserFamily(browserFamily);
    if (fam == null) return null;
    final scheme = actionSchemeForProfile(isDevOverride: isDevOverride);
    return '$scheme:reinstall?browser=$fam';
  }

  /// Builds the local HTTP URL for reinstalling the extension of [browserFamily].
  static String? reinstallUrlForBrowser(
    String? browserFamily, {
    int? apiPort,
    bool? isDevOverride,
  }) {
    if (browserFamily == null) return null;
    final fam = normalizeSupportedBrowserFamily(browserFamily);
    if (fam == null) return null;
    final port = apiPortForProfile(apiPort: apiPort, isDevOverride: isDevOverride);
    return 'http://127.0.0.1:$port/extension/reinstall?browser=$fam';
  }

  /// Resolves the profile-scoped `.ps1` handler script path under
  /// `%LOCALAPPDATA%\chronos\action-handler.ps1` (release) or
  /// `%LOCALAPPDATA%\chronos-dev\action-handler.ps1` (dev).
  static String actionProtocolScriptPath({
    bool? isDevOverride,
    String? localAppDataOverride,
    String? homeOverride,
    Map<String, String>? envOverride,
  }) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    final dirs = resolveBaseDirs(
      homeOverride: homeOverride,
      localAppDataOverride: localAppDataOverride,
      envOverride: envOverride,
    );
    final profileDir = isDev ? 'chronos-dev' : 'chronos';
    return joinPath(
      joinPath(dirs.localAppData, profileDir),
      'action-handler.ps1',
    );
  }

  /// Returns the exact regex pattern embedded in the `.ps1` protocol handler
  /// script to validate incoming URIs before dispatching the local API call.
  static String actionProtocolUriRegexPattern({bool? isDevOverride}) {
    final scheme = actionSchemeForProfile(isDevOverride: isDevOverride);
    final familyAlternation = kSupportedExtensionBrowserFamilies.join('|');
    return '^$scheme:reinstall\\?browser=($familyAlternation)(?![\\r\\n])\$';
  }

  /// Builds the constant PowerShell script written to `action-handler.ps1`.
  /// The incoming URI is bound via `param([string]\$u)` using `-File`, so it is
  /// never interpolated into script code.
  static String buildActionProtocolHandlerScript({
    int? apiPort,
    bool? isDevOverride,
  }) {
    final port = apiPortForProfile(apiPort: apiPort, isDevOverride: isDevOverride);
    final pattern = actionProtocolUriRegexPattern(isDevOverride: isDevOverride);
    return '''param([string]\$u)
if (\$u -match '$pattern') {
  try {
    \$r = [System.Net.WebRequest]::Create('http://127.0.0.1:$port/extension/reinstall?browser=' + \$matches[1].ToLowerInvariant())
    \$r.Timeout = 5000
    \$r.GetResponse().Close()
  } catch {}
}
''';
  }

  /// Builds the headless `shell\open\command` string registered for the custom
  /// URI scheme (`conhost.exe --headless powershell.exe ... -File "<path>" "%1"`).
  static String buildActionProtocolHandlerCommand({
    String? scriptPath,
    bool? isDevOverride,
    String? localAppDataOverride,
    String? homeOverride,
    Map<String, String>? envOverride,
  }) {
    final resolvedPath = scriptPath ??
        actionProtocolScriptPath(
          isDevOverride: isDevOverride,
          localAppDataOverride: localAppDataOverride,
          homeOverride: homeOverride,
          envOverride: envOverride,
        );
    return 'conhost.exe --headless powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File "$resolvedPath" "%1"';
  }

  /// Builds a Windows 10 (1809+) / 11 `ToastGeneric` XML payload for WinRT
  /// `ToastNotificationManager`.
  static String buildToastXml({
    required String title,
    required String body,
    String urgency = 'normal',
    String? actionLabel,
    String? browserFamily,
    int? apiPort,
    bool? isDevOverride,
  }) {
    final duration = urgency == 'critical' ? 'long' : 'short';
    final audio = urgency == 'low' ? '<audio silent="true"/>' : '';
    final titleEsc = escapeToastXml(title);
    final bodyEsc = escapeToastXml(body);
    final actionUri = (actionLabel != null && actionLabel.trim().isNotEmpty)
        ? reinstallProtocolUriForBrowser(
            browserFamily,
            isDevOverride: isDevOverride,
          )
        : null;
    final actions = actionUri != null
        ? '<actions><action content="${escapeToastXml(actionLabel!.trim())}" arguments="${escapeToastXml(actionUri)}" activationType="protocol"/></actions>'
        : '';
    return '<toast duration="$duration"><visual><binding template="ToastGeneric"><text>$titleEsc</text><text>$bodyEsc</text></binding></visual>$actions$audio</toast>';
  }

  /// Returns the Windows AUMID for the active profile (`Chronos.Focus.App` in
  /// release, `Chronos.Focus.App.Dev` in dev).
  static String aumidForProfile({bool? isDevOverride}) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    return isDev ? devAppAumid : appAumid;
  }

  /// Returns the notification display name for the active profile.
  static String displayNameForProfile({bool? isDevOverride}) {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    return isDev ? devAppDisplayName : appDisplayName;
  }

  /// HKCU registry key path for [aumid].
  static String aumidRegistryKey(String aumid) =>
      'HKCU\\Software\\Classes\\AppUserModelId\\$aumid';

  /// Parses `reg.exe query HKCU\...\AppUserModelId\<AUMID>` stdout into value->data map.
  static Map<String, String> parseAumidRegQuery(String stdout) {
    final result = <String, String>{};
    final lineRe = RegExp(r'^\s+(\S+)\s+REG_(?:EXPAND_)?SZ\s+(.*)$');
    for (final rawLine in stdout.split('\n')) {
      final line = rawLine.replaceFirst(RegExp(r'\r$'), '');
      final match = lineRe.firstMatch(line);
      if (match != null) {
        result[match.group(1)!] = match.group(2)!;
      }
    }
    return result;
  }

  /// Pure planner deciding which `DisplayName` / `IconUri` values must be written
  /// to `HKCU\Software\Classes\AppUserModelId\<AUMID>`.
  static AumidRegistryWritePlan planAumidRegistryWrites({
    required String? regQueryStdout,
    required int regQueryExitCode,
    required String expectedDisplayName,
    required String expectedIconUri,
  }) {
    if (regQueryExitCode != 0 || regQueryStdout == null) {
      return AumidRegistryWritePlan(
        writeDisplayName: true,
        writeIconUri: true,
        displayName: expectedDisplayName,
        iconUri: expectedIconUri,
      );
    }
    final existing = parseAumidRegQuery(regQueryStdout);
    return AumidRegistryWritePlan(
      writeDisplayName: existing['DisplayName'] != expectedDisplayName,
      writeIconUri: existing['IconUri'] != expectedIconUri,
      displayName: expectedDisplayName,
      iconUri: expectedIconUri,
    );
  }

  /// Ensures `HKCU\Software\Classes\AppUserModelId\<AUMID>` is registered with
  /// `DisplayName` and `IconUri` pointing to the current executable.
  Future<bool> ensureAumidRegistered({
    String? executablePath,
    bool? isDevOverride,
  }) async {
    final dev = isDevOverride ?? this.isDevOverride;
    final aumid = aumidForProfile(isDevOverride: dev);
    final displayName = displayNameForProfile(isDevOverride: dev);
    final exePath = (executablePath ?? Platform.resolvedExecutable).trim();
    if (exePath.isEmpty) return false;
    final key = aumidRegistryKey(aumid);
    try {
      final queryRes = await _runProcess('reg.exe', ['query', key])
          .timeout(const Duration(seconds: 3));
      final plan = planAumidRegistryWrites(
        regQueryStdout: queryRes.stdout.toString(),
        regQueryExitCode: queryRes.exitCode,
        expectedDisplayName: displayName,
        expectedIconUri: exePath,
      );
      if (plan.writeDisplayName) {
        final addName = await _runProcess('reg.exe', [
          'add',
          key,
          '/v',
          'DisplayName',
          '/t',
          'REG_SZ',
          '/d',
          plan.displayName,
          '/f',
        ]).timeout(const Duration(seconds: 3));
        if (addName.exitCode != 0) return false;
      }
      if (plan.writeIconUri) {
        final addIcon = await _runProcess('reg.exe', [
          'add',
          key,
          '/v',
          'IconUri',
          '/t',
          'REG_EXPAND_SZ',
          '/d',
          plan.iconUri,
          '/f',
        ]).timeout(const Duration(seconds: 3));
        if (addIcon.exitCode != 0) return false;
      }
      _aumidEnsured = true;
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Startup helper: registers the AUMID in HKCU only when running on Windows.
  static Future<bool> ensureAumidOnWindows({
    bool? isWindowsOverride,
    WindowsPlatformServices? servicesOverride,
    String? executablePath,
    bool? isDevOverride,
  }) async {
    if (!(isWindowsOverride ?? Platform.isWindows)) {
      return false;
    }
    final svc = servicesOverride ??
        (PlatformServices.current is WindowsPlatformServices
            ? PlatformServices.current as WindowsPlatformServices
            : WindowsPlatformServices());
    return svc.ensureAumidRegistered(
      executablePath: executablePath,
      isDevOverride: isDevOverride,
    );
  }

  static Map<String, String> _parseProtocolRegQuery(String stdout) {
    final result = <String, String>{};
    final defaultRe = RegExp(r'^\s+\([^)]+\)\s+REG_(?:EXPAND_)?SZ\s*(.*)$');
    final urlProtoRe = RegExp(r'^\s+URL Protocol\s+REG_(?:EXPAND_)?SZ\s*(.*)$');
    for (final rawLine in stdout.split('\n')) {
      final line = rawLine.replaceFirst(RegExp(r'\r$'), '');
      final defMatch = defaultRe.firstMatch(line);
      if (defMatch != null) {
        result['(Default)'] = defMatch.group(1)!;
        continue;
      }
      final urlMatch = urlProtoRe.firstMatch(line);
      if (urlMatch != null) {
        result['URL Protocol'] = urlMatch.group(1) ?? '';
      }
    }
    return result;
  }

  /// Pure planner deciding which values in `HKCU\Software\Classes\<scheme>`
  /// and `shell\open\command` need to be written.
  static ActionProtocolRegistryWritePlan planActionProtocolRegistryWrites({
    required String? rootQueryStdout,
    required int rootQueryExitCode,
    required String? commandQueryStdout,
    required int commandQueryExitCode,
    required String expectedDescription,
    required String expectedCommand,
  }) {
    final rootExisting = (rootQueryExitCode == 0 && rootQueryStdout != null)
        ? _parseProtocolRegQuery(rootQueryStdout)
        : const <String, String>{};
    final cmdExisting = (commandQueryExitCode == 0 && commandQueryStdout != null)
        ? _parseProtocolRegQuery(commandQueryStdout)
        : const <String, String>{};

    return ActionProtocolRegistryWritePlan(
      writeDescription:
          rootQueryExitCode != 0 || rootExisting['(Default)'] != expectedDescription,
      writeUrlProtocol:
          rootQueryExitCode != 0 || rootExisting['URL Protocol'] != '',
      writeCommand:
          commandQueryExitCode != 0 || cmdExisting['(Default)'] != expectedCommand,
      description: expectedDescription,
      command: expectedCommand,
    );
  }

  /// Writes the constant `.ps1` protocol handler script to [scriptPath] only if
  /// missing or different from [expectedContent]. Returns `true` if written.
  static Future<bool> syncActionProtocolScriptFile({
    required String scriptPath,
    required String expectedContent,
  }) async {
    final file = File(scriptPath);
    if (await file.exists()) {
      final current = await file.readAsString();
      if (current == expectedContent) return false;
    }
    await file.parent.create(recursive: true);
    await file.writeAsString(expectedContent);
    return true;
  }

  /// Ensures `HKCU\Software\Classes\<scheme>`, `shell\open\command`, and the
  /// fixed `.ps1` handler script are registered idempotently for the current profile.
  Future<bool> ensureActionProtocolRegistered({
    int? apiPort,
    bool? isDevOverride,
    String? localAppDataOverride,
  }) async {
    final dev = isDevOverride ?? this.isDevOverride;
    final scheme = actionSchemeForProfile(isDevOverride: dev);
    final description = actionProtocolDescriptionForProfile(isDevOverride: dev);
    final scriptPath = actionProtocolScriptPath(
      isDevOverride: dev,
      localAppDataOverride: localAppDataOverride,
      envOverride: envOverride,
    );
    final scriptContent = buildActionProtocolHandlerScript(
      apiPort: apiPort,
      isDevOverride: dev,
    );
    final command = buildActionProtocolHandlerCommand(scriptPath: scriptPath);
    final rootKey = actionProtocolRegistryKey(scheme);
    final cmdKey = actionProtocolCommandRegistryKey(scheme);
    try {
      final hasExplicitPathOverride = localAppDataOverride != null ||
          (envOverride != null &&
              (envOverride!.containsKey('LOCALAPPDATA') ||
                  envOverride!.containsKey('USERPROFILE') ||
                  envOverride!.containsKey('HOME')));
      if (!Platform.environment.containsKey('FLUTTER_TEST') ||
          !_hasCustomProcessRunner ||
          hasExplicitPathOverride) {
        await syncActionProtocolScriptFile(
          scriptPath: scriptPath,
          expectedContent: scriptContent,
        );
      }
      final rootRes = await _runProcess('reg.exe', ['query', rootKey])
          .timeout(const Duration(seconds: 3));
      final cmdRes = await _runProcess('reg.exe', ['query', cmdKey, '/ve'])
          .timeout(const Duration(seconds: 3));
      final plan = planActionProtocolRegistryWrites(
        rootQueryStdout: rootRes.stdout.toString(),
        rootQueryExitCode: rootRes.exitCode,
        commandQueryStdout: cmdRes.stdout.toString(),
        commandQueryExitCode: cmdRes.exitCode,
        expectedDescription: description,
        expectedCommand: command,
      );
      if (plan.writeDescription) {
        final r = await _runProcess('reg.exe', [
          'add',
          rootKey,
          '/ve',
          '/t',
          'REG_SZ',
          '/d',
          plan.description,
          '/f',
        ]).timeout(const Duration(seconds: 3));
        if (r.exitCode != 0) return false;
      }
      if (plan.writeUrlProtocol) {
        final r = await _runProcess('reg.exe', [
          'add',
          rootKey,
          '/v',
          'URL Protocol',
          '/t',
          'REG_SZ',
          '/d',
          '',
          '/f',
        ]).timeout(const Duration(seconds: 3));
        if (r.exitCode != 0) return false;
      }
      if (plan.writeCommand) {
        final r = await _runProcess('reg.exe', [
          'add',
          cmdKey,
          '/ve',
          '/t',
          'REG_SZ',
          '/d',
          plan.command,
          '/f',
        ]).timeout(const Duration(seconds: 3));
        if (r.exitCode != 0) return false;
      }
      _actionProtocolEnsured = true;
      return true;
    } catch (_) {
      return false;
    }
  }

  /// Startup helper: registers the custom URI scheme in HKCU only on Windows.
  static Future<bool> ensureActionProtocolOnWindows({
    bool? isWindowsOverride,
    WindowsPlatformServices? servicesOverride,
    int? apiPort,
    bool? isDevOverride,
    String? localAppDataOverride,
  }) async {
    if (!(isWindowsOverride ?? Platform.isWindows)) {
      return false;
    }
    final svc = servicesOverride ??
        (PlatformServices.current is WindowsPlatformServices
            ? PlatformServices.current as WindowsPlatformServices
            : WindowsPlatformServices());
    return svc.ensureActionProtocolRegistered(
      apiPort: apiPort,
      isDevOverride: isDevOverride,
      localAppDataOverride: localAppDataOverride,
    );
  }

  @override
  Future<bool> sendNotification({
    required String title,
    required String body,
    String urgency = 'normal',
    int expireTimeMs = 5000,
    String appName = 'Chronos Focus',
    String? tag,
    String? actionLabel,
    FutureOr<void> Function()? onAction,
  }) async {
    final aumidOk = _aumidEnsured || await ensureAumidRegistered();
    final aumid = aumidForProfile(isDevOverride: isDevOverride);
    final icon = switch (urgency) {
      'critical' => 'Error',
      'low' => 'None',
      _ => 'Info',
    };
    final timeoutMs = expireTimeMs.clamp(1500, 6000);
    final effectiveTitle = title.isEmpty ? appName : title;
    final browserFamily = browserFamilyFromTag(tag);
    final hasProtocolAction = actionLabel != null &&
        actionLabel.trim().isNotEmpty &&
        browserFamily != null;
    if (hasProtocolAction && !_actionProtocolEnsured) {
      await ensureActionProtocolRegistered();
    }
    final toastXml = buildToastXml(
      title: effectiveTitle,
      body: body,
      urgency: urgency,
      actionLabel: actionLabel,
      browserFamily: browserFamily,
      isDevOverride: isDevOverride,
    );
    final balloonScript = '''
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
\$n = New-Object System.Windows.Forms.NotifyIcon
\$n.Icon = [System.Drawing.SystemIcons]::Information
\$n.BalloonTipIcon = '$icon'
\$n.BalloonTipTitle = \$env:CHRONOS_NOTIF_TITLE
\$n.BalloonTipText = \$env:CHRONOS_NOTIF_BODY
\$n.Visible = \$true
\$n.ShowBalloonTip($timeoutMs)
Start-Sleep -Milliseconds $timeoutMs
\$n.Dispose()''';
    final script = aumidOk
        ? '''
try {
  [void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
  [void][Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
  \$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
  \$xml.LoadXml(\$env:CHRONOS_NOTIF_XML)
  \$toast = [Windows.UI.Notifications.ToastNotification]::new(\$xml)
  \$notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier(\$env:CHRONOS_NOTIF_AUMID)
  \$notifier.Show(\$toast)
} catch {
$balloonScript
}'''
        : balloonScript;
    final env = <String, String>{
      'CHRONOS_NOTIF_AUMID': aumid,
      'CHRONOS_NOTIF_XML': toastXml,
      'CHRONOS_NOTIF_TITLE': effectiveTitle,
      'CHRONOS_NOTIF_BODY': body,
    };
    final args = ['-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-Command', script];
    try {
      final r = await _runProcess(
        'powershell.exe',
        args,
        environment: env,
      ).timeout(Duration(milliseconds: timeoutMs + 3000));
      return r.exitCode == 0;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> isDoNotDisturbOn() async {
    try {
      final r = await _runProcess(
        'reg.exe',
        ['query', notificationsRegKey, '/v', toastsEnabledValueName],
      ).timeout(const Duration(seconds: 2));
      if (r.exitCode != 0) return false;
      return parseDndRegQuery(r.stdout.toString());
    } catch (_) {
      return false;
    }
  }

  Future<bool> _shellStart(String target) async {
    if (target.trim().isEmpty) return false;
    try {
      final r = await _runProcess(
        'powershell.exe',
        [
          '-NoProfile',
          '-NonInteractive',
          '-WindowStyle',
          'Hidden',
          '-Command',
          r'Start-Process -FilePath $env:CHRONOS_OPEN_TARGET',
        ],
        environment: {'CHRONOS_OPEN_TARGET': target},
      ).timeout(const Duration(seconds: 5));
      return r.exitCode == 0;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> openUrl(String url) => _shellStart(url);

  @override
  Future<bool> openFile(String path) => _shellStart(path);

  @override
  Future<List<DetectedBrowser>> detectInstalledBrowsers({
    String? homeOverride,
    String? flatpakListOutputOverride,
    bool skipBinaryCheckForTest = false,
  }) async {
    final dirs = resolveBaseDirs(
      homeOverride: homeOverride,
      envOverride: envOverride,
    );
    final found = <DetectedBrowser>[];

    for (final spec in _browserSpecs) {
      String? resolvedExe;
      if (!skipBinaryCheckForTest) {
        final candidates = <String>[
          for (final rel in spec.relProgramPaths) joinPath(dirs.programFiles, rel),
          for (final rel in spec.relProgramPaths) joinPath(dirs.programFilesX86, rel),
          for (final rel in spec.relLocalExePaths) joinPath(dirs.localAppData, rel),
        ];
        for (final candidate in candidates) {
          if (File(candidate).existsSync()) {
            resolvedExe = candidate;
            break;
          }
        }
      }

      final baseDir = spec.configBase == _BaseKind.localAppData ? dirs.localAppData : dirs.appData;
      String? existingCfg;
      for (final rel in spec.relConfigDirs) {
        final d = Directory(joinPath(baseDir, rel));
        if (d.existsSync()) {
          existingCfg = d.path;
          break;
        }
      }

      if (resolvedExe != null && found.any((b) => b.executable == resolvedExe)) {
        resolvedExe = null;
      }

      if (resolvedExe != null || (skipBinaryCheckForTest && existingCfg != null)) {
        final exe = resolvedExe ?? joinPath(dirs.programFiles, spec.relProgramPaths.first);
        final policyPath = spec.family == 'firefox'
            ? (firefoxDistributionPolicyPath(exe) ?? spec.defaultPolicyPath)
            : null;
        found.add(DetectedBrowser(
          id: spec.id,
          name: spec.name,
          family: spec.family,
          executable: exe,
          configDir: existingCfg ?? joinPath(baseDir, spec.relConfigDirs.first),
          isConfigured: existingCfg != null,
          isFlatpak: false,
          policyPath: policyPath,
        ));
      }
    }
    return found;
  }

  @override
  List<String> defaultChromiumConfigDirs({String? homeOverride}) {
    final dirs = resolveBaseDirs(
      homeOverride: homeOverride,
      envOverride: envOverride,
    );
    return [
      joinPath(dirs.localAppData, r'Google\Chrome\User Data'),
      joinPath(dirs.localAppData, r'Microsoft\Edge\User Data'),
      joinPath(dirs.localAppData, r'BraveSoftware\Brave-Browser\User Data'),
      joinPath(dirs.localAppData, r'Chromium\User Data'),
    ];
  }

  @override
  List<String> firefoxConfigDirsFor(DetectedBrowser browser, {String? homeOverride}) {
    final dirs = resolveBaseDirs(
      homeOverride: homeOverride,
      envOverride: envOverride,
    );
    final out = <String>{
      if (browser.configDir.isNotEmpty) browser.configDir,
    };
    if (browser.id == 'firefox') {
      out.add(joinPath(dirs.appData, r'Mozilla\Firefox'));
    }
    return out.toList();
  }

  @override
  List<String> allFirefoxConfigDirs({String? homeOverride}) {
    final dirs = resolveBaseDirs(
      homeOverride: homeOverride,
      envOverride: envOverride,
    );
    return [
      for (final spec in _browserSpecs.where((s) => s.family == 'firefox'))
        for (final rel in spec.relConfigDirs) joinPath(dirs.appData, rel),
    ];
  }

  @override
  List<Directory> discoverChromiumProfileDirs(String configDir) {
    final dir = Directory(configDir);
    if (!dir.existsSync()) return const [];
    final profiles = <Directory>[];
    for (final entry in dir.listSync()) {
      if (entry is! Directory) continue;
      final base = entry.uri.pathSegments.lastWhere((s) => s.isNotEmpty, orElse: () => '');
      if (base == 'Default' || base.startsWith('Profile ')) {
        profiles.add(entry);
      }
    }
    return profiles;
  }

  @override
  String? policyPathForBrowser(DetectedBrowser browser) {
    if (browser.policyPath != null) return browser.policyPath;
    if (browser.family == 'firefox') {
      final derived = firefoxDistributionPolicyPath(browser.executable);
      if (derived != null) return derived;
      for (final spec in _browserSpecs) {
        if (spec.id == browser.id) return spec.defaultPolicyPath;
      }
    }
    return null;
  }

  @override
  String? autostartFilePath({String? homeOverride}) => null;

  @override
  Future<bool> isAutostartEnabled({String? homeOverride}) async {
    try {
      final r = await _runProcess('reg.exe', buildRegQueryArgs())
          .timeout(const Duration(seconds: 3));
      if (r.exitCode != 0) return false;
      return parseRegQueryAutostartEnabled(r.stdout.toString());
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> enableAutostart({required String executablePath, String? homeOverride}) async {
    if (formatAutostartCommand(executablePath).isEmpty) return false;
    try {
      final r = await _runProcess('reg.exe', buildRegAddArgs(executablePath))
          .timeout(const Duration(seconds: 3));
      return r.exitCode == 0;
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> disableAutostart({String? homeOverride}) async {
    try {
      final r = await _runProcess('reg.exe', buildRegDeleteArgs())
          .timeout(const Duration(seconds: 3));
      if (r.exitCode == 0) return true;
      final combined = '${r.stdout}\n${r.stderr}'.toLowerCase();
      if (combined.contains('unable to find') || combined.contains('não foi possível localizar')) {
        return true;
      }
      return !(await isAutostartEnabled());
    } catch (_) {
      return false;
    }
  }

  @override
  Future<bool> setDnsAdultListPath(String? path) async => false;
}
