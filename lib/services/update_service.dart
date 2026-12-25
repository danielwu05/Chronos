import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:path_provider/path_provider.dart';

import '../platform/android_platform_services.dart';
import '../src/rust/api/updater.dart';
import 'app_profile.dart';
import 'app_version.dart';
import 'chronos_guard_service.dart';

/// A newer, signature-verified release with a package for this platform.
class UpdateInfo {
  final String version;
  final String notes;
  final String archiveName;
  final String archiveUrl;
  final String archiveSha256;
  final int archiveSize;
  final String guardSha256;
  final List<int>? manifestBytes;
  final String? signatureB64;

  /// Page of this release on GitHub.
  final String pageUrl;

  /// Only a package whose hash is in the signed manifest is installed; otherwise the app just offers the page.
  bool get canInstall => archiveSha256.isNotEmpty;

  const UpdateInfo({
    required this.version,
    required this.notes,
    required this.archiveName,
    required this.archiveUrl,
    required this.archiveSha256,
    required this.archiveSize,
    required this.guardSha256,
    this.manifestBytes,
    this.signatureB64,
    this.pageUrl = '',
  });
}

/// [upToDate] is only true when a signed manifest said so: no [info] alone also means offline, invalid or no package.
typedef UpdateCheck = ({UpdateInfo? info, bool upToDate});

enum UpdateStage { downloading, verifying, installing, guard, restarting }

typedef UpdateProgress = void Function(UpdateStage stage, double? fraction);
typedef ManifestVerifier = Future<ReleaseManifestDto> Function(List<int> manifest, String signatureB64);
typedef FileHasher = Future<String> Function(String path);
typedef VersionComparer = int Function(String a, String b);
typedef WindowsInstaller = Future<({bool success, String message})> Function(
    String installerPath, String manifestJson, String signatureB64);
typedef ApkInstaller = Future<bool> Function(String apkPath);
typedef PkexecRunner = Future<ProcessResult> Function(String exe, List<String> args);

/// Checks GitHub Releases for signed Chronos updates and installs them:
/// - Linux: into `~/.local/share/chronos/app/versions/X.Y.Z`, switching the `current` symlink atomically
///   (or `/usr/local/lib/chronos/bundle` via `pkexec chronos-guard update-app` when Guard is installed);
/// - Windows: the `chronos-guard` service checks the Setup again and runs it, so it works without an administrator;
/// - Android: opens the system installer with the APK.
class UpdateService {
  /// Key of this platform's package in the signed manifest; `null` = Chronos publishes nothing for it.
  static String? platformKeyFor(String os) => switch (os) {
        'linux' => 'linux-x64',
        'windows' => 'windows-x64',
        'android' => androidPlatformKey,
        _ => null,
      };
  static const String androidPlatformKey = 'android-apk';
  static const String manifestAssetName = 'latest.json';
  static const String signatureAssetName = 'latest.json.sig';
  static const int keepVersions = 2;

  final String apiBase;
  final String repository;
  final String currentVersion;
  final String installRoot;
  final String guardBinaryPath;
  final bool? guardInstalledOverride;
  final bool? isDevOverride;
  final ManifestVerifier verifyManifest;
  final FileHasher hashFile;
  final VersionComparer compare;
  final PkexecRunner? pkexecRunner;
  final WindowsInstaller windowsInstaller;
  final ApkInstaller apkInstaller;
  final String? downloadRootOverride;
  final Duration timeout;
  final String? platformKey;

  UpdateService({
    this.apiBase = 'https://api.github.com',
    this.repository = updateRepository,
    String? currentVersionOverride,
    String? installRootOverride,
    this.guardBinaryPath = ChronosGuardService.guardBinary,
    this.guardInstalledOverride,
    this.isDevOverride,
    String? osOverride,
    ManifestVerifier? verifier,
    FileHasher? hasher,
    VersionComparer? comparer,
    this.pkexecRunner,
    WindowsInstaller? windowsInstaller,
    ApkInstaller? apkInstaller,
    this.downloadRootOverride,
    this.timeout = const Duration(seconds: 8),
  })  : currentVersion = currentVersionOverride ?? appVersion,
        installRoot = installRootOverride ?? installRootFor(),
        platformKey = platformKeyFor(osOverride ?? Platform.operatingSystem),
        verifyManifest = verifier ??
            ((m, s) => verifyReleaseManifest(manifestJson: m, signatureB64: s)),
        windowsInstaller = windowsInstaller ?? _installWithGuardService,
        apkInstaller = apkInstaller ?? AndroidPlatformServices().installApk,
        hashFile = hasher ?? ((p) => sha256File(path: p)),
        compare = comparer ?? ((a, b) => compareVersions(a: a, b: b));

  static Future<({bool success, String message})> _installWithGuardService(
      String installerPath, String manifestJson, String signatureB64) async {
    final res = await ChronosGuardService.runSilentUpdate(
      installerPath: installerPath,
      manifestJson: manifestJson,
      signatureB64: signatureB64,
    );
    return (success: res.success, message: res.message);
  }

  bool get _useGuardBundle {
    final isDev = isDevOverride ?? ChronosProfile.isDev;
    if (isDev) return false;
    return guardInstalledOverride ?? File(guardBinaryPath).existsSync();
  }

  HttpClient _client() => HttpClient()
    ..connectionTimeout = timeout
    ..userAgent = 'Chronos-Updater/$currentVersion';

  Future<List<int>> _getBytes(String url, {Map<String, String>? headers}) async {
    final client = _client();
    try {
      final req = await client.getUrl(Uri.parse(url)).timeout(timeout);
      headers?.forEach(req.headers.set);
      final res = await req.close().timeout(timeout);
      if (res.statusCode != 200) {
        await res.drain<void>();
        throw HttpException('HTTP ${res.statusCode} em $url');
      }
      final builder = BytesBuilder(copy: false);
      await for (final chunk in res.timeout(timeout)) {
        builder.add(chunk);
      }
      return builder.takeBytes();
    } finally {
      client.close(force: true);
    }
  }

  static Map<String, String> _assetUrls(Map release) => Map.fromEntries((release['assets'] as List? ?? const [])
      .whereType<Map>()
      .map((a) => MapEntry(a['name']?.toString() ?? '', a['browser_download_url']?.toString() ?? ''))
      .where((e) => e.key.isNotEmpty && e.value.isNotEmpty));

  static String _tagVersion(Map release) =>
      (release['tag_name']?.toString() ?? '').replaceFirst(RegExp(r'^v'), '');

  Future<Object?> _getApi(String path) async => jsonDecode(utf8.decode(await _getBytes(
        '$apiBase/repos/$repository/$path',
        headers: {'Accept': 'application/vnd.github+json'},
      )));

  /// GitHub's `releases/latest` never returns a pre-release. That is right for who runs a stable version, but an
  /// `-rc.N` would never hear about the next rc: it reads the list and takes the highest version, rc or final.
  Future<Map?> _newestRelease() async {
    if (!currentVersion.contains('-rc.')) {
      final release = await _getApi('releases/latest');
      if (release is! Map || release['draft'] == true || release['prerelease'] == true) return null;
      return release;
    }
    final list = await _getApi('releases?per_page=30');
    if (list is! List) return null;
    Map? best;
    for (final release in list.whereType<Map>()) {
      if (release['draft'] == true) continue;
      final urls = _assetUrls(release);
      if (!urls.containsKey(manifestAssetName) || !urls.containsKey(signatureAssetName)) continue;
      if (best == null || compare(_tagVersion(release), _tagVersion(best)) > 0) best = release;
    }
    return best;
  }

  /// Returns the newest signature-verified release (see [_newestRelease]) when it is newer than
  /// [currentVersion]; `null` when up to date, offline, the release is invalid, or it has no package for this platform.
  Future<UpdateInfo?> checkForUpdate() async => (await check()).info;

  Future<UpdateCheck> check() async {
    const unknown = (info: null, upToDate: false);
    if (platformKey == null) return unknown;
    try {
      final release = await _newestRelease();
      if (release == null) return unknown;
      final urls = _assetUrls(release);
      final manifestUrl = urls[manifestAssetName];
      final sigUrl = urls[signatureAssetName];
      if (manifestUrl == null || sigUrl == null) return unknown;

      final manifestBytes = await _getBytes(manifestUrl);
      final signature = utf8.decode(await _getBytes(sigUrl)).trim();
      final manifest = await verifyManifest(manifestBytes, signature);

      final tag = _tagVersion(release);
      if (tag.isNotEmpty && compare(tag, manifest.version) != 0) return unknown;
      if (compare(manifest.version, currentVersion) <= 0) return (info: null, upToDate: true);

      var asset = manifest.assets.where((a) => a.platform == platformKey).firstOrNull;
      if (asset == null && platformKey == androidPlatformKey) {
        // Up to 1.3.1-rc.2 the APK was published without its hash in the manifest: page only.
        asset = ReleaseAssetDto(
          platform: androidPlatformKey,
          name: 'chronos-android-${manifest.version}.apk',
          sha256: '',
          size: 0,
        );
      }
      if (asset == null) return unknown;
      final archiveUrl = urls[asset.name];
      if (archiveUrl == null) return unknown;

      final info = UpdateInfo(
        version: manifest.version,
        notes: manifest.notes.isNotEmpty ? manifest.notes : (release['body']?.toString() ?? ''),
        archiveName: asset.name,
        archiveUrl: archiveUrl,
        archiveSha256: asset.sha256,
        archiveSize: asset.size.toInt(),
        guardSha256: manifest.guardSha256,
        manifestBytes: manifestBytes,
        signatureB64: signature,
        // Built here, not taken from the unsigned API answer.
        pageUrl: 'https://github.com/$repository/releases/tag/v${manifest.version}',
      );
      return (info: info, upToDate: false);
    } catch (_) {
      return unknown;
    }
  }

  String get currentLinkPath => '$installRoot/current';
  String versionDir(String version) => '$installRoot/versions/$version';

  /// Linux keeps the package beside the installed versions; the others use a temporary folder, emptied first because
  /// nobody cleans it after the installer replaces the app.
  Future<Directory> _downloadDir() async {
    if (platformKey == 'linux-x64') return Directory('$installRoot/.download').create(recursive: true);
    final root = downloadRootOverride ??
        (platformKey == androidPlatformKey ? await getTemporaryDirectory() : Directory.systemTemp).path;
    final dir = Directory('$root${Platform.pathSeparator}chronos-update');
    if (dir.existsSync()) dir.deleteSync(recursive: true);
    return dir.create(recursive: true);
  }

  Future<String> _download(UpdateInfo info, UpdateProgress onProgress) async {
    final dlDir = await _downloadDir();
    final target = File('${dlDir.path}${Platform.pathSeparator}${info.archiveName}');
    final part = File('${target.path}.part');
    final client = _client();
    try {
      final req = await client.getUrl(Uri.parse(info.archiveUrl)).timeout(timeout);
      final res = await req.close().timeout(timeout);
      if (res.statusCode != 200) {
        await res.drain<void>();
        throw HttpException(tr.falhaBaixarAtualizacao('${res.statusCode}'));
      }
      final total = info.archiveSize > 0 ? info.archiveSize : res.contentLength;
      final sink = part.openWrite();
      var received = 0;
      try {
        await for (final chunk in res.timeout(const Duration(seconds: 60))) {
          sink.add(chunk);
          received += chunk.length;
          onProgress(UpdateStage.downloading, total > 0 ? (received / total).clamp(0, 1).toDouble() : null);
        }
      } finally {
        await sink.close();
      }
    } finally {
      client.close(force: true);
    }
    if (target.existsSync()) target.deleteSync();
    part.renameSync(target.path);
    return target.path;
  }

  /// Downloads, verifies and activates [info]. Throws on any failure; the `current`
  /// symlink only moves after the new version is fully extracted and validated.
  /// Returns the path of the new `chronos_app` executable to start, or `null` when an installer outside the app took
  /// over (Windows Setup, Android installer).
  Future<String?> downloadAndInstall(UpdateInfo info, UpdateProgress onProgress) async {
    if (!info.canInstall) throw UnsupportedError('Versão ${info.version} sem pacote assinado para $platformKey');
    onProgress(UpdateStage.downloading, 0);
    final archive = await _download(info, onProgress);

    onProgress(UpdateStage.verifying, null);
    final digest = (await hashFile(archive)).toLowerCase();
    if (digest != info.archiveSha256.toLowerCase()) {
      File(archive).deleteSync();
      throw StateError(tr.pacoteNaoConfereAssinatura);
    }

    onProgress(UpdateStage.installing, null);
    if (platformKey == androidPlatformKey) {
      if (!await apkInstaller(archive)) throw StateError(tr.instaladorDoAndroidNaoAbriu);
      return null;
    }
    if (platformKey == 'windows-x64') {
      final manifest = info.manifestBytes, signature = info.signatureB64;
      if (manifest == null || signature == null) throw StateError(tr.pacoteNaoConfereAssinatura);
      final res = await windowsInstaller(archive, utf8.decode(manifest), signature);
      if (!res.success) throw StateError(res.message);
      return null;
    }
    if (_useGuardBundle) {
      final dlDirPath = File(archive).parent.path;
      final manifestFile = File('$dlDirPath/$manifestAssetName');
      final sigFile = File('$dlDirPath/$signatureAssetName');
      try {
        if (info.manifestBytes != null) {
          manifestFile.writeAsBytesSync(info.manifestBytes!, flush: true);
        }
        if (info.signatureB64 != null) {
          sigFile.writeAsStringSync('${info.signatureB64!}\n', flush: true);
        }
        final runner = pkexecRunner ?? Process.run;
        final res = await runner('pkexec', [guardBinaryPath, 'update-app', archive]);
        if (res.exitCode != 0) {
          final err = res.stderr.toString().trim();
          if (res.exitCode == 126) throw StateError(tr.autenticacaoCancelada);
          if (res.exitCode == 127) throw StateError(tr.polkitIndisponivel);
          throw StateError(
            err.isNotEmpty ? err : 'chronos-guard update-app falhou (${res.exitCode})',
          );
        }
        if (!Platform.environment.containsKey('FLUTTER_TEST')) {
          try {
            await Process.run('systemctl', ['--user', 'restart', ChronosProfile.daemonServiceName]);
          } catch (_) {}
        }
        return '$guardBundleRoot/chronos_app';
      } finally {
        for (final f in [File(archive), manifestFile, sigFile]) {
          try {
            if (f.existsSync()) f.deleteSync();
          } catch (_) {}
        }
      }
    }

    final finalDir = Directory(versionDir(info.version));
    final staging = Directory('${finalDir.path}.tmp');
    if (staging.existsSync()) staging.deleteSync(recursive: true);
    await staging.create(recursive: true);
    final tar = await Process.run('tar', ['-xzf', archive, '-C', staging.path]);
    if (tar.exitCode != 0) {
      staging.deleteSync(recursive: true);
      throw StateError(tr.falhaExtrairAtualizacao('${tar.stderr}'));
    }
    for (final required in ['chronos_app', 'chronos_proxy', 'data/chronos_assets/chronos_extension/manifest.json']) {
      if (!File('${staging.path}/$required').existsSync()) {
        staging.deleteSync(recursive: true);
        throw StateError('Pacote incompleto: falta $required');
      }
    }
    if (finalDir.existsSync()) finalDir.deleteSync(recursive: true);
    staging.renameSync(finalDir.path);

    // Atomic switch: create a fresh symlink beside `current`, then rename over it.
    final tmpLink = Link('$currentLinkPath.new');
    if (tmpLink.existsSync()) tmpLink.deleteSync();
    tmpLink.createSync('versions/${info.version}');
    tmpLink.renameSync(currentLinkPath);

    try {
      File(archive).deleteSync();
    } catch (_) {}
    _pruneOldVersions(keep: info.version);
    return '$currentLinkPath/chronos_app';
  }

  void _pruneOldVersions({required String keep}) {
    final versionsDir = Directory('$installRoot/versions');
    if (!versionsDir.existsSync()) return;
    final dirs = versionsDir
        .listSync()
        .whereType<Directory>()
        .where((d) => !d.path.endsWith('.tmp'))
        .map((d) => d.uri.pathSegments.where((s) => s.isNotEmpty).last)
        .toList()
      ..sort((a, b) => compare(b, a));
    final keepSet = <String>{keep, ...dirs.take(keepVersions)};
    for (final name in dirs) {
      if (!keepSet.contains(name)) {
        try {
          Directory('${versionsDir.path}/$name').deleteSync(recursive: true);
        } catch (_) {}
      }
    }
  }

  /// True when the installed root guard differs from the one shipped in [info].
  Future<bool> guardNeedsUpdate(UpdateInfo info) async {
    if (info.guardSha256.isEmpty || !File(guardBinaryPath).existsSync()) return false;
    try {
      return (await hashFile(guardBinaryPath)).toLowerCase() != info.guardSha256.toLowerCase();
    } catch (_) {
      return false;
    }
  }

  /// Reinstalls the root guard from the newly installed version (asks for the admin
  /// password via pkexec). Returns false when the user cancels or it fails.
  Future<bool> updateGuardFrom(UpdateInfo info) async {
    if (_useGuardBundle) {
      // `chronos-guard update-app` already updates `chronos-guard` and `chronos_vault`
      // from the signed tarball; with AB active, `install-guard.sh` refuses unsigned dirs.
      return !(await guardNeedsUpdate(info));
    }
    final assets = '${versionDir(info.version)}/data/chronos_assets';
    final res = await ChronosGuardService.installViaPkexec(projectRootOverride: assets);
    return res.success;
  }

  /// Starts the new version detached and exits this process.
  static Future<Never> relaunch(String executable) async {
    await Process.start(executable, const [], mode: ProcessStartMode.detached);
    exit(0);
  }
}
