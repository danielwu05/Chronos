import 'dart:convert';
import 'dart:io';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/extension_packager.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

Widget _wrap(Widget child) {
  final style = chronosStyleCatalog.first;
  return MaterialApp(
    localizationsDelegates: AppLocalizations.localizationsDelegates,
    supportedLocales: AppLocalizations.supportedLocales,
    locale: const Locale('pt'),
    theme: style.toThemeData(Brightness.dark),
    home: Scaffold(body: child),
  );
}

void main() {
  late Directory tempUserDir;

  setUp(() {
    tempUserDir = Directory.systemTemp.createTempSync('chronos_win_ff_test_');
  });

  tearDown(() {
    PlatformServices.setTestOverride(null);
    ChronosGuardService.isWindowsOverride = null;
    ChronosGuardService.windowsServicesOverride = null;
    try {
      tempUserDir.deleteSync(recursive: true);
    } catch (_) {}
  });

  group('Windows W7 - Firefox active extension detection in %APPDATA%', () {
    test('describeBrowserStatus recognizes active Firefox extension in AppData roaming profile', () async {
      // Create %APPDATA%/Mozilla/Firefox/Profiles/test.default-release/extensions.json with active add-on
      final appData = Directory('${tempUserDir.path}/AppData/Roaming');
      final ffDir = Directory('${appData.path}/Mozilla/Firefox');
      final profileDir = Directory('${ffDir.path}/Profiles/test.default-release');
      profileDir.createSync(recursive: true);

      final extJson = File('${profileDir.path}/extensions.json');
      extJson.writeAsStringSync(jsonEncode({
        'addons': [
          {
            'id': ExtensionPackager.firefoxAddonId,
            'active': true,
            'userDisabled': false,
            'appDisabled': false,
            'version': '1.3.0',
          }
        ]
      }));

      final winServices = WindowsPlatformServices(
        envOverride: {
          'USERPROFILE': tempUserDir.path,
          'APPDATA': appData.path,
          'LOCALAPPDATA': '${tempUserDir.path}/AppData/Local',
          'ProgramFiles': r'C:\Program Files',
          'ProgramFiles(x86)': r'C:\Program Files (x86)',
        },
      );
      PlatformServices.setTestOverride(winServices);
      ChronosGuardService.isWindowsOverride = true;
      ChronosGuardService.windowsServicesOverride = winServices;

      final firefox = DetectedBrowser(
        id: 'firefox',
        name: 'Firefox',
        family: 'firefox',
        executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
        configDir: '',
      );

      // 1. With homeOverride explicitly passed
      final statusExplicitHome = BrowserExtensionInstaller.describeBrowserStatus(
        firefox,
        homeOverride: tempUserDir.path,
        isWindowsOverride: true,
      );

      expect(statusExplicitHome.installed, isTrue);
      expect(statusExplicitHome.statusLabel, equals(tr.extensaoAtiva));
      expect(statusExplicitHome.pendingMessage, isNull);

      // 2. Without homeOverride (simulating runtime where resolveUserHome resolves USERPROFILE / APPDATA)
      // Previously, line 1016 fell back to C:\Users\Default and failed to find the active add-on in %APPDATA%.
      final statusResolvedHome = BrowserExtensionInstaller.describeBrowserStatus(
        firefox,
        isWindowsOverride: true,
      );

      expect(statusResolvedHome.installed, isTrue);
      expect(statusResolvedHome.statusLabel, equals(tr.extensaoAtiva));
      expect(statusResolvedHome.pendingMessage, isNull);
    });

    test('describeBrowserStatus returns not installed if extension is disabled in profile', () async {
      final appData = Directory('${tempUserDir.path}/AppData/Roaming');
      final profileDir = Directory('${appData.path}/Mozilla/Firefox/profile.default');
      profileDir.createSync(recursive: true);

      final extJson = File('${profileDir.path}/extensions.json');
      extJson.writeAsStringSync(jsonEncode({
        'addons': [
          {
            'id': ExtensionPackager.firefoxAddonId,
            'active': false,
            'userDisabled': true,
            'appDisabled': false,
            'version': '1.3.0',
          }
        ]
      }));

      final winServices = WindowsPlatformServices(
        envOverride: {
          'USERPROFILE': tempUserDir.path,
          'APPDATA': appData.path,
          'LOCALAPPDATA': '${tempUserDir.path}/AppData/Local',
          'ProgramFiles': r'C:\Program Files',
          'ProgramFiles(x86)': r'C:\Program Files (x86)',
        },
      );
      PlatformServices.setTestOverride(winServices);
      ChronosGuardService.isWindowsOverride = true;
      ChronosGuardService.windowsServicesOverride = winServices;

      final firefox = DetectedBrowser(
        id: 'firefox',
        name: 'Firefox',
        family: 'firefox',
        executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
        configDir: '',
      );

      final status = BrowserExtensionInstaller.describeBrowserStatus(
        firefox,
        homeOverride: tempUserDir.path,
        isWindowsOverride: true,
      );

      expect(status.installed, isFalse);
      expect(status.statusLabel, isNot(equals(tr.extensaoAtiva)));
    });

    testWidgets('BrowserStatusChips on Windows displays "Firefox (Extensão ativa)" when profile in %APPDATA% has active add-on',
        (tester) async {
      final appData = Directory('${tempUserDir.path}/AppData/Roaming');
      final profileDir = Directory('${appData.path}/Mozilla/Firefox/test_profile');
      profileDir.createSync(recursive: true);

      final extJson = File('${profileDir.path}/extensions.json');
      extJson.writeAsStringSync(jsonEncode({
        'addons': [
          {
            'id': ExtensionPackager.firefoxAddonId,
            'active': true,
            'userDisabled': false,
            'appDisabled': false,
            'version': '1.3.0',
          }
        ]
      }));

      final winServices = WindowsPlatformServices(
        envOverride: {
          'USERPROFILE': tempUserDir.path,
          'APPDATA': appData.path,
          'LOCALAPPDATA': '${tempUserDir.path}/AppData/Local',
          'ProgramFiles': r'C:\Program Files',
          'ProgramFiles(x86)': r'C:\Program Files (x86)',
        },
      );
      PlatformServices.setTestOverride(winServices);
      ChronosGuardService.isWindowsOverride = true;
      ChronosGuardService.windowsServicesOverride = winServices;

      final firefox = DetectedBrowser(
        id: 'firefox',
        name: 'Firefox',
        family: 'firefox',
        executable: r'C:\Program Files\Mozilla Firefox\firefox.exe',
        configDir: '',
      );

      await tester.pumpWidget(
        _wrap(BrowserStatusChipsWrap(
          browsers: [firefox],
          isWindowsOverride: true,
        )),
      );
      await tester.pumpAndSettle();

      expect(find.textContaining('Firefox (${tr.extensaoAtiva})'), findsOneWidget);
    });
  });
}
