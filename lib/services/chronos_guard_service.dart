import 'package:flutter/foundation.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'dart:io';

import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:path_provider/path_provider.dart';

import 'app_profile.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/adult.dart'
    show getGuestModeBlock, getPrivateBrowsingBlock;

class ChronosGuardStatus {
  final bool isInstalled;
  final bool isRunning;
  final bool isChromeProtected;
  final bool isChromiumProtected;
  final bool isFirefoxProtected;
  final bool isFirefoxProxyProtected;
  final bool isBraveProtected;
  final bool isEdgeProtected;
  final bool isVivaldiProtected;
  final bool isOperaProtected;
  final bool isGuardOutdated;
  final String installedVersion;
  final bool hostsActive;
  final int hostsDomainsCount;
  final List<String> firefoxPoliciesApplied;
  final bool contractActive;
  final String? contractMode;
  final int? pendingLogoffSeconds;

  const ChronosGuardStatus({
    required this.isInstalled,
    required this.isRunning,
    required this.isChromeProtected,
    required this.isChromiumProtected,
    required this.isFirefoxProtected,
    this.isFirefoxProxyProtected = false,
    this.isBraveProtected = false,
    this.isEdgeProtected = false,
    this.isVivaldiProtected = false,
    this.isOperaProtected = false,
    this.isGuardOutdated = false,
    this.installedVersion = '',
    this.hostsActive = false,
    this.hostsDomainsCount = 0,
    this.firefoxPoliciesApplied = const [],
    this.contractActive = false,
    this.contractMode,
    this.pendingLogoffSeconds,
  });

  bool get isFullyActive =>
      isInstalled &&
      !isGuardOutdated &&
      (isChromeProtected ||
          isChromiumProtected ||
          isBraveProtected ||
          isEdgeProtected ||
          isVivaldiProtected ||
          isOperaProtected ||
          isFirefoxProtected ||
          isRunning);
}

class AdminContractApplyResult {
  final ActionFeedback feedback;
  final int? pendingLogoffSeconds;

  const AdminContractApplyResult({
    required this.feedback,
    this.pendingLogoffSeconds,
  });
}

class UnifiedBrowserSetupResult {
  final bool success;
  final String message;
  final BrowserInstallResult installReport;
  final ChronosGuardStatus guardStatus;
  final List<DetectedBrowser> openPendingChromiumBrowsers;
  final bool polkitUnavailableOrCancelled;

  const UnifiedBrowserSetupResult({
    required this.success,
    required this.message,
    required this.installReport,
    required this.guardStatus,
    this.openPendingChromiumBrowsers = const [],
    this.polkitUnavailableOrCancelled = false,
  });
}

class ChronosGuardService {
  static const String stagingDir = '/tmp/chronos_guard_staging';
  static const String guardBinary = '/usr/local/lib/chronos/chronos-guard';
  static const String guardBundleDir = '/usr/local/lib/chronos/bundle';
  static Future<void> Function()? onLinuxGuardInstalled;
  static const String extensionId = ExtensionPackager.defaultChromeExtensionId;
  static const String chromiumExtensionUpdateUrl = 'http://127.0.0.1:4545/extension/update.xml';

  @visibleForTesting
  static bool? isWindowsOverride;

  @visibleForTesting
  static WindowsPlatformServices? windowsServicesOverride;

  static bool get isWindows => isWindowsOverride ?? Platform.isWindows;
  static bool get _isWindows => isWindows;
  static bool get isContractPlatformSupported => _isWindows || Platform.isLinux;

  static WindowsPlatformServices resolveWindowsServices([
    WindowsPlatformServices? override,
  ]) {
    if (override != null) return override;
    if (windowsServicesOverride != null) return windowsServicesOverride!;
    final current = PlatformServices.current;
    if (current is WindowsPlatformServices) return current;
    return WindowsPlatformServices();
  }

  static WindowsPlatformServices _resolveWindowsServices([
    WindowsPlatformServices? override,
  ]) => resolveWindowsServices(override);

  static bool _isWindowsGuardInstalledOnDisk() {
    try {
      final exeDir = File(Platform.resolvedExecutable).parent.path;
      final guardExe = File('$exeDir\\chronos_guard_win.exe');
      if (guardExe.existsSync()) return true;
      final programData = Platform.environment['ProgramData'] ?? r'C:\ProgramData';
      return File('$programData\\Chronos\\guard.conf').existsSync();
    } catch (_) {
      return false;
    }
  }

  static bool _hasChromiumPolicy(String path) {
    final file = File(path);
    if (!file.existsSync()) return false;
    try {
      final content = file.readAsStringSync();
      return content.contains('ExtensionInstallForcelist') && content.contains(extensionId);
    } catch (_) {
      return false;
    }
  }

  /// Checks system-level anti-tamper guard installation, browser policies, and Firefox Proxy/CA setup.
  static Future<ChronosGuardStatus> checkStatus({
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      final st = await _resolveWindowsServices(windowsServices).getGuardStatus();
      if (!st.ok) {
        return ChronosGuardStatus(
          isInstalled: _isWindowsGuardInstalledOnDisk(),
          isRunning: false,
          isChromeProtected: false,
          isChromiumProtected: false,
          isFirefoxProtected: false,
        );
      }
      return ChronosGuardStatus(
        isInstalled: true,
        isRunning: st.running,
        isChromeProtected: st.chromeStorePolicyApplied,
        isChromiumProtected: false,
        isFirefoxProtected: st.firefoxPoliciesApplied.isNotEmpty,
        isFirefoxProxyProtected: false,
        isEdgeProtected: st.edgeStorePolicyApplied,
        isGuardOutdated: false,
        installedVersion: st.version,
        hostsActive: st.hostsActive,
        hostsDomainsCount: st.hostsDomainsCount,
        firefoxPoliciesApplied: st.firefoxPoliciesApplied,
        contractActive: st.contractActive,
        contractMode: st.contractMode,
        pendingLogoffSeconds: st.pendingLogoffSeconds,
      );
    }
    bool isInstalled = File(guardBinary).existsSync();
    bool isRunning = false;
    bool isChromeProtected = _hasChromiumPolicy('/etc/opt/chrome/policies/managed/chronos-focus.json');
    bool isChromiumProtected = _hasChromiumPolicy('/etc/chromium/policies/managed/chronos-focus.json');
    bool isBraveProtected = _hasChromiumPolicy('/etc/brave/policies/managed/chronos-focus.json');
    bool isEdgeProtected = _hasChromiumPolicy('/etc/opt/edge/policies/managed/chronos-focus.json');
    bool isVivaldiProtected = _hasChromiumPolicy('/etc/vivaldi/policies/managed/chronos-focus.json');
    bool isOperaProtected = _hasChromiumPolicy('/etc/opera/policies/managed/chronos-focus.json');
    bool isFirefoxProtected = false;
    bool isFirefoxProxyProtected = false;
    bool isGuardOutdated = false;
    String installedVersion = '';

    // Chromium cannot self-update from `file://` update URLs; policies written by older
    // guards must be reinstalled to point at the loopback HTTP update endpoint.
    final chromePolicy = File('/etc/opt/chrome/policies/managed/chronos-focus.json');
    if (chromePolicy.existsSync()) {
      try {
        if (!chromePolicy.readAsStringSync().contains(chromiumExtensionUpdateUrl)) {
          isGuardOutdated = true;
        }
      } catch (_) {}
    }

    final firefoxPolicy = File('/etc/firefox/policies/policies.json');
    if (firefoxPolicy.existsSync()) {
      try {
        final content = firefoxPolicy.readAsStringSync();
        final hasRightId = content.contains(ExtensionPackager.firefoxAddonId);
        final hasWrongId = content.contains('chronos_blocker@chronos.local');
        final hasProxy = content.contains('chronos-proxy-ca.crt') &&
            content.contains('proxy.pac') &&
            File('/usr/local/share/chronos/chronos-proxy-ca.crt').existsSync() &&
            File('/usr/local/share/chronos/proxy.pac').existsSync();
        isFirefoxProxyProtected = hasProxy;
        isFirefoxProtected = hasProxy || (hasRightId && !hasWrongId);
        if (hasWrongId || !hasProxy) {
          isGuardOutdated = true;
        }
      } catch (_) {}
    }

    if (isInstalled) {
      try {
        final binContent = File(guardBinary).readAsStringSync();
        if (!binContent.contains('chronos-focus@chronos.local') ||
            !binContent.contains('chronos-proxy-ca.crt') ||
            !binContent.contains('xpi_has_mozilla_signature') ||
            !binContent.contains('cmd_set_incognito') ||
            !binContent.contains('cmd_set_guest') ||
            !binContent.contains('BrowserAddPersonEnabled') ||
            !binContent.contains('ProxyPacUrl') ||
            !binContent.contains('prepare_versioned_xpi') ||
            !guardScriptSupportsCurrentContract(binContent) ||
            (!binContent.contains('vault_sync') && findVaultBinary() != null) ||
            _vaultBinaryOutdated() ||
            !File('$guardBundleDir/chronos_app').existsSync() ||
            !File('$guardBundleDir/chronos_proxy').existsSync() ||
            _guardScriptDiffersFromBundled(binContent)) {
          isGuardOutdated = true;
        }
      } catch (_) {}

      final confFile = File('/usr/local/share/chronos/guard.conf');
      if (confFile.existsSync()) {
        try {
          final conf = confFile.readAsStringSync();
          final m = RegExp(r'^VERSION="?([^"\n]+)"?', multiLine: true).firstMatch(conf);
          if (m != null) installedVersion = m.group(1)?.trim() ?? '';
        } catch (_) {}
      }

      try {
        final res = await Process.run(guardBinary, ['status']);
        if (res.exitCode == 0) {
          final out = res.stdout.toString();
          if (out.contains('running=1')) isRunning = true;
          if (out.contains('policy=/etc/opt/chrome/policies/managed:ok')) isChromeProtected = true;
          if (out.contains('policy=/etc/chromium/policies/managed:ok')) isChromiumProtected = true;
          if (out.contains('policy=/etc/firefox/policies:ok_proxy')) {
            isFirefoxProtected = true;
            isFirefoxProxyProtected = true;
          }
        }
      } catch (_) {}
    }

    if (isChromeProtected ||
        isChromiumProtected ||
        isBraveProtected ||
        isEdgeProtected ||
        isVivaldiProtected ||
        isOperaProtected ||
        isFirefoxProtected) {
      isRunning = true;
    }

    return ChronosGuardStatus(
      isInstalled: isInstalled,
      isRunning: isRunning,
      isChromeProtected: isChromeProtected,
      isChromiumProtected: isChromiumProtected,
      isFirefoxProtected: isFirefoxProtected,
      isFirefoxProxyProtected: isFirefoxProxyProtected,
      isBraveProtected: isBraveProtected,
      isEdgeProtected: isEdgeProtected,
      isVivaldiProtected: isVivaldiProtected,
      isOperaProtected: isOperaProtected,
      isGuardOutdated: isGuardOutdated,
      installedVersion: installedVersion,
    );
  }

  /// Packages fresh CRX3/XPI/CA/PAC artifacts and stages [stagingDir]
  /// (never copying private CA keys into staging).
  static const String vaultBinary = '/usr/local/lib/chronos/chronos_vault';

  /// `chronos_vault` shipped next to the app (release) or built in the checkout.
  static String? findVaultBinary({String? projectRootOverride}) {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final root = projectRootOverride ?? ExtensionPackager.findProjectRoot();
    for (final path in [
      '$exeDir/chronos_vault',
      if (root != null) '$root/rust/target/release/chronos_vault',
    ]) {
      final f = File(path);
      if (f.existsSync() && f.lengthSync() > 0) return f.path;
    }
    return null;
  }

  /// Whether [script] includes current-session contract enforcement (deny-all
  /// sudoers + polkit, open root-session termination, and maintenance sudoers marker).
  static bool guardScriptSupportsCurrentContract(String script) =>
      script.contains('cmd_contract_apply') &&
      script.contains('ALL=(ALL:ALL) !ALL') &&
      script.contains('zz-chronos-contract') &&
      script.contains('kill_user_root_sessions') &&
      script.contains('.sudoers-present');

  /// Installed root vault missing or different from the one shipped with this app.
  /// The installed guard differs from the one shipped with this app (any change, e.g. a
  /// new Chrome policy): it must be reinstalled ("Atualizar Guard").
  static bool _guardScriptDiffersFromBundled(String installed) {
    if (ChronosProfile.isDev) return false; // dev builds never touch the system guard
    try {
      final root = ExtensionPackager.findProjectRoot();
      if (root == null) return false;
      final bundled = File('$root/system/guard/chronos-guard');
      if (!bundled.existsSync()) return false;
      return bundled.readAsStringSync() != installed;
    } catch (_) {
      return false;
    }
  }

  static bool _vaultBinaryOutdated() {
    final shipped = findVaultBinary();
    if (shipped == null) return false;
    final installed = File(vaultBinary);
    if (!installed.existsSync()) return true;
    try {
      return installed.lengthSync() != File(shipped).lengthSync();
    } catch (_) {
      return false;
    }
  }

  static String? findBundleDir({
    String? homeOverride,
    String? bundleDirOverride,
  }) {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    for (final dir in [
      if (bundleDirOverride != null && bundleDirOverride.isNotEmpty) bundleDirOverride,
      exeDir,
      '$home/.local/share/chronos/app/current',
      guardBundleDir,
    ]) {
      if (File('$dir/chronos_app').existsSync() &&
          File('$dir/chronos_proxy').existsSync() &&
          Directory('$dir/lib').existsSync() &&
          Directory('$dir/data').existsSync()) {
        return dir;
      }
    }
    return null;
  }

  static Future<String> prepareStaging({
    String? stagingDirOverride,
    String? homeOverride,
    String? projectRootOverride,
    String? bundleDirOverride,
  }) async {
    final targetStaging = stagingDirOverride ?? stagingDir;
    final pkg = await ExtensionPackager.packageAll(
      homeDirOverride: homeOverride,
      projectRootOverride: projectRootOverride,
    );
    final stage = Directory(targetStaging);
    if (!stage.existsSync()) {
      await stage.create(recursive: true);
    }

    final root = projectRootOverride ?? ExtensionPackager.findProjectRoot();
    final guardDir =
        root != null ? '$root/system/guard' : '${Directory.current.path}/system/guard';
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';

    final scriptSrc = File('$guardDir/chronos-guard');
    final installSrc = File('$guardDir/install-guard.sh');
    if (scriptSrc.existsSync()) {
      await scriptSrc.copy('$targetStaging/chronos-guard');
      await Process.run('chmod', ['0755', '$targetStaging/chronos-guard']);
    }
    if (installSrc.existsSync()) {
      await installSrc.copy('$targetStaging/install-guard.sh');
      await Process.run('chmod', ['0755', '$targetStaging/install-guard.sh']);
    }

    var blockPrivate = true;
    var blockGuest = true;
    try {
      blockPrivate = getPrivateBrowsingBlock();
    } catch (_) {}
    try {
      blockGuest = getGuestModeBlock();
    } catch (_) {}
    final privateFlag = blockPrivate ? 1 : 0;
    final guestFlag = blockGuest ? 1 : 0;
    // Layered anti-cheat: the root vault watches this user's database.
    final vaultSrc = findVaultBinary(projectRootOverride: root);
    if (vaultSrc != null) {
      await File(vaultSrc).copy('$targetStaging/chronos_vault');
      await Process.run('chmod', ['0755', '$targetStaging/chronos_vault']);
    }
    var dbPath = '$home/Documents/${ChronosProfile.dbFileName}';
    if (homeOverride == null) {
      try {
        dbPath = '${(await getApplicationDocumentsDirectory()).path}/${ChronosProfile.dbFileName}';
      } catch (_) {}
    }
    final targetUser = Platform.environment['USER'] ?? home.split('/').last;
    final confContent = '''# Configuração do Chronos Guard
EXTENSION_ID="${pkg.extensionId}"
FIREFOX_ADDON_ID="${ExtensionPackager.firefoxAddonId}"
VERSION="${pkg.version}"
BLOCK_INCOGNITO=$privateFlag
BLOCK_GUEST=$guestFlag
PROXY_PORT="4546"
TARGET_USER="$targetUser"
DB_PATH="$dbPath"
''';
    await File('$targetStaging/guard.conf').writeAsString(confContent, flush: true);

    final crxSrc = File(pkg.guardCrxPath ?? '$home/.local/share/chronos/guard/build/chronos.crx');
    if (crxSrc.existsSync()) {
      await crxSrc.copy('$targetStaging/chronos.crx');
      await Process.run('chmod', ['0644', '$targetStaging/chronos.crx']);
    }

    if (pkg.xpiPath != null && File(pkg.xpiPath!).existsSync()) {
      await File(pkg.xpiPath!).copy('$targetStaging/chronos.xpi');
      await Process.run('chmod', ['0644', '$targetStaging/chronos.xpi']);
    }

    if (pkg.caCertPath != null && File(pkg.caCertPath!).existsSync()) {
      await File(pkg.caCertPath!).copy('$targetStaging/chronos-proxy-ca.crt');
      await Process.run('chmod', ['0644', '$targetStaging/chronos-proxy-ca.crt']);
    }
    if (pkg.pacPath != null && File(pkg.pacPath!).existsSync()) {
      await File(pkg.pacPath!).copy('$targetStaging/proxy.pac');
      await Process.run('chmod', ['0644', '$targetStaging/proxy.pac']);
    }

    final bundleSrc = findBundleDir(
      homeOverride: homeOverride,
      bundleDirOverride: bundleDirOverride,
    );
    if (bundleSrc != null) {
      await File('$targetStaging/bundle.path').writeAsString('$bundleSrc\n', flush: true);
    }

    return targetStaging;
  }

  static Future<int> _runPkexecWithTimeout(List<String> args) async {
    try {
      final proc = await Process.start('pkexec', ['--disable-internal-agent', ...args]);
      final exitFuture = proc.exitCode;
      final code = await exitFuture.timeout(
        const Duration(seconds: 8),
        onTimeout: () {
          proc.kill();
          return -1;
        },
      );
      return code;
    } catch (_) {
      return -1;
    }
  }

  static const String familyDnsConf = '/usr/local/share/chronos/dns.conf';

  /// Family DNS currently applied by the guard: (provider or 'off', safeSearch).
  static ({String provider, bool safeSearch}) appliedFamilyDns() {
    if (_isWindows) return (provider: 'off', safeSearch: false);
    try {
      final text = File(familyDnsConf).readAsStringSync();
      final provider = RegExp(r'DNS_PROVIDER="?([a-z]+)"?').firstMatch(text)?.group(1) ?? 'off';
      final safe = RegExp(r'SAFESEARCH=1').hasMatch(text);
      return (provider: provider, safeSearch: safe);
    } catch (_) {
      return (provider: 'off', safeSearch: false);
    }
  }

  static const String privateBrowsingConf = '/usr/local/share/chronos/private.conf';
  static const String guestModeConf = '/usr/local/share/chronos/guest.conf';

  static Future<String?> Function(bool blocked)? applyPrivateBrowsingBlockOverride;
  static Future<String?> Function(bool blocked)? applyGuestModeBlockOverride;

  static bool? _readGuardFlag(String path, String key) {
    try {
      final m = RegExp('$key=([01])').firstMatch(File(path).readAsStringSync());
      return m == null ? null : m.group(1) == '1';
    } catch (_) {
      return null;
    }
  }

  /// Block state currently applied by the guard (null when the guard never received a choice).
  static bool? appliedPrivateBrowsingBlock() =>
      _readGuardFlag(privateBrowsingConf, 'BLOCK_PRIVATE');

  /// Guest mode block state currently applied by the guard (null when never set).
  static bool? appliedGuestModeBlock() =>
      _readGuardFlag(guestModeConf, 'BLOCK_GUEST');

  static Future<String?> _applyGuardFlag({
    required bool blocked,
    required bool? currentApplied,
    required String subcommand,
    required List<String> requiredTokens,
  }) async {
    if (ChronosProfile.isDev) return ChronosProfile.devUnavailableMessage;
    if (!File(guardBinary).existsSync()) {
      return tr.guardNaoInstaladoAtiveAProtecao;
    }
    if (currentApplied == blocked) return null;
    // Guards installed before this option lack the subcommand: upgrade the guard (one
    // admin prompt). The new guard.conf already carries the saved choice.
    var hasCommand = false;
    try {
      final bin = File(guardBinary).readAsStringSync();
      hasCommand = requiredTokens.every(bin.contains);
    } catch (_) {}
    if (!hasCommand) {
      final up = await installViaPkexec();
      return up.success ? null : up.message;
    }
    try {
      final res = await Process.run('pkexec', [guardBinary, subcommand, blocked ? '1' : '0']);
      if (res.exitCode == 0) return null;
      if (res.exitCode == 126) return tr.autorizacaoCancelada;
      final err = res.stderr.toString().trim();
      return err.isEmpty ? tr.falhaAplicarCodigo('${res.exitCode}') : err;
    } catch (e) {
      return tr.falhaAplicar('$e');
    }
  }

  /// Applies the incognito/private browsing block in all browsers through the root guard.
  /// Turning it on is passwordless; turning it off asks for the admin password and is
  /// refused by the guard while anti-cheat is active. Returns null on success.
  static Future<String?> applyPrivateBrowsingBlock(
    bool blocked, {
    WindowsPlatformServices? windowsServices,
  }) async {
    final override = applyPrivateBrowsingBlockOverride;
    if (override != null) return override(blocked);
    if (_isWindows) {
      if (!ChronosProfile.shouldDevApplyPolicies()) return ChronosProfile.devUnavailableMessage;
      final res = await _resolveWindowsServices(windowsServices).setIncognito(blocked);
      return res.success ? null : res.message;
    }
    return _applyGuardFlag(
      blocked: blocked,
      currentApplied: appliedPrivateBrowsingBlock(),
      subcommand: 'set-incognito',
      requiredTokens: const ['cmd_set_incognito', 'ProxyPacUrl'],
    );
  }

  /// Applies the guest mode + new profile block in Chromium browsers through the root guard.
  /// Turning it on is passwordless; turning it off asks for the admin password and is
  /// refused by the guard while anti-cheat is active. Returns null on success.
  static Future<String?> applyGuestModeBlock(
    bool blocked, {
    WindowsPlatformServices? windowsServices,
  }) async {
    final override = applyGuestModeBlockOverride;
    if (override != null) return override(blocked);
    if (_isWindows) {
      if (!ChronosProfile.shouldDevApplyPolicies()) return ChronosProfile.devUnavailableMessage;
      final res = await _resolveWindowsServices(windowsServices).setGuest(blocked);
      return res.success ? null : res.message;
    }
    return _applyGuardFlag(
      blocked: blocked,
      currentApplied: appliedGuestModeBlock(),
      subcommand: 'set-guest',
      requiredTokens: const ['cmd_set_guest', 'BrowserAddPersonEnabled'],
    );
  }

  /// Syncs the current `block_private_browsing` and `block_guest_mode` DB settings
  /// to the Windows `chronos-guard` service over the named pipe.
  static Future<({bool success, String message})> syncWindowsPrivacyPolicies({
    WindowsPlatformServices? windowsServices,
    @visibleForTesting bool? isDevOverride,
    @visibleForTesting Map<String, String>? envOverride,
    @visibleForTesting bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (!effectiveIsWindows) {
      return (success: true, message: '');
    }
    if (!ChronosProfile.shouldDevApplyPolicies(
      isDevOverride: isDevOverride,
      env: envOverride,
    )) {
      return (success: false, message: ChronosProfile.devUnavailableMessage);
    }
    var blockPrivate = true;
    var blockGuest = true;
    try {
      blockPrivate = getPrivateBrowsingBlock();
    } catch (_) {}
    try {
      blockGuest = getGuestModeBlock();
    } catch (_) {}
    final win = _resolveWindowsServices(windowsServices);
    final incRes = await win.setIncognito(blockPrivate);
    final guestRes = await win.setGuest(blockGuest);
    if (!incRes.success) return incRes;
    if (!guestRes.success) return guestRes;
    return (success: true, message: tr.politicasPrivacidadeSincronizadas);
  }

  /// Parental mode: whether this account is an administrator (wheel/sudo/admin) and
  /// whether the guard already protects it (admin groups removed).
  /// `isAdmin` is null when it was not checked (Windows): never show that as protected.
  static ({bool? isAdmin, bool isProtected, String user}) accountProtectionStatus() {
    if (_isWindows) {
      final user = Platform.environment['USERNAME'] ?? Platform.environment['USER'] ?? '';
      return (isAdmin: null, isProtected: false, user: user);
    }
    final user = Platform.environment['USER'] ?? '';
    var isAdmin = false;
    try {
      final groups = Process.runSync('id', ['-nG']).stdout.toString().split(RegExp(r'\s+'));
      isAdmin = groups.any((g) => g == 'wheel' || g == 'sudo' || g == 'admin');
    } catch (_) {}
    final isProtected = user.isNotEmpty && File('/var/lib/chronos/parental/$user.groups').existsSync();
    return (isAdmin: isAdmin, isProtected: isProtected, user: user);
  }

  /// Protects (or releases) this account through the guard; asks for an administrator's
  /// password (the guardian's). Returns null on success or an error message.
  static Future<String?> setAccountProtection(bool protect) async {
    if (_isWindows) {
      return tr.winContratoParentalAtivoDesc;
    }
    if (ChronosProfile.isDev) return ChronosProfile.devUnavailableMessage;
    if (!File(guardBinary).existsSync()) return tr.guardNaoInstaladoAtiveAProtecao;
    final user = Platform.environment['USER'] ?? '';
    if (user.isEmpty) return 'USER?';
    try {
      final bin = File(guardBinary).readAsStringSync();
      if (!bin.contains('cmd_protect_account')) {
        final up = await installViaPkexec();
        if (!up.success) return up.message;
      }
    } catch (_) {}
    try {
      final res = await Process.run('pkexec', [guardBinary, 'protect-account', user, protect ? '1' : '0']);
      if (res.exitCode == 0) return null;
      if (res.exitCode == 126 || res.exitCode == 127) return tr.autorizacaoCancelada;
      final err = res.stderr.toString().trim().replaceFirst('chronos-guard: ', '');
      return err.isEmpty ? 'exit ${res.exitCode}' : err;
    } catch (e) {
      return '$e';
    }
  }

  /// Checks whether the platform Admin Contract guard is installed/running.
  static Future<bool> isContractGuardAvailable({
    WindowsPlatformServices? windowsServices,
  }) async {
    if (ChronosProfile.isDev) return false;
    if (_isWindows) {
      final st = await checkStatus(windowsServices: windowsServices);
      return st.isRunning;
    }
    if (Platform.isLinux) {
      return File(guardBinary).existsSync();
    }
    return false;
  }

  /// Applies (or clears, when [domains] is empty) the Windows `hosts` block via the
  /// `chronos-guard` named pipe. On Linux this is a no-op (handled by local proxy).
  static Future<ActionFeedback> applyHosts(
    List<String> domains, {
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      if (ChronosProfile.isDev) {
        return const ActionFeedback(
          success: false,
          message: ChronosProfile.devUnavailableMessage,
        );
      }
      final res = await _resolveWindowsServices(windowsServices).applyHosts(domains);
      return ActionFeedback(success: res.success, message: res.message);
    }
    return const ActionFeedback(success: true, message: '');
  }

  /// Applies or removes Firefox Enterprise `policies.json` via the Windows `chronos-guard`
  /// named pipe.
  static Future<ActionFeedback> applyFirefoxPolicy({
    List<String> installDirs = const [],
    String? xpiPath,
    bool blockPrivateBrowsing = true,
    String? dohProviderUrl,
    String? caCertPath,
    String? pacFileUrl,
    bool remove = false,
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      if (ChronosProfile.isDev) {
        return const ActionFeedback(
          success: false,
          message: ChronosProfile.devUnavailableMessage,
        );
      }
      final res = await _resolveWindowsServices(windowsServices).applyFirefoxPolicy(
        installDirs: installDirs,
        xpiPath: xpiPath,
        blockPrivateBrowsing: blockPrivateBrowsing,
        dohProviderUrl: dohProviderUrl,
        caCertPath: caCertPath,
        pacFileUrl: pacFileUrl,
        remove: remove,
      );
      return ActionFeedback(success: res.success, message: res.message);
    }
    return ActionFeedback(
      success: false,
      message: tr.firefoxPolicyPipeSoWindows,
    );
  }

  /// Applies or removes Chrome/Edge store `ExtensionInstallForcelist` policies via the
  /// Windows `chronos-guard` named pipe.
  static Future<ActionFeedback> applyStoreExtensions({
    bool chrome = true,
    bool edge = true,
    bool remove = false,
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      if (ChronosProfile.isDev) {
        return const ActionFeedback(
          success: false,
          message: ChronosProfile.devUnavailableMessage,
        );
      }
      final res = await _resolveWindowsServices(windowsServices).applyStoreExtensions(
        chrome: chrome,
        edge: edge,
        remove: remove,
      );
      return ActionFeedback(success: res.success, message: res.message);
    }
    return ActionFeedback(
      success: false,
      message: tr.politicasLojasSoWindows,
    );
  }

  /// Runs a verified silent Inno Setup update through the Windows `chronos-guard` service.
  static Future<ActionFeedback> runSilentUpdate({
    required String installerPath,
    required String manifestJson,
    required String signatureB64,
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      if (ChronosProfile.isDev) {
        return const ActionFeedback(
          success: false,
          message: ChronosProfile.devUnavailableMessage,
        );
      }
      final res = await _resolveWindowsServices(windowsServices).runSilentUpdateViaGuard(
        installerPath: installerPath,
        manifestJson: manifestJson,
        signatureB64: signatureB64,
      );
      return ActionFeedback(success: res.success, message: res.message);
    }
    return ActionFeedback(
      success: false,
      message: tr.atualizacaoServicoSoWindows,
    );
  }

  /// Tests replace the root-guard contract calls (they invoke `pkexec`).
  @visibleForTesting
  static Future<ActionFeedback> Function({required String mode, int? untilUtc})?
      applyAdminContractOverride;

  @visibleForTesting
  static Future<ActionFeedback> Function({required String authorization})?
      releaseAdminContractOverride;

  /// Reads the admin contract status from `chronos-guard` (Windows pipe or Linux CLI).
  static Future<({bool active, bool expired, String mode, int untilUtc, int remainingSeconds})>
      contractStatus({
    String? userOverride,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    bool? guardInstalledOverride,
    WindowsPlatformServices? windowsServices,
  }) async {
    const empty = (active: false, expired: false, mode: '', untilUtc: 0, remainingSeconds: 0);
    if (_isWindows) {
      if (ChronosProfile.isDev && windowsServices == null) {
        return empty;
      }
      final st = await _resolveWindowsServices(windowsServices)
          .getAdminContractStatus(user: userOverride);
      final mode = st.mode ?? '';
      final untilUtc = st.untilUtc ?? 0;
      final expired = !st.active &&
          mode.toUpperCase() == 'SELF_CONTROL' &&
          untilUtc > 0 &&
          st.remainingSeconds <= 0;
      return (
        active: st.active,
        expired: expired,
        mode: mode,
        untilUtc: untilUtc,
        remainingSeconds: st.remainingSeconds,
      );
    }
    if (!Platform.isLinux) return empty;
    final installed = guardInstalledOverride ?? File(guardBinary).existsSync();
    if (!installed) return empty;
    final user = userOverride ?? Platform.environment['USER'] ?? '';
    final runner = processRunner ?? Process.run;
    try {
      final res = await runner(guardBinary, [
        'contract-status',
        if (user.isNotEmpty) user,
      ]);
      if (res.exitCode != 0) return empty;
      final out = res.stdout.toString();
      String field(String key) =>
          RegExp('^$key=(.*)\$', multiLine: true).firstMatch(out)?.group(1)?.trim() ?? '';
      return (
        active: field('active') == '1',
        expired: field('expired') == '1',
        mode: field('mode'),
        untilUtc: int.tryParse(field('until_utc')) ?? 0,
        remainingSeconds: int.tryParse(field('remaining_seconds')) ?? 0,
      );
    } catch (_) {
      return empty;
    }
  }

  /// Applies the admin contract (Windows named pipe or Linux `pkexec chronos-guard contract-apply`)
  /// and also returns any pending forced-logoff countdown seconds on Windows.
  static Future<AdminContractApplyResult> applyAdminContractWithDetails({
    required String mode,
    int? untilUtc,
    String? userOverride,
    String? guardianToken,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    bool? guardInstalledOverride,
    bool? guardSupportsContractOverride,
    String? installedGuardScriptOverride,
    Future<ActionFeedback> Function()? upgradeGuardOverride,
    WindowsPlatformServices? windowsServices,
  }) async {
    final override = applyAdminContractOverride;
    if (override != null) {
      final fb = await override(mode: mode, untilUtc: untilUtc);
      return AdminContractApplyResult(
        feedback: fb,
        pendingLogoffSeconds:
            _isWindows && fb.success ? WindowsPlatformServices.contractLogoffDelaySeconds : null,
      );
    }
    if (_isWindows) {
      if (ChronosProfile.isDev) {
        return const AdminContractApplyResult(
          feedback: ActionFeedback(success: false, message: ChronosProfile.devUnavailableMessage),
        );
      }
      final normalizedMode = mode.toUpperCase() == 'PARENTAL' ? 'PARENTAL' : 'SELF_CONTROL';
      final cleanUntil = (untilUtc != null && untilUtc > 0) ? untilUtc : null;
      final cleanToken = guardianToken?.trim();
      if (normalizedMode == 'PARENTAL' && (cleanToken == null || cleanToken.isEmpty)) {
        return AdminContractApplyResult(
          feedback: ActionFeedback(success: false, message: tr.winTokenResponsavelObrigatorio),
        );
      }
      final res = await _resolveWindowsServices(windowsServices).applyAdminContract(
        mode: normalizedMode,
        untilUtc: cleanUntil,
        user: userOverride,
        guardianToken: (cleanToken != null && cleanToken.isNotEmpty) ? cleanToken : null,
      );
      return AdminContractApplyResult(
        feedback: ActionFeedback(success: res.success, message: res.message),
        pendingLogoffSeconds: res.pendingLogoffSeconds,
      );
    }
    if (!Platform.isLinux) {
      return AdminContractApplyResult(
        feedback: ActionFeedback(
          success: false,
          message: tr.contratoAdminSoLinuxWindows,
        ),
      );
    }
    if (ChronosProfile.isDev) {
      return const AdminContractApplyResult(
        feedback: ActionFeedback(success: false, message: ChronosProfile.devUnavailableMessage),
      );
    }
    final installed = guardInstalledOverride ?? File(guardBinary).existsSync();
    if (!installed) {
      return AdminContractApplyResult(
        feedback: ActionFeedback(success: false, message: tr.guardNaoInstaladoAtiveAProtecao),
      );
    }
    final user = userOverride ?? Platform.environment['USER'] ?? '';
    if (user.isEmpty) {
      return const AdminContractApplyResult(
        feedback: ActionFeedback(success: false, message: 'USER?'),
      );
    }
    final normalizedMode = mode.toUpperCase() == 'PARENTAL' ? 'PARENTAL' : 'SELF_CONTROL';
    final untilArg = (untilUtc != null && untilUtc > 0) ? '$untilUtc' : '0';

    var supportsContract = guardSupportsContractOverride ??
        (installedGuardScriptOverride == null && processRunner != null);
    if (guardSupportsContractOverride == null) {
      try {
        final binContent =
            installedGuardScriptOverride ?? File(guardBinary).readAsStringSync();
        if (installedGuardScriptOverride != null || processRunner == null) {
          supportsContract = guardScriptSupportsCurrentContract(binContent) &&
              (installedGuardScriptOverride != null ||
                  !_guardScriptDiffersFromBundled(binContent));
        }
      } catch (_) {}
    }
    if (!supportsContract) {
      final up = upgradeGuardOverride != null
          ? await upgradeGuardOverride()
          : await installViaPkexec(processRunner: processRunner);
      if (!up.success) return AdminContractApplyResult(feedback: up);
    }

    final runner = processRunner ?? Process.run;
    try {
      final res = await runner('pkexec', [
        guardBinary,
        'contract-apply',
        user,
        normalizedMode,
        untilArg,
      ]);
      if (res.exitCode == 0) {
        return AdminContractApplyResult(
          feedback: ActionFeedback(
            success: true,
            message: tr.contratoAdminAplicado,
          ),
        );
      }
      if (res.exitCode == 126 || res.exitCode == 127) {
        return AdminContractApplyResult(
          feedback: ActionFeedback(success: false, message: tr.autorizacaoCancelada),
        );
      }
      final err = res.stderr.toString().trim().replaceFirst('chronos-guard: ', '');
      return AdminContractApplyResult(
        feedback: ActionFeedback(
          success: false,
          message: err.isEmpty ? 'exit ${res.exitCode}' : err,
        ),
      );
    } catch (e) {
      return AdminContractApplyResult(
        feedback: ActionFeedback(success: false, message: '$e'),
      );
    }
  }

  /// Applies the admin contract (Windows named pipe or Linux `pkexec chronos-guard contract-apply`).
  /// Should ONLY be called after the user explicitly confirms in the Anti-Burla activation flow.
  static Future<ActionFeedback> applyAdminContract({
    required String mode,
    int? untilUtc,
    String? userOverride,
    String? guardianToken,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    bool? guardInstalledOverride,
    bool? guardSupportsContractOverride,
    String? installedGuardScriptOverride,
    Future<ActionFeedback> Function()? upgradeGuardOverride,
    WindowsPlatformServices? windowsServices,
  }) async {
    final res = await applyAdminContractWithDetails(
      mode: mode,
      untilUtc: untilUtc,
      userOverride: userOverride,
      guardianToken: guardianToken,
      processRunner: processRunner,
      guardInstalledOverride: guardInstalledOverride,
      guardSupportsContractOverride: guardSupportsContractOverride,
      installedGuardScriptOverride: installedGuardScriptOverride,
      upgradeGuardOverride: upgradeGuardOverride,
      windowsServices: windowsServices,
    );
    return res.feedback;
  }

  /// Releases the admin contract (Windows named pipe or Linux `pkexec chronos-guard contract-release`).
  static Future<ActionFeedback> releaseAdminContract({
    required String authorization,
    String? userOverride,
    String? guardianToken,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    bool? guardInstalledOverride,
    WindowsPlatformServices? windowsServices,
  }) async {
    final override = releaseAdminContractOverride;
    if (override != null) return override(authorization: authorization);
    if (_isWindows) {
      if (ChronosProfile.isDev) {
        return const ActionFeedback(success: false, message: ChronosProfile.devUnavailableMessage);
      }
      final cleanToken = guardianToken?.trim();
      final effectiveAuth = (cleanToken != null && cleanToken.isNotEmpty)
          ? 'guardian:$cleanToken'
          : authorization;
      final res = await _resolveWindowsServices(windowsServices).releaseAdminContract(
        authorization: effectiveAuth,
        user: userOverride,
      );
      return ActionFeedback(success: res.success, message: res.message);
    }
    if (!Platform.isLinux) {
      return ActionFeedback(
        success: false,
        message: tr.contratoAdminSoLinuxWindows,
      );
    }
    if (ChronosProfile.isDev) {
      return const ActionFeedback(success: false, message: ChronosProfile.devUnavailableMessage);
    }
    final installed = guardInstalledOverride ?? File(guardBinary).existsSync();
    if (!installed) {
      return ActionFeedback(success: false, message: tr.guardNaoInstaladoAtiveAProtecao);
    }
    final user = userOverride ?? Platform.environment['USER'] ?? '';
    if (user.isEmpty) {
      return const ActionFeedback(success: false, message: 'USER?');
    }
    final runner = processRunner ?? Process.run;
    try {
      final res = await runner('pkexec', [
        guardBinary,
        'contract-release',
        user,
        authorization,
      ]);
      if (res.exitCode == 0) {
        return const ActionFeedback(
          success: true,
          message: 'Contrato de administrador encerrado.',
        );
      }
      if (res.exitCode == 126 || res.exitCode == 127) {
        return ActionFeedback(success: false, message: tr.autorizacaoCancelada);
      }
      final err = res.stderr.toString().trim().replaceFirst('chronos-guard: ', '');
      return ActionFeedback(
        success: false,
        message: err.isEmpty ? 'exit ${res.exitCode}' : err,
      );
    } catch (e) {
      return ActionFeedback(success: false, message: '$e');
    }
  }

  /// Applies system-wide family DNS + browser SafeSearch policies through the root guard.
  /// Enabling/switching is passwordless (polkit); turning off asks for the admin password
  /// and is refused by the guard while anti-cheat is active.
  /// Returns null on success or an error message.
  /// Tests replace the root-guard call (it runs `pkexec`, which must never happen in a test).
  @visibleForTesting
  static Future<String?> Function({required String provider, required bool safeSearch})? applyFamilyDnsOverride;

  static Future<String?> applyFamilyDns({required String provider, required bool safeSearch}) async {
    final override = applyFamilyDnsOverride;
    if (override != null) return override(provider: provider, safeSearch: safeSearch);
    // R-02: o serviço do Windows ainda não altera o DNS; nunca devolver sucesso falso.
    if (_isWindows) return tr.dnsFamiliaIndisponivelWindows;
    if (ChronosProfile.isDev) return ChronosProfile.devUnavailableMessage;
    if (!File(guardBinary).existsSync()) {
      return tr.guardNaoInstaladoAtiveAProtecao;
    }
    final current = appliedFamilyDns();
    if (current.provider == provider && current.safeSearch == safeSearch) return null;
    try {
      final res = await Process.run('pkexec', [guardBinary, 'set-dns', provider, safeSearch ? '1' : '0']);
      if (res.exitCode == 0) return null;
      if (res.exitCode == 126) return tr.autorizacaoCancelada;
      final err = res.stderr.toString().trim();
      return err.isEmpty ? tr.falhaDnsCodigo('${res.exitCode}') : err;
    } catch (e) {
      return tr.falhaDns('$e');
    }
  }

  static String? _lastSignedXpiSeen;

  /// A newly Mozilla-signed XPI (scripts/sign-firefox.sh) is published to Firefox
  /// through the guard. One attempt per new file, so a failure never loops.
  static Future<void> syncNewSignedFirefoxXpi() async {
    if (_isWindows) return;
    if (ChronosProfile.isDev || !File(guardBinary).existsSync()) return;
    final home = Platform.environment['HOME'] ?? '';
    final signed = File('$home/.local/share/chronos/chronos-signed.xpi');
    if (!signed.existsSync()) return;
    final stamp = '${signed.lengthSync()}:${signed.lastModifiedSync().millisecondsSinceEpoch}';
    if (stamp == _lastSignedXpiSeen) return;
    _lastSignedXpiSeen = stamp;
    final sys = File('/usr/local/share/chronos/chronos.xpi');
    if (sys.existsSync() && sys.lengthSync() == signed.lengthSync()) return;
    await trySilentCrxUpdate();
  }

  /// Passwordlessly upgrades `/usr/local/share/chronos/chronos.crx` when permitted by polkit.
  static Future<bool> trySilentCrxUpdate() async {
    if (_isWindows) return false;
    if (ChronosProfile.isDev) return false;
    if (Platform.environment.containsKey('FLUTTER_TEST')) return false;
    if (!File(guardBinary).existsSync()) return false;

    final pkg = await ExtensionPackager.packageAll();
    if (!pkg.success || pkg.guardCrxPath == null) return false;

    final confFile = File('/usr/local/share/chronos/guard.conf');
    final sysCrx = File('/usr/local/share/chronos/chronos.crx');
    final guardSrc = File(pkg.guardCrxPath!);
    bool crxUpToDate = false;
    if (confFile.existsSync() && sysCrx.existsSync() && guardSrc.existsSync()) {
      try {
        final conf = confFile.readAsStringSync();
        // The Firefox XPI is published with the CRX: a newly signed XPI alone must
        // also trigger update-crx.
        final sysXpi = File('/usr/local/share/chronos/chronos.xpi');
        final guardXpi = File('${guardSrc.parent.path}/chronos.xpi');
        final xpiUpToDate = !guardXpi.existsSync() ||
            (sysXpi.existsSync() && sysXpi.lengthSync() == guardXpi.lengthSync());
        if (conf.contains('VERSION="${pkg.version}"') &&
            sysCrx.lengthSync() == guardSrc.lengthSync() &&
            xpiUpToDate) {
          crxUpToDate = true;
        }
      } catch (_) {}
    }

    if (!crxUpToDate) {
      BrowserExtensionGuard.markInstallStarted();
      final code = await _runPkexecWithTimeout([
        guardBinary,
        'update-crx',
        pkg.guardCrxPath!,
        pkg.version,
      ]);
      if (code != 0) return false;
    }

    // Only attempt passwordless update-ca if the installed guard binary supports it.
    try {
      final binContent = File(guardBinary).readAsStringSync();
      if (binContent.contains('update-ca)') && pkg.caCertPath != null && pkg.pacPath != null) {
        final sysCa = File('/usr/local/share/chronos/chronos-proxy-ca.crt');
        final sysPac = File('/usr/local/share/chronos/proxy.pac');
        final userCa = File(pkg.caCertPath!);
        final needsCaSync = !sysCa.existsSync() ||
            !sysPac.existsSync() ||
            (userCa.existsSync() && sysCa.readAsStringSync() != userCa.readAsStringSync());
        if (needsCaSync) {
          await _runPkexecWithTimeout([
            guardBinary,
            'update-ca',
            pkg.caCertPath!,
            pkg.pacPath!,
          ]);
        }
      }
    } catch (_) {}

    return true;
  }

  /// Rewrites user-local PAC files on Linux when Anti-Cheat is turned on or off.
  /// System PAC and browser policies are updated within <= 5 s by `chronos-guard watch` (root)
  /// without triggering a `pkexec` admin prompt.
  static Future<void> syncPacAndPoliciesOnAntiCheatChange({
    required bool antiCheatActive,
    String? homeOverride,
    bool? guardInstalledOverride,
    bool? isDevOverride,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
  }) async {
    if (_isWindows || Platform.isAndroid) return;
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    if (isDev) return;
    final inTestWithoutOverrides = Platform.environment.containsKey('FLUTTER_TEST') &&
        homeOverride == null &&
        processRunner == null;
    if (inTestWithoutOverrides) return;

    if (!Platform.environment.containsKey('FLUTTER_TEST') || homeOverride != null) {
      try {
        await ExtensionPackager.ensureProxyCaAndPac(
          homeDirOverride: homeOverride,
          antiCheatActiveOverride: antiCheatActive,
        );
      } catch (_) {}
    }
    // Intentionally do not invoke `pkexec chronos-guard apply` here:
    // `org.chronos.guard.run` uses `auth_admin_keep` and opens an admin password dialog.
    // `chronos-guard watch` (root) runs `cmd_apply` every 5 s.
  }

  /// Verifies Firefox Selective Proxy runtime health: CA cert sync, valid PAC target,
  /// and proxy listener availability on `127.0.0.1:4546`.
  static Future<({bool healthy, bool proxyReachable, bool caSynced, bool pacValid})>
      checkFirefoxProxyHealth({
    String? homeOverride,
    String? sysCaPathOverride,
    String? sysPacPathOverride,
    Future<bool> Function()? portProbe,
  }) async {
    final home = homeOverride ?? Platform.environment['HOME'] ?? '/tmp';
    final sysCa = File(sysCaPathOverride ?? '/usr/local/share/chronos/chronos-proxy-ca.crt');
    final sysPac = File(sysPacPathOverride ?? '/usr/local/share/chronos/proxy.pac');
    final userCa = File('$home/.local/share/chronos/ca/chronos-proxy-ca.crt');

    bool caSynced = sysCa.existsSync();
    if (caSynced && userCa.existsSync()) {
      try {
        caSynced = sysCa.readAsStringSync() == userCa.readAsStringSync();
      } catch (_) {
        caSynced = false;
      }
    }

    bool pacValid = false;
    if (sysPac.existsSync()) {
      try {
        final pacContent = sysPac.readAsStringSync();
        pacValid = pacContent.contains('127.0.0.1:4546');
      } catch (_) {}
    }

    bool proxyReachable = false;
    if (portProbe != null) {
      proxyReachable = await portProbe();
    } else {
      try {
        final sock = await Socket.connect(
          '127.0.0.1',
          4546,
          timeout: const Duration(milliseconds: 250),
        );
        sock.destroy();
        proxyReachable = true;
      } catch (_) {
        proxyReachable = false;
      }
    }

    return (
      healthy: caSynced && pacValid && proxyReachable,
      proxyReachable: proxyReachable,
      caSynced: caSynced,
      pacValid: pacValid,
    );
  }

  static String getInstallCliCommand() {
    if (_isWindows) return '';
    final user = Platform.environment['USER'] ?? 'dwu';
    return 'sudo $stagingDir/install-guard.sh $user $stagingDir';
  }

  static Future<bool> launchInstallerInTerminal() async {
    if (_isWindows || ChronosProfile.isDev) return false;
    await prepareStaging();
    final user = Platform.environment['USER'] ?? 'dwu';
    final shellCmd = '''
echo "=========================================================="
echo "  CHRONOS GUARD - Proteção Permanente & Proxy Focus"
echo "=========================================================="
echo "Configurando políticas de navegadores, CRX3, CA local e PAC..."
echo ""
sudo $stagingDir/install-guard.sh $user $stagingDir || pkexec $stagingDir/install-guard.sh $user $stagingDir
EXIT=\$?
echo ""
if [ "\$EXIT" -eq 0 ]; then
  echo "✅ Concluído com sucesso! Feche e reabra os navegadores se necessário."
else
  echo "❌ Falha (código \$EXIT). Execute manualmente: sudo $stagingDir/install-guard.sh"
fi
echo ""
read -rp "Pressione ENTER para fechar..."
''';

    final terminals = [
      'xdg-terminal-exec',
      'ghostty',
      'kitty',
      'alacritty',
      'foot',
      'gnome-terminal',
      'konsole',
      'xfce4-terminal',
      'xterm',
    ];

    for (final term in terminals) {
      final whichRes = await Process.run('which', [term]);
      if (whichRes.exitCode != 0) continue;

      try {
        if (term == 'gnome-terminal') {
          await Process.start(term, ['--', 'bash', '-c', shellCmd], mode: ProcessStartMode.detached);
        } else if (term == 'ghostty' || term == 'kitty' || term == 'alacritty' || term == 'xdg-terminal-exec') {
          await Process.start(term, ['-e', 'bash', '-c', shellCmd], mode: ProcessStartMode.detached);
        } else {
          await Process.start(term, ['-e', 'bash', '-c', shellCmd], mode: ProcessStartMode.detached);
        }
        return true;
      } catch (_) {}
    }

    return false;
  }

  @visibleForTesting
  static String? lastPolicyError;

  /// Searches for the Mozilla-signed Firefox XPI on Windows:
  /// 1. Guard data directory (`%ProgramData%\Chronos\chronos-signed.xpi` / `chronos.xpi`)
  /// 2. App bundle directory (`<app>\data\chronos_assets\chronos_extension_firefox\signed.xpi`,
  ///    `<app>\data\flutter_assets\chronos_extension_firefox\signed.xpi`, or
  ///    `<app>\chronos_extension_firefox\signed.xpi`).
  static String? resolveSignedFirefoxXpiPath({
    String? guardDataDirOverride,
    String? appDirOverride,
    String? executablePathOverride,
  }) {
    final envProgramData = Platform.environment['CHRONOS_PROGRAM_DATA_DIR']?.trim();
    final guardDir = (guardDataDirOverride != null && guardDataDirOverride.isNotEmpty)
        ? guardDataDirOverride
        : ((envProgramData != null && envProgramData.isNotEmpty)
            ? envProgramData
            : WindowsPlatformServices.joinPath(
                Platform.environment['ProgramData'] ?? r'C:\ProgramData',
                'Chronos',
              ));
    final exeDir = (appDirOverride != null && appDirOverride.isNotEmpty)
        ? appDirOverride
        : File(executablePathOverride ?? Platform.resolvedExecutable).parent.path;

    final candidates = <String>[
      WindowsPlatformServices.joinPath(guardDir, 'chronos-signed.xpi'),
      WindowsPlatformServices.joinPath(guardDir, 'chronos.xpi'),
      WindowsPlatformServices.joinPath(
        WindowsPlatformServices.joinPath(
          WindowsPlatformServices.joinPath(exeDir, 'data'),
          'chronos_assets',
        ),
        WindowsPlatformServices.joinPath('chronos_extension_firefox', 'signed.xpi'),
      ),
      WindowsPlatformServices.joinPath(
        WindowsPlatformServices.joinPath(
          WindowsPlatformServices.joinPath(exeDir, 'data'),
          'flutter_assets',
        ),
        WindowsPlatformServices.joinPath('chronos_extension_firefox', 'signed.xpi'),
      ),
      WindowsPlatformServices.joinPath(
        exeDir,
        WindowsPlatformServices.joinPath('chronos_extension_firefox', 'signed.xpi'),
      ),
    ];

    if (appDirOverride == null || appDirOverride.isEmpty) {
      final root = ExtensionPackager.findProjectRoot(
        executablePathOverride: executablePathOverride,
      );
      if (root != null && root.isNotEmpty) {
        candidates.add(
          WindowsPlatformServices.joinPath(
            root,
            WindowsPlatformServices.joinPath('chronos_extension_firefox', 'signed.xpi'),
          ),
        );
      }
    }

    for (final path in candidates) {
      if (File(path).existsSync()) {
        return path;
      }
    }
    return null;
  }

  static Future<ActionFeedback> applyPoliciesIfInstalledWithResult({
    WindowsPlatformServices? windowsServices,
    @visibleForTesting String? guardDataDirOverride,
    @visibleForTesting String? appDirOverride,
    @visibleForTesting bool? isDevOverride,
    @visibleForTesting Map<String, String>? envOverride,
    @visibleForTesting bool? isWindowsOverride,
  }) async {
    if (!ChronosProfile.shouldDevApplyPolicies(
      isDevOverride: isDevOverride,
      env: envOverride,
    )) {
      lastPolicyError = ChronosProfile.devUnavailableMessage;
      return const ActionFeedback(
        success: false,
        message: ChronosProfile.devUnavailableMessage,
      );
    }
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      final win = _resolveWindowsServices(windowsServices);
      // W-STORE-FORCELIST (decisão do usuário 03/12 e 18/12): a extensão não está nas lojas; a política de loja tomava o ID e a
      // cópia sem pacote não carregava. Só APAGA a nossa entrada antiga (terceiros ficam).
      final storeRes = await win.applyStoreExtensions(
        chrome: true,
        edge: true,
        remove: true,
      );
      final browsers = await win.detectInstalledBrowsers();
      final ffDirs = browsers
          .where((b) => b.family == 'firefox')
          .map((b) => b.executable)
          .where((e) => e.isNotEmpty)
          .toList();
      if (ffDirs.isNotEmpty) {
        final xpiPath = resolveSignedFirefoxXpiPath(
          guardDataDirOverride: guardDataDirOverride,
          appDirOverride: appDirOverride,
        );
        if (xpiPath == null) {
          final msg = tr.winFirefoxExtensaoAssinadaAusente;
          lastPolicyError = msg;
          return ActionFeedback(success: false, message: msg);
        }
        var blockPrivate = true;
        try {
          blockPrivate = getPrivateBrowsingBlock();
        } catch (_) {}
        final ffRes = await win.applyFirefoxPolicy(
          installDirs: ffDirs,
          xpiPath: xpiPath,
          blockPrivateBrowsing: blockPrivate,
        );
        if (!ffRes.success) {
          lastPolicyError = ffRes.message;
          return ActionFeedback(success: false, message: ffRes.message);
        }
      }
      var blockPrivate = true;
      var blockGuest = true;
      try {
        blockPrivate = getPrivateBrowsingBlock();
      } catch (_) {}
      try {
        blockGuest = getGuestModeBlock();
      } catch (_) {}
      final incRes = await win.setIncognito(blockPrivate);
      final guestRes = await win.setGuest(blockGuest);
      if (!storeRes.success) {
        lastPolicyError = storeRes.message;
        return ActionFeedback(success: false, message: storeRes.message);
      }
      if (!incRes.success) {
        lastPolicyError = incRes.message;
        return ActionFeedback(success: false, message: incRes.message);
      }
      if (!guestRes.success) {
        lastPolicyError = guestRes.message;
        return ActionFeedback(success: false, message: guestRes.message);
      }
      lastPolicyError = null;
      return ActionFeedback(
        success: true,
        message: tr.winNavegadoresConfiguradosGuard,
      );
    }
    if (!File(guardBinary).existsSync()) {
      lastPolicyError = tr.guardNaoInstaladoAtiveAProtecao;
      return ActionFeedback(
        success: false,
        message: tr.guardNaoInstaladoAtiveAProtecao,
      );
    }
    try {
      await trySilentCrxUpdate();
      final res = await Process.run('pkexec', ['--disable-internal-agent', guardBinary, 'apply']);
      if (res.exitCode == 0) {
        lastPolicyError = null;
        return ActionFeedback(success: true, message: tr.guardInstaladoPoliticas);
      }
      final fallback = await Process.run('pkexec', [guardBinary, 'apply']);
      if (fallback.exitCode == 0) {
        lastPolicyError = null;
        return ActionFeedback(success: true, message: tr.guardInstaladoPoliticas);
      }
      final err = fallback.stderr.toString().trim();
      final msg = err.isNotEmpty ? err : tr.falhaAoReAplicarPoliticas;
      lastPolicyError = msg;
      return ActionFeedback(success: false, message: msg);
    } catch (e) {
      final msg = tr.erroIniciarPkexec('$e');
      lastPolicyError = msg;
      return ActionFeedback(success: false, message: msg);
    }
  }

  static Future<bool> applyPoliciesIfInstalled({
    WindowsPlatformServices? windowsServices,
    @visibleForTesting String? guardDataDirOverride,
    @visibleForTesting String? appDirOverride,
    @visibleForTesting bool? isDevOverride,
    @visibleForTesting Map<String, String>? envOverride,
    @visibleForTesting bool? isWindowsOverride,
  }) async {
    final res = await applyPoliciesIfInstalledWithResult(
      windowsServices: windowsServices,
      guardDataDirOverride: guardDataDirOverride,
      appDirOverride: appDirOverride,
      isDevOverride: isDevOverride,
      envOverride: envOverride,
      isWindowsOverride: isWindowsOverride,
    );
    return res.success;
  }

  /// Stages Guard artifacts and requests 1-click graphical elevation (`pkexec`)
  /// to install/upgrade system-wide browser policies and `chronos-guard.service`.
  static Future<ActionFeedback> installViaPkexec({
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    String? stagingDirOverride,
    String? homeOverride,
    String? projectRootOverride,
    bool skipPrepareForTest = false,
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      final res = await applyPoliciesIfInstalledWithResult(windowsServices: windowsServices);
      if (res.success) return res;
      return ActionFeedback(
        success: false,
        message: res.message.isNotEmpty ? res.message : tr.winContratoAdminGuardAusente,
      );
    }
    if (ChronosProfile.isDev) return const ActionFeedback(success: false, message: ChronosProfile.devUnavailableMessage);
    final targetStaging = skipPrepareForTest
        ? (stagingDirOverride ?? stagingDir)
        : await prepareStaging(
            stagingDirOverride: stagingDirOverride,
            homeOverride: homeOverride,
            projectRootOverride: projectRootOverride,
          );

    final installScript = File('$targetStaging/install-guard.sh');
    if (!installScript.existsSync()) {
      return ActionFeedback(
        success: false,
        message: tr.installGuardNaoEncontrado,
      );
    }

    final user = Platform.environment['USER'] ?? 'dwu';
    final runner = processRunner ?? Process.run;
    try {
      final res = await runner('pkexec', [
        'bash',
        installScript.path,
        user,
        targetStaging,
      ]);
      if (res.exitCode == 0) {
        if (!Platform.environment.containsKey('FLUTTER_TEST')) {
          try {
            await onLinuxGuardInstalled?.call();
          } catch (_) {}
        }
        return ActionFeedback(
          success: true,
          message:
              tr.guardInstaladoPoliticas,
        );
      }
      final err = res.stderr.toString().trim();
      if (res.exitCode == 126) {
        return ActionFeedback(
          success: false,
          message: tr.autenticacaoCancelada,
        );
      }
      if (res.exitCode == 127) {
        return ActionFeedback(
          success: false,
          message:
              tr.polkitIndisponivel,
        );
      }
      return ActionFeedback(
        success: false,
        message: err.isNotEmpty
            ? tr.falhaPkexec(err)
            : tr.falhaInstalarGuard('${res.exitCode}'),
      );
    } catch (e) {
      return ActionFeedback(
        success: false,
        message: tr.erroIniciarPkexec('$e'),
      );
    }
  }

  /// Unified 1-click flow:
  /// 1. Packages bundled extensions/CA/PAC and prepares browser descriptors (Linux) or
  ///    applies Chrome/Edge store policies + Firefox policy via named pipe (Windows).
  /// 2. Ensures Chronos Guard policies are applied cleanly.
  /// 3. Reports any open Chromium-family browsers still awaiting user-confirmed restart.
  static Future<UnifiedBrowserSetupResult> installAndProtectAllBrowsers({
    bool isAntiCheatActive = false,
    String? homeOverride,
    Future<ProcessResult> Function(String exe, List<String> args)? pkexecRunner,
    WindowsPlatformServices? windowsServices,
    bool? isWindowsOverride,
  }) async {
    final effectiveIsWindows = isWindowsOverride ?? (windowsServices != null) || _isWindows;
    if (effectiveIsWindows) {
      final win = _resolveWindowsServices(windowsServices);
      final browsers = await win.detectInstalledBrowsers(
        homeOverride: homeOverride,
        skipBinaryCheckForTest: homeOverride != null,
      );

      var unpackedPath = '';
      if (Platform.isWindows || homeOverride != null) {
        try {
          final res = await ExtensionPackager.prepareUnpackedExtension(
            homeDirOverride: homeOverride,
            isWindowsOverride: true,
          );
          if (res.success) unpackedPath = res.unpackedDir;
        } catch (_) {}
      }

      if (!ChronosProfile.shouldDevApplyPolicies()) {
        final emptyGuard = await checkStatus(windowsServices: win);
        return UnifiedBrowserSetupResult(
          success: false,
          message: tr.winModoDevInstaleManualmente,
          installReport: BrowserInstallResult(
            success: false,
            browsers: browsers,
            extensionPath: unpackedPath,
            extensionId: WindowsPlatformServices.chromeStoreExtensionId,
            message: tr.winModoDevInstaleManualmente,
          ),
          guardStatus: emptyGuard,
          polkitUnavailableOrCancelled: false,
        );
      }
      // W-STORE-FORCELIST (decisão do usuário 03/12 e 18/12): a extensão não está nas lojas; a política de loja tomava o ID e a
      // cópia sem pacote não carregava. Só APAGA a nossa entrada antiga (terceiros ficam).
      final storeRes = await win.applyStoreExtensions(
        chrome: true,
        edge: true,
        remove: true,
      );
      final ffDirs = browsers
          .where((b) => b.family == 'firefox')
          .map((b) => b.executable)
          .where((e) => e.isNotEmpty)
          .toList();
      var ffOk = true;
      var ffMsg = '';
      if (ffDirs.isNotEmpty) {
        var blockPrivate = true;
        try {
          blockPrivate = getPrivateBrowsingBlock();
        } catch (_) {}
        final xpiPath = resolveSignedFirefoxXpiPath();
        final ffRes = await win.applyFirefoxPolicy(
          installDirs: ffDirs,
          xpiPath: xpiPath,
          blockPrivateBrowsing: blockPrivate,
        );
        ffOk = ffRes.success;
        if (!ffOk) {
          ffMsg = ffRes.message.contains('missing signed Firefox XPI')
              ? tr.winFirefoxExtensaoAssinadaAusente
              : ffRes.message;
        }
      }

      var blockPrivate = true;
      var blockGuest = true;
      try {
        blockPrivate = getPrivateBrowsingBlock();
      } catch (_) {}
      try {
        blockGuest = getGuestModeBlock();
      } catch (_) {}
      final incRes = await win.setIncognito(blockPrivate);
      final guestRes = await win.setGuest(blockGuest);

      final guard = await checkStatus(windowsServices: win);
      final ok = storeRes.success && ffOk && incRes.success && guestRes.success;
      final errDetail = !storeRes.success
          ? storeRes.message
          : (!ffOk
              ? ffMsg
              : (!incRes.success ? incRes.message : guestRes.message));
      final summary = ok
          ? tr.winNavegadoresConfiguradosGuard
          : tr.winFalhaComunicacaoServico(errDetail);

      return UnifiedBrowserSetupResult(
        success: ok,
        message: summary,
        installReport: BrowserInstallResult(
          success: ok,
          browsers: browsers,
          extensionPath: unpackedPath,
          extensionId: WindowsPlatformServices.chromeStoreExtensionId,
          message: summary,
        ),
        guardStatus: guard,
        openPendingChromiumBrowsers: const [],
        polkitUnavailableOrCancelled: false,
      );
    }

    final installReport = await BrowserExtensionInstaller.installAll(
      isAntiCheatActive: isAntiCheatActive,
      forceMandatory: true,
      homeOverride: homeOverride,
    );

    if (homeOverride != null) {
      final guard = await checkStatus();
      final pending = await BrowserExtensionInstaller.findOpenPendingChromiumBrowsers(
        homeOverride: homeOverride,
      );
      return UnifiedBrowserSetupResult(
        success: installReport.success,
        message: installReport.message,
        installReport: installReport,
        guardStatus: guard,
        openPendingChromiumBrowsers: pending,
      );
    }

    var guard = await checkStatus();
    var guardMsg = '';
    var guardOk = guard.isFullyActive;
    var polkitBlocked = false;

    if (guard.isInstalled && !guard.isGuardOutdated) {
      final applied = await applyPoliciesIfInstalled();
      if (applied) {
        guardOk = true;
      } else {
        final fb = await installViaPkexec(processRunner: pkexecRunner);
        guardOk = fb.success;
        guardMsg = fb.message;
        polkitBlocked = !fb.success && guardMsg.contains('Polkit');
      }
    } else {
      final fb = await installViaPkexec(processRunner: pkexecRunner);
      guardOk = fb.success;
      guardMsg = fb.message;
      polkitBlocked = !fb.success &&
          (guardMsg.contains('Polkit') || guardMsg.contains('cancelada'));
    }

    guard = await checkStatus();
    final pendingOpen =
        await BrowserExtensionInstaller.findOpenPendingChromiumBrowsers();

    final summary = guardOk
        ? (pendingOpen.isEmpty
            ? tr.navegadoresConfiguradosGuard
            : tr.politicasAplicadasConfirmeReinicio(pendingOpen.map((b) => b.name).join(', ')))
        : (guardMsg.isNotEmpty ? guardMsg : installReport.message);

    return UnifiedBrowserSetupResult(
      success: installReport.success && guardOk,
      message: summary,
      installReport: installReport,
      guardStatus: guard,
      openPendingChromiumBrowsers: pendingOpen,
      polkitUnavailableOrCancelled: polkitBlocked,
    );
  }

  /// Verifies Anti-Burla is inactive before removing system-level browser policies via
  /// `chronos-guard` (Windows named pipe or Linux `pkexec chronos-guard uninstall`)
  /// and cleaning user-level browser extension descriptors/profiles.
  static Future<ActionFeedback> verifyAntiCheatAndUninstall({
    Future<AntiCheatStateDto> Function()? antiCheatProvider,
    Future<ProcessResult> Function(String exe, List<String> args)? processRunner,
    bool? guardInstalledOverride,
    String? homeOverride,
    WindowsPlatformServices? windowsServices,
  }) async {
    if (ChronosProfile.isDev) return const ActionFeedback(success: true, message: ChronosProfile.devUnavailableMessage);
    final ac = await (antiCheatProvider ?? getAntiCheatState)();
    if (ac.isActive) {
      return ActionFeedback(
        success: false,
        message: ac.mode == 'NUKE'
            ? tr.remocaoBloqueadaNuke
            : tr.remocaoBloqueadaAntiBurla,
      );
    }

    if (_isWindows) {
      final win = _resolveWindowsServices(windowsServices);
      final hostsRes = await win.applyHosts(const []);
      if (!hostsRes.success) {
        return ActionFeedback(success: false, message: hostsRes.message);
      }
      final ffRes = await win.applyFirefoxPolicy(remove: true);
      if (!ffRes.success) {
        return ActionFeedback(success: false, message: ffRes.message);
      }
      final storeRes = await win.applyStoreExtensions(
        chrome: true,
        edge: true,
        remove: true,
      );
      if (!storeRes.success) {
        return ActionFeedback(success: false, message: storeRes.message);
      }
      final incRes = await win.setIncognito(false);
      if (!incRes.success) {
        return ActionFeedback(success: false, message: incRes.message);
      }
      final guestRes = await win.setGuest(false);
      if (!guestRes.success) {
        return ActionFeedback(success: false, message: guestRes.message);
      }
      return ActionFeedback(
        success: true,
        message: tr.guardRemovido,
      );
    }

    final hasGuard = guardInstalledOverride ?? File(guardBinary).existsSync();
    if (!hasGuard) {
      await BrowserExtensionInstaller.removeExtensionFromUserBrowsers(
        homeOverride: homeOverride,
      );
      return ActionFeedback(
        success: true,
        message: tr.nenhumGuardLimpeza,
      );
    }

    final runner = processRunner ?? Process.run;
    try {
      var res = await runner('pkexec', ['--disable-internal-agent', guardBinary, 'uninstall']);
      if (res.exitCode != 0 && processRunner == null) {
        res = await runner('pkexec', [guardBinary, 'uninstall']);
      }
      if (res.exitCode == 0) {
        await BrowserExtensionInstaller.removeExtensionFromUserBrowsers(
          homeOverride: homeOverride,
        );
        return ActionFeedback(
          success: true,
          message: tr.guardRemovido,
        );
      }
      final err = res.stderr.toString().trim();
      return ActionFeedback(
        success: false,
        message: err.isNotEmpty
            ? tr.falhaRemoverGuard(err)
            : tr.autenticacaoCanceladaCodigo('${res.exitCode}'),
      );
    } catch (e) {
      return ActionFeedback(
        success: false,
        message: tr.erroDesinstalarGuard('$e'),
      );
    }
  }
}
