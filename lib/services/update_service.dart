import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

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

  /// Page of this release on GitHub, for platforms where the app does not install it.
  final String pageUrl;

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
typedef PkexecRunner = Future<ProcessResult> Function(String exe, List<String> args);

/// Checks GitHub Releases for signed Chronos updates and installs them into
/// `~/.local/share/chronos/app/versions/X.Y.Z`, switching the `current` symlink atomically
/// (or `/usr/local/lib/chronos/bundle` via `pkexec chronos-guard update-app` when Guard is installed).
class UpdateService {
  /// Key of this platform's package in the signed manifest; `null` = no release package (Android updates by APK).
  static String? platformKeyFor(String os) => switch (os) {
        'linux' => 'linux-x64',
        'windows' => 'windows-x64',
        _ => null,
      };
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
  final Duration timeout;
  final String? platformKey;

  /// Everything below installs the Linux tarball. UPD-3: on Windows the service has to run the Setup; until that
  /// exists the app only tells that there is a new version and opens its page.
  bool get canInstall => platformKey == 'linux-x64';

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
    this.timeout = const Duration(seconds: 8),
  })  : currentVersion = currentVersionOverride ?? appVersion,
        installRoot = installRootOverride ?? installRootFor(),
        platformKey = platformKeyFor(osOverride ?? Platform.operatingSystem),
        verifyManifest = verifier ??
            ((m, s) => verifyReleaseManifest(manifestJson: m, signatureB64: s)),
        hashFile = hasher ?? ((p) => sha256File(path: p)),
        compare = comparer ?? ((a, b) => compareVersions(a: a, b: b));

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

  /// Returns the newest stable, signature-verified release when it is newer than
  /// [currentVersion]; `null` when up to date, offline, the release is invalid, or it has no package for this platform.
  Future<UpdateInfo?> checkForUpdate() async => (await check()).info;

  Future<UpdateCheck> check() async {
    const unknown = (info: null, upToDate: false);
    if (platformKey == null) return unknown;
    try {
      final body = await _getBytes(
        '$apiBase/repos/$repository/releases/latest',
        headers: {'Accept': 'application/vnd.github+json'},
      );
      final release = jsonDecode(utf8.decode(body));
      if (release is! Map || release['draft'] == true || release['prerelease'] == true) return unknown;

      final assets = (release['assets'] as List? ?? const [])
          .whereType<Map>()
          .map((a) => MapEntry(a['name']?.toString() ?? '', a['browser_download_url']?.toString() ?? ''))
          .where((e) => e.key.isNotEmpty && e.value.isNotEmpty);
      final urls = Map<String, String>.fromEntries(assets);
      final manifestUrl = urls[manifestAssetName];
      final sigUrl = urls[signatureAssetName];
      if (manifestUrl == null || sigUrl == null) return unknown;

      final manifestBytes = await _getBytes(manifestUrl);
      final signature = utf8.decode(await _getBytes(sigUrl)).trim();
      final manifest = await verifyManifest(manifestBytes, signature);

      final tag = (release['tag_name']?.toString() ?? '').replaceFirst(RegExp(r'^v'), '');
      if (tag.isNotEmpty && compare(tag, manifest.version) != 0) return unknown;
      if (compare(manifest.version, currentVersion) <= 0) return (info: null, upToDate: true);

      final asset = manifest.assets.where((a) => a.platform == platformKey).firstOrNull;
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

  Future<String> _download(UpdateInfo info, UpdateProgress onProgress) async {
    final dlDir = Directory('$installRoot/.download');
    await dlDir.create(recursive: true);
    final target = File('${dlDir.path}/${info.archiveName}');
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
  /// Returns the path of the new `chronos_app` executable.
  Future<String> downloadAndInstall(UpdateInfo info, UpdateProgress onProgress) async {
    if (!canInstall) throw UnsupportedError('Atualização pelo app não existe nesta plataforma ($platformKey)');
    onProgress(UpdateStage.downloading, 0);
    final archive = await _download(info, onProgress);

    onProgress(UpdateStage.verifying, null);
    final digest = (await hashFile(archive)).toLowerCase();
    if (digest != info.archiveSha256.toLowerCase()) {
      File(archive).deleteSync();
      throw StateError(tr.pacoteNaoConfereAssinatura);
    }

    onProgress(UpdateStage.installing, null);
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
