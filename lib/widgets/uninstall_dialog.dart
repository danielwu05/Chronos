import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';

import '../main.dart' show chronosDbPath;
import '../platform/windows_platform_services.dart';
import '../services/app_lifecycle_service.dart';
import '../services/app_profile.dart';
import '../services/chronos_guard_service.dart';
import '../src/rust/api/simple.dart';

Future<bool> _launchWindowsInnoUninstaller() async {
  try {
    final exeDir = File(Platform.resolvedExecutable).parent.path;
    final unins = File('$exeDir\\unins000.exe');
    if (!unins.existsSync()) return false;
    await Process.start(unins.path, const [], mode: ProcessStartMode.detached);
    return true;
  } catch (_) {
    return false;
  }
}

/// The only way to quit Chronos: uninstall it (extensions, guard, daemon, autostart),
/// optionally deleting all data. Refused while anti-cheat is active.
Future<void> showUninstallDialog(
  BuildContext context, {
  @visibleForTesting bool? isWindowsOverride,
  @visibleForTesting Future<AntiCheatStateDto> Function()? getAntiCheatStateOverride,
  @visibleForTesting Future<ActionFeedback> Function()? verifyAndUninstallOverride,
  @visibleForTesting Future<bool> Function()? launchWindowsUninstallerOverride,
  @visibleForTesting WindowsPlatformServices? windowsServicesOverride,
  @visibleForTesting String? dataDirOverride,
  @visibleForTesting String? dbPathOverride,
}) async {
  final isWindows =
      isWindowsOverride ?? ChronosGuardService.isWindows;
  bool acActive = false;
  try {
    acActive = (await (getAntiCheatStateOverride ?? getAntiCheatState)()).isActive;
  } catch (_) {}
  if (!context.mounted) return;

  if (acActive) {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.naoEPossivelDesinstalar),
        content: Text(
          tr.oAntiBurlaEstaAtivoEnquanto,
        ),
        actions: [FilledButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.entendi))],
      ),
    );
    return;
  }

  bool deleteData = false;
  bool running = false;
  String? error;
  await showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) => AlertDialog(
        title: Text(tr.desinstalarOChronos),
        content: SizedBox(
          width: 440,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                isWindows
                    ? tr.winIstoRemoveOChronosDoComputador
                    : tr.istoRemoveOChronosDoComputador,
              ),
              const SizedBox(height: 12),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                value: deleteData,
                onChanged: running ? null : (v) => setState(() => deleteData = v ?? false),
                title: Text(tr.apagarTambemMeusDados),
                subtitle: Text(tr.regrasHistoricoDeUsoEConfiguracoes),
              ),
              if (running) ...[
                const SizedBox(height: 8),
                const LinearProgressIndicator(),
              ],
              if (error != null) ...[
                const SizedBox(height: 8),
                Text(error!, style: TextStyle(color: context.tokens.danger)),
              ],
            ],
          ),
        ),
        actions: [
          TextButton(onPressed: running ? null : () => Navigator.pop(ctx), child: Text(tr.cancelar)),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: context.tokens.danger),
            onPressed: running
                ? null
                : () async {
                    setState(() {
                      running = true;
                      error = null;
                    });
                    if (!isWindows) {
                      final err = await AppLifecycleService.instance.uninstall(
                        deleteData: deleteData,
                        dbPath: chronosDbPath,
                      );
                      // On success the process exits; only errors return here.
                      if (!ctx.mounted) return;
                      setState(() {
                        running = false;
                        error = err;
                      });
                      return;
                    }

                    final res = await (verifyAndUninstallOverride ??
                        () => ChronosGuardService.verifyAntiCheatAndUninstall(
                              antiCheatProvider: getAntiCheatStateOverride,
                              windowsServices: windowsServicesOverride,
                            ))();
                    if (!res.success) {
                      if (!ctx.mounted) return;
                      setState(() {
                        running = false;
                        error = res.message;
                      });
                      return;
                    }

                    final effectiveDbPath = dbPathOverride ?? chronosDbPath;
                    final effectiveDataDir = dataDirOverride ?? ChronosProfile.dataDir;
                    final markerPath = dataDirOverride != null
                        ? '${dataDirOverride.replaceAll(RegExp(r'[\\/]+$'), '')}${Platform.pathSeparator}.uninstalling'
                        : AppLifecycleService.uninstallingMarker;
                    if (deleteData && effectiveDbPath.isNotEmpty) {
                      for (final suffix in const ['', '-wal', '-shm', '-journal']) {
                        try {
                          final f = File('$effectiveDbPath$suffix');
                          if (f.existsSync()) f.deleteSync();
                        } catch (_) {}
                      }
                      try {
                        final dir = Directory(effectiveDataDir);
                        if (dir.existsSync()) dir.deleteSync(recursive: true);
                      } catch (_) {}
                    }

                    // Prevent the Windows Guard service from relaunching Chronos while the
                    // Inno uninstaller runs if user data (and app.json) were kept.
                    var wroteUninstallingMarker = false;
                    try {
                      if (Directory(effectiveDataDir).existsSync()) {
                        File(markerPath).writeAsStringSync(DateTime.now().toIso8601String());
                        wroteUninstallingMarker = true;
                      }
                    } catch (_) {}

                    final launchedUninstaller =
                        await (launchWindowsUninstallerOverride ?? _launchWindowsInnoUninstaller)();
                    if (!launchedUninstaller && wroteUninstallingMarker) {
                      try {
                        final f = File(markerPath);
                        if (f.existsSync()) f.deleteSync();
                      } catch (_) {}
                    }
                    if (!ctx.mounted) return;
                    Navigator.pop(ctx);
                    if (launchedUninstaller) {
                      if (launchWindowsUninstallerOverride == null) {
                        exit(0);
                      }
                    } else if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text(tr.winDesinstaladorConcluidoLimpezaGuard)),
                      );
                    }
                  },
            child: Text(tr.desinstalar),
          ),
        ],
      ),
    ),
  );
}
