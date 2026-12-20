import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/extension_crx_core.dart';

String? _findRepoRoot() {
  var cur = Directory.current;
  for (int i = 0; i < 6; i++) {
    if (File('${cur.path}/chronos_extension/manifest.json').existsSync()) {
      return cur.path;
    }
    final parent = cur.parent;
    if (parent.path == cur.path) break;
    cur = parent;
  }
  return null;
}

void _printUsage() {
  stderr.writeln(
    'Usage: dart run tool/build_extension_crx.dart '
    '--pem <path> --out <crx_path> --app-version <x.y.z[+b]> [--src <extension_dir>]',
  );
}

Future<int> _run(List<String> args) async {
  String? pemPath;
  String? outPath;
  String? appVersion;
  String? srcDirPath;
  String expectedId = ExtensionCrxCore.defaultChromeExtensionId;

  for (int i = 0; i < args.length; i++) {
    final arg = args[i];
    String? nextValue() {
      if (i + 1 >= args.length) return null;
      return args[++i];
    }

    if (arg == '--pem') {
      pemPath = nextValue();
    } else if (arg.startsWith('--pem=')) {
      pemPath = arg.substring('--pem='.length);
    } else if (arg == '--out') {
      outPath = nextValue();
    } else if (arg.startsWith('--out=')) {
      outPath = arg.substring('--out='.length);
    } else if (arg == '--app-version') {
      appVersion = nextValue();
    } else if (arg.startsWith('--app-version=')) {
      appVersion = arg.substring('--app-version='.length);
    } else if (arg == '--src') {
      srcDirPath = nextValue();
    } else if (arg.startsWith('--src=')) {
      srcDirPath = arg.substring('--src='.length);
    } else if (arg == '--test-expected-id') {
      final v = nextValue();
      if (v != null && v.trim().isNotEmpty) {
        expectedId = v.trim().toLowerCase();
      }
    } else if (arg.startsWith('--test-expected-id=')) {
      final v = arg.substring('--test-expected-id='.length).trim().toLowerCase();
      if (v.isNotEmpty) expectedId = v;
    } else if (arg == '-h' || arg == '--help') {
      _printUsage();
      return 0;
    } else {
      stderr.writeln('Unknown argument: $arg');
      _printUsage();
      return 2;
    }
  }

  if (pemPath == null ||
      pemPath.trim().isEmpty ||
      outPath == null ||
      outPath.trim().isEmpty ||
      appVersion == null ||
      appVersion.trim().isEmpty) {
    stderr.writeln('Missing required arguments (--pem, --out, --app-version).');
    _printUsage();
    return 2;
  }

  final root = _findRepoRoot();
  final resolvedSrcPath = srcDirPath ?? (root != null ? '$root/chronos_extension' : null);
  if (resolvedSrcPath == null || !File('$resolvedSrcPath/manifest.json').existsSync()) {
    stderr.writeln('Could not locate chronos_extension/manifest.json.');
    return 1;
  }

  try {
    final pemFile = File(pemPath);
    if (!pemFile.existsSync()) {
      stderr.writeln('PEM key file not found: $pemPath');
      return 1;
    }
    final pubB64 = ExtensionCrxCore.extractPublicKeyBase64FromPem(await pemFile.readAsString());
    final pemId = ExtensionCrxCore.extensionIdFromPublicKey(pubB64);
    if (pemId != expectedId) {
      stderr.writeln(
        'Refusing to build CRX: PEM key extension ID "$pemId" != expected fixed ID "$expectedId".',
      );
      return 1;
    }

    final srcDir = Directory(resolvedSrcPath);
    final effectiveRoot = root ??
        (File('${srcDir.parent.path}/pubspec.yaml').existsSync() ? srcDir.parent.path : null);
    final derivedVer = ExtensionCrxCore.crxExtensionVersionFromAppVersion(
      appVersion,
      rootDir: effectiveRoot,
    );

    final rawManifest = await File('${srcDir.path}/manifest.json').readAsString();
    final manifestMap = jsonDecode(rawManifest) as Map<String, dynamic>;
    final srcVersion = (manifestMap['version'] ?? '1.1.0').toString();
    final buildVersion =
        ExtensionCrxCore.compareVersions(derivedVer, srcVersion) > 0 ? derivedVer : srcVersion;

    final built = await ExtensionCrxCore.buildCrx3FromSourceDir(
      srcChromeDir: srcDir,
      pemPath: pemPath,
      buildVersion: buildVersion,
      expectedExtensionId: expectedId,
    );

    final outFile = File(outPath);
    await outFile.parent.create(recursive: true);
    final tmpOut = File('${outFile.path}.tmp.$pid.${DateTime.now().microsecondsSinceEpoch}');
    await tmpOut.writeAsBytes(built.crxBytes, flush: true);
    await tmpOut.rename(outFile.path);

    stdout.writeln('Built CRX3 ${built.extensionId} v${built.version} -> ${outFile.path}');
    return 0;
  } catch (e) {
    stderr.writeln('Failed building CRX3: $e');
    return 1;
  }
}

Future<void> main(List<String> args) async {
  exitCode = await _run(args);
}
