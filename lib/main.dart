// ignore_for_file: deprecated_member_use
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/services/adult_domain_list.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'package:flutter/semantics.dart';
import 'widgets/a11y_safe_tooltip.dart';
import 'widgets/screen_block_overlay.dart';
import 'widgets/rule_icons.dart';
import 'theme/chronos_icons.dart';
import 'services/chronos_guard_service.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show ExternalLibrary;
import 'package:path_provider/path_provider.dart';
import 'package:window_manager/legacy.dart';
import 'package:chronos_app/screens/db_corrupt_screen.dart';
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/services/app_lifecycle_service.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/android.dart';
import 'package:chronos_app/src/rust/api/history.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/browser_protection_panel.dart';
import 'package:chronos_app/widgets/db_test_panel.dart';
import 'package:chronos_app/widgets/focus_overlay.dart';
import 'package:chronos_app/widgets/quarantine_view.dart';
import 'package:chronos_app/widgets/family_view.dart';
import 'package:chronos_app/widgets/my_devices_view.dart';
import 'package:chronos_app/src/rust/api/sync.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/chronos_card.dart';
import 'package:chronos_app/widgets/pomodoro_card.dart';
import 'package:chronos_app/services/pomodoro_tile_bridge.dart';
import 'package:chronos_app/widgets/home_card_parts.dart';
import 'package:chronos_app/widgets/chronos_scaffold.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/adaptive_theme.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/focused_browser_screen.dart';
import 'package:chronos_app/widgets/update_dialog.dart';
import 'package:chronos_app/widgets/uninstall_dialog.dart';
import 'package:chronos_app/widgets/accessibility_off_banner.dart';

final ValueNotifier<ThemeMode> themeModeNotifier = ValueNotifier<ThemeMode>(ThemeMode.dark);
final ValueNotifier<int> homeTabNotifier = ValueNotifier<int>(0);

String? resolveBundledRustLibraryPath({
  String? executablePath,
  bool? isLinuxOverride,
}) {
  final isLinux = isLinuxOverride ?? Platform.isLinux;
  if (!isLinux) return null;
  final exePath = executablePath ?? Platform.resolvedExecutable;
  final exeDir = File(exePath).parent.path;
  final bundledPath = '$exeDir/lib/librust_lib_chronos_app.so';
  if (File(bundledPath).existsSync()) {
    return bundledPath;
  }
  return null;
}

ExternalLibrary? _resolveBundledRustLibrary() {
  final path = resolveBundledRustLibraryPath();
  return path == null ? null : ExternalLibrary.open(path);
}

/// App language from the database. Before the setup is finished the system language is
/// only shown (never saved here: a failed onboarding query must not overwrite the user's
/// choice); it is saved when picked in the setup/settings or when the setup is finished.
Future<void> _loadAppLanguage() async {
  try {
    final onboarding = await getOnboardingState();
    if (!onboarding.isOnboarded) {
      setAppLanguageCode(systemLanguageCode());
      return;
    }
    setAppLanguageCode(await getPrimaryLanguage());
  } catch (_) {}
}

/// Path of the Chronos database (set at startup; used by the uninstaller).
String chronosDbPath = '';

void main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  if (!Platform.isAndroid) {
    await windowManager.ensureInitialized();
  }
  await RustLib.init(externalLibrary: _resolveBundledRustLibrary());
  setChronosProfile(dev: ChronosProfile.isDev);
  // ADULT-1: filtro +18 do Dart (W: WebBlockServer; A: guarda e Navegador focado) usa a lista do núcleo.
  AdultDomainList.coreLookup = (host) => adultIsListedDomain(host: host);

  if (!Platform.isAndroid) {
    final windowOptions = WindowOptions(
      size: Size(1100, 760),
      minimumSize: Size(260, 220),
      center: true,
      title: tr.chronosAntiCheatStrictFocusEngine,
    );

    // Autostart / relaunch after being killed: start hidden in the background.
    final startHidden = AppLifecycleService.isBackgroundLaunch(args);
    windowManager.waitUntilReadyToShow(windowOptions, () async {
      if (startHidden) {
        await windowManager.hide();
      } else {
        await windowManager.show();
        await windowManager.focus();
      }
    });
    await AppLifecycleService.instance.start();
  }

  final dir = await getApplicationDocumentsDirectory();
  chronosDbPath = '${dir.path}/${ChronosProfile.dbFileName}';
  if (!Platform.isAndroid) {
    await ChronosDaemonService.ensureBackgroundDaemonRunning(dbPath: chronosDbPath);
  } else {
    final exportDir = await AndroidPlatformServices().getExportDirectory();
    if (exportDir != null && exportDir.isNotEmpty) {
      await setUserExportDir(exportDir: exportDir);
    }
  }
  if (Platform.isAndroid) {
    await _syncAndroidProtectionStateBeforeSetup();
  }
  final dbOk = await setupDatabase(appDataDir: dir.path);
  if (Platform.isAndroid) {
    try {
      final clockInfo = await AndroidPlatformServices().getMonotonicClockInfo();
      final tzId = clockInfo?.timeZoneId;
      if (tzId != null && tzId.isNotEmpty) {
        setAndroidSystemTimezone(iana: tzId);
      }
      syncLocalTimezoneOffset(offsetSeconds: DateTime.now().timeZoneOffset.inSeconds);
    } catch (_) {}
    try {
      final devName = await AndroidPlatformServices().getDeviceName();
      if (devName != null && devName.isNotEmpty) {
        await setLocalDeviceName(name: devName);
      }
    } catch (_) {}
  }
  await _loadAppLanguage();
  if (Platform.isAndroid) {
    AndroidEnforcementService.instance.setDbReady(dbOk);
    await AndroidEnforcementService.instance.syncForegroundNotificationTexts();
    unawaited(AndroidEnforcementService.instance.start());
  } else {
    await WebBlockServer.start(port: ChronosProfile.apiPort);
    unawaited(AppLifecycleService.instance.syncWindowVisibilityHeartbeat());
    if (Platform.isWindows) {
      unawaited(WindowsPlatformServices.ensureAumidOnWindows());
      unawaited(WindowsPlatformServices.ensureActionProtocolOnWindows());
      if (dbOk && !Platform.environment.containsKey('FLUTTER_TEST')) {
        unawaited(ChronosGuardService.syncWindowsPrivacyPolicies());
      }
    }
    if (!Platform.environment.containsKey('FLUTTER_TEST')) {
      // Pre-warm installed desktop app discovery so opening the block dialog is instant (W-24).
      unawaited(getInstalledApplicationsReport());
    }
    if (!ChronosProfile.isDev) BrowserExtensionInstaller.ensureExtensionUpdateFrequencyFlags();
    if (!BrowserExtensionInstaller.hasUserRemovedExtensionFlag()) {
      unawaited(BrowserExtensionInstaller.prepareUnpackedExtension());
      unawaited(BrowserExtensionInstaller.installAll());
    }
  }

  runApp(ChronosApp(isDbReady: dbOk, appDataDir: dir.path));
  if (shouldForceQaSemantics(
    isDev: ChronosProfile.isDev,
    env: Platform.environment,
  )) {
    _qaSemanticsHandle = SemanticsBinding.instance.ensureSemantics();
  }
}

Future<void> _syncAndroidProtectionStateBeforeSetup() async {
  try {
    final state = await AndroidPlatformServices().getProtectionStateOutsideDb();
    await setAndroidProtectionStateOutsideDb(state: state);
  } catch (_) {}
}

// Kept alive for the process lifetime so SemanticsBinding does not dispose it.
// ignore: unused_element
SemanticsHandle? _qaSemanticsHandle;

class ChronosApp extends StatefulWidget {
  final bool isDbReady;
  final String? appDataDir;
  const ChronosApp({super.key, required this.isDbReady, this.appDataDir});

  @override
  State<ChronosApp> createState() => _ChronosAppState();
}

class _ChronosAppState extends State<ChronosApp> {
  late bool _isDbReady = widget.isDbReady;
  bool _loading = true;
  bool _isOnboarded = false;
  String? _corruptReason;
  OnboardingStateDto? _onboardingState;
  int _themeLoadGen = 0;
  StreamSubscription<dynamic>? _rustRevSub;
  Timer? _parentalNotifTimer;
  bool _parentalNotifBusy = false;

  @override
  void initState() {
    super.initState();
    _loadTheme();
    _checkOnboarding();
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
    ChronosDaemonEvents.instance.start();
    if (!Platform.environment.containsKey('FLUTTER_TEST')) {
      try {
        _rustRevSub = watchStateRevision().listen(
          (rev) => ChronosDaemonEvents.instance.noteExternalRevision(rev.toInt()),
          onError: (_) {},
        );
      } catch (_) {}
      // S4: alertas da família e relatório semanal no aparelho do responsável.
      _parentalNotifTimer = Timer.periodic(
        ChronosProfile.scaleDuration(const Duration(seconds: 60)),
        (_) => unawaited(_dispatchParentalNotifications()),
      );
    }
  }

  Future<void> _dispatchParentalNotifications() async {
    if (!_isDbReady || !_isOnboarded || _parentalNotifBusy) return;
    _parentalNotifBusy = true;
    try {
      final notes = await takeParentalNotifications();
      for (final n in notes) {
        await NotificationService().sendNotification(
          title: n.title,
          body: n.body,
          urgency: 'critical',
          expireTimeMs: 15000,
          bypassFocusSilence: true,
        );
      }
    } catch (_) {
    } finally {
      _parentalNotifBusy = false;
    }
  }

  @override
  void dispose() {
    unawaited(_rustRevSub?.cancel());
    _parentalNotifTimer?.cancel();
    _rustRevSub = null;
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    unawaited(ChronosDaemonEvents.instance.stop());
    super.dispose();
  }

  Future<void> _onDaemonStateChanged() async {
    await _loadTheme();
    if (!_isOnboarded) return;
    await _refreshMode();
    unawaited(_dispatchParentalNotifications());
    try {
      final lang = await getPrimaryLanguage();
      final nextLocale = localeForCode(lang);
      if (appLocale.value != nextLocale) {
        appLocale.value = nextLocale;
        if (Platform.isAndroid) {
          unawaited(AndroidEnforcementService.instance.syncForegroundNotificationTexts());
        }
      }
    } catch (_) {}
  }

  /// O modo pode mudar com o app aberto: pareado como filho, ou o último responsável saiu.
  Future<void> _refreshMode() async {
    try {
      final s = await getOnboardingState();
      final old = _onboardingState;
      if (!mounted || !s.isOnboarded || (old?.appMode == s.appMode && old?.deviceRole == s.deviceRole)) return;
      setState(() => _onboardingState = s);
    } catch (_) {}
  }

  Future<void> _loadTheme() async {
    final gen = ++_themeLoadGen;
    try {
      final mode = await getThemeMode();
      if (gen != _themeLoadGen) return;
      if (mode == 'light') {
        themeModeNotifier.value = ThemeMode.light;
      } else if (mode == 'system') {
        themeModeNotifier.value = ThemeMode.system;
      } else {
        themeModeNotifier.value = ThemeMode.dark;
      }
    } catch (_) {}
    try {
      final style = await getUiStyle();
      if (gen != _themeLoadGen) return;
      activeStyle.value = parseStyleId(style);
    } catch (_) {}
  }

  Future<String> _resolveAppDataDir() async {
    if (widget.appDataDir != null && widget.appDataDir!.isNotEmpty) {
      return widget.appDataDir!;
    }
    if (chronosDbPath.isNotEmpty) {
      return File(chronosDbPath).parent.path;
    }
    if (Platform.environment.containsKey('FLUTTER_TEST')) {
      return '';
    }
    final dir = await getApplicationDocumentsDirectory();
    chronosDbPath = '${dir.path}/${ChronosProfile.dbFileName}';
    return dir.path;
  }

  String get _effectiveDbPath {
    if (chronosDbPath.isNotEmpty) return chronosDbPath;
    if (widget.appDataDir != null && widget.appDataDir!.isNotEmpty) {
      return '${widget.appDataDir}/${ChronosProfile.dbFileName}';
    }
    return ChronosProfile.dbFileName;
  }

  Future<void> _checkOnboarding() async {
    if (!_isDbReady) {
      var health = 'missing';
      try {
        health = await databaseHealth();
      } catch (_) {}
      if (health.startsWith('corrupt')) {
        final reason = health.startsWith('corrupt:')
            ? health.substring('corrupt:'.length).trim()
            : health;
        if (mounted) {
          setState(() {
            _corruptReason = reason.isEmpty ? health : reason;
            _isOnboarded = false;
            _loading = false;
          });
        }
        return;
      }
      if (mounted) {
        setState(() {
          _corruptReason = null;
          _isOnboarded = false;
          _loading = false;
        });
      }
      return;
    }
    try {
      final s = await getOnboardingState();
      if (mounted) {
        setState(() {
          _corruptReason = null;
          _onboardingState = s;
          _isOnboarded = s.isOnboarded;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<bool> _retryDatabaseSetup() async {
    final appDataDir = await _resolveAppDataDir();
    if (Platform.isAndroid) {
      await _syncAndroidProtectionStateBeforeSetup();
    }
    final ok = await setupDatabase(appDataDir: appDataDir);
    if (Platform.isAndroid) {
      AndroidEnforcementService.instance.setDbReady(ok);
    }
    if (!ok) {
      await _checkOnboarding();
      return false;
    }
    if (mounted) {
      setState(() {
        _isDbReady = true;
        _corruptReason = null;
        _loading = true;
      });
    }
    await _loadTheme();
    await _loadAppLanguage();
    await _checkOnboarding();
    return true;
  }

  Future<void> _onStartedFresh() async {
    if (Platform.isAndroid) {
      AndroidEnforcementService.instance.setDbReady(true);
    }
    if (mounted) {
      setState(() {
        _isDbReady = true;
        _corruptReason = null;
        _loading = true;
      });
    }
    await _loadTheme();
    await _loadAppLanguage();
    await _checkOnboarding();
  }

  void _onCompleted() {
    _checkOnboarding();
  }

  /// M35-MODE-RELOAD: entrou na família pelo convite → relê modo/papel (as abas mudam; a de "Meus aparelhos" some no parental).
  Future<void> _onFamilyJoined() async {
    homeTabNotifier.value = 0;
    await _checkOnboarding();
  }

  Future<void> _resetToOnboarding() async {
    await resetOnboardingState();
    homeTabNotifier.value = 0;
    if (mounted) {
      setState(() {
        _isOnboarded = false;
      });
      _checkOnboarding();
    }
  }

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<Locale>(
      valueListenable: appLocale,
      builder: (context, locale, _) => ValueListenableBuilder<ThemeMode>(
      valueListenable: themeModeNotifier,
      builder: (context, themeMode, _) => ValueListenableBuilder<ChronosStyleId>(
      valueListenable: activeStyle,
      builder: (context, styleId, _) {
        final styleSpec = styleSpecFor(styleId);
        return MaterialApp(
          // A new key on language change rebuilds every screen with the new texts.
          key: ValueKey(locale.toLanguageTag()),
          title: tr.chronosFocusEngine,
          debugShowCheckedModeBanner: false,
          locale: locale,
          supportedLocales: AppLocalizations.supportedLocales,
          localizationsDelegates: AppLocalizations.localizationsDelegates,
          builder: buildChronosAppContent,
          themeMode: themeMode,
          theme: styleSpec.toThemeData(Brightness.light),
          darkTheme: styleSpec.toThemeData(Brightness.dark),
          themeAnimationDuration: Duration.zero,
          home: ChronosGuideHost(
            child: _loading
                ? const Scaffold(body: Center(child: CircularProgressIndicator()))
                : (_corruptReason != null
                    ? DbCorruptScreen(
                        reason: _corruptReason!,
                        dbPath: _effectiveDbPath,
                        onRetrySetup: _retryDatabaseSetup,
                        onStartedFresh: _onStartedFresh,
                      )
                    : (!_isOnboarded
                        ? OnboardingScreen(onOnboardingCompleted: _onCompleted)
                        : HomeScreen(
                            isDbReady: _isDbReady,
                            onboardingState: _onboardingState,
                            onResetOnboarding: _resetToOnboarding,
                            onModeChanged: _onFamilyJoined,
                          ))),
          ),
        );
      },
      ),
    ),
    );
  }
}

/// Hosts the Windows extension-guide dialog handler inside [MaterialApp]'s
/// [Navigator] so it survives [MaterialApp] key swaps on locale changes
/// without holding a [GlobalKey<NavigatorState>].
@visibleForTesting
class ChronosGuideHost extends StatefulWidget {
  final Widget child;
  const ChronosGuideHost({super.key, required this.child});

  @override
  State<ChronosGuideHost> createState() => _ChronosGuideHostState();
}

class _ChronosGuideHostState extends State<ChronosGuideHost> {
  Future<void> _handleShowGuideDialog({
    DetectedBrowser? browser,
    bool isEdge = false,
  }) async {
    if (!mounted) return;
    await showChromeGuideDialog(context, browser: browser, isEdge: isEdge);
  }

  @override
  void initState() {
    super.initState();
    BrowserExtensionInstaller.showGuideDialogHandler = _handleShowGuideDialog;
  }

  @override
  void dispose() {
    if (identical(BrowserExtensionInstaller.showGuideDialogHandler, _handleShowGuideDialog)) {
      BrowserExtensionInstaller.showGuideDialogHandler = null;
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

class HomeScreen extends StatefulWidget {
  final bool isDbReady;
  final OnboardingStateDto? onboardingState;
  final FutureOr<void> Function() onResetOnboarding;
  final FutureOr<void> Function()? onModeChanged;
  final bool? isAndroidOverride;

  const HomeScreen({
    super.key,
    required this.isDbReady,
    required this.onboardingState,
    required this.onResetOnboarding,
    this.onModeChanged,
    this.isAndroidOverride,
  });

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

@visibleForTesting
Future<void> checkDiskFullNotice({
  bool Function()? takeNotice,
  NotificationService? notificationService,
}) async {
  final hasNotice = (takeNotice ?? takeDiskFullNotice)();
  if (hasNotice) {
    await (notificationService ?? NotificationService()).sendNotification(
      title: 'Chronos',
      body: tr.semEspacoContinuaContando,
      bypassFocusSilence: true,
    );
  }
}

class _HomeScreenState extends State<HomeScreen> with WidgetsBindingObserver {
  final ReopenDetector _reopenDetector = ReopenDetector();
  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;

  /// Quarantine (approve / block programs from temp and download folders) is a
  /// parental tool: hidden in self-control mode.
  bool get _showQuarantine => widget.onboardingState?.appMode == 'PARENTAL';
  /// MULTI: "Meus aparelhos" no auto-controle (no parental fica a aba Família).
  bool get _showDevices => widget.onboardingState?.appMode != 'PARENTAL';
  bool get _showFamily =>
      widget.onboardingState?.appMode == 'PARENTAL' &&
      widget.onboardingState?.deviceRole == 'PARENT';
  String _activeEntityId = 'auto'; // 100% Automático via engine::tick_auto()
  StreamSubscription<LiveEngineTick>? _trackingSubscription;
  final ValueNotifier<LiveEngineTick?> _tickNotifier = ValueNotifier<LiveEngineTick?>(null);
  final ValueNotifier<bool> _isStreamErrorNotifier = ValueNotifier<bool>(false);
  bool _isOverlayActive = false;
  AntiCheatStateDto? _antiCheatState;
  Set<String> _guardianManagedRuleIds = const {};
  LiveEngineTick? _latestTick;
  AnalyticsSummaryDto? _analyticsSummary;
  StreakDto? _streak;
  Timer? _nukeTicker;
  Timer? _extensionRepairTimer;
  Timer? _extensionGuardTimer;
  Timer? _reconnectTimer;
  bool _isReconnectingStream = false;
  int _streamGeneration = 0;
  int _lastQuotaReminderSeq = 0;
  bool _quotaCursorSeeded = false;
  DateTime? _lastAnalyticsRefreshAt;
  int _lastAnalyticsTickConsumed = -1;
  StreamSubscription<Map<String, dynamic>>? _focusedBrowserEventSub;
  StreamSubscription<Map<String, dynamic>>? _tileActionEventSub;
  late final FocusedBrowserLaunchCoordinator _focusedBrowserCoordinator =
      FocusedBrowserLaunchCoordinator(
    consumePendingFn: AndroidPlatformServices().consumePendingFocusedBrowserService,
  );

  Future<void> _syncFocusSilenceAndQuotaReminders() async {
    if (!widget.isDbReady || Platform.environment.containsKey('FLUTTER_TEST')) return;
    try {
      NotificationService().focusSilencingActive = await shouldSilenceOwnNotifications();
    } catch (_) {}
    try {
      if (!_quotaCursorSeeded) {
        _quotaCursorSeeded = true;
        final existing = await getQuotaReminderEventsSince(afterSeq: 0);
        NotificationService().seedQuotaReminderCursor(existing);
        for (final ev in existing) {
          final seq = ev.seq.toInt();
          if (seq > _lastQuotaReminderSeq) _lastQuotaReminderSeq = seq;
        }
        return;
      }
      final events = await getQuotaReminderEventsSince(afterSeq: _lastQuotaReminderSeq);
      for (final ev in events) {
        final seq = ev.seq.toInt();
        if (seq > _lastQuotaReminderSeq) _lastQuotaReminderSeq = seq;
      }
      if (events.isNotEmpty) {
        await NotificationService().dispatchQuotaReminderEvents(events);
      }
    } catch (_) {}
    try {
      await checkDiskFullNotice();
    } catch (_) {}
  }

  void _notifySiteBlockedInBrowser(String entityId) {
    // A substituição da aba é realizada in-place pela extensão do Chronos no navegador atual.
  }

  Future<void> _loadAnalyticsSummary() async {
    if (!widget.isDbReady) return;
    try {
      final s = await getAnalyticsSummary();
      if (mounted) {
        setState(() {
          _analyticsSummary = s;
        });
      }
    } catch (_) {}
    try {
      final st = await getStreak();
      if (mounted) {
        setState(() {
          _streak = st;
        });
      }
    } catch (_) {}
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _initHomeAndExtensions();
    _startStream();
    _loadAnalyticsSummary();
    if (!Platform.environment.containsKey('FLUTTER_TEST') && Platform.isAndroid) {
      _focusedBrowserEventSub = AndroidPlatformServices()
          .watchSystemEvents()
          .where((e) => e['type'] == 'open_focused_browser')
          .listen((_) => unawaited(_checkPendingFocusedBrowser()));
      _tileActionEventSub = AndroidPlatformServices()
          .watchSystemEvents()
          .where((e) => e['type'] == 'tile_action')
          .listen((_) => unawaited(_checkPendingTileAction()));
    }
    // Self-update: at app start and each time the window is opened again (didChangeAppLifecycleState).
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        unawaited(checkAndPromptForUpdate(context));
        if (!Platform.environment.containsKey('FLUTTER_TEST') && Platform.isAndroid) {
          unawaited(_checkPendingFocusedBrowser());
          unawaited(_checkPendingTileAction());
        }
      }
    });
    // Windows: ensure firewall rule once on first use when parental/sync is active.
    if (!Platform.environment.containsKey('FLUTTER_TEST') &&
        Platform.isWindows &&
        widget.onboardingState?.appMode == 'PARENTAL') {
      unawaited(ensureWindowsSyncFirewall());
    }
    // "Desinstalar Chronos…" from the tray menu.
    AppLifecycleService.instance.uninstallRequests.addListener(_onUninstallRequested);
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
    homeTabNotifier.addListener(_onHomeTabChanged);

    _syncNukeTicker();

    // Auto-reparo e varredura contínua de todos os navegadores instalados
    if (!Platform.environment.containsKey('FLUTTER_TEST')) {
      _extensionRepairTimer = Timer.periodic(const Duration(seconds: 15), (_) async {
        try {
          final ac = _antiCheatState ?? await getAntiCheatState();
          final sites = await getAllSiteRulesStatus();
          final hasActiveRules = sites.any((s) => s.dailyQuotaSeconds > 0 || s.isBlocked);
          await BrowserExtensionInstaller.verifyAndAutoRepairExtensions(
            hasActiveSiteRules: hasActiveRules,
            isAntiCheatActive: ac.isActive,
          );
          await ChronosGuardService.syncNewSignedFirefoxXpi();
        } catch (_) {}
      });
      if (!_isAndroid) {
        _extensionGuardTimer = Timer.periodic(
          const Duration(seconds: 3),
          (_) => unawaited(BrowserExtensionGuard.instance.checkAndEnforce()),
        );
      }
    }
  }

  String _stateTextOrEmpty(String text) => text;

  void _onUninstallRequested() {
    if (mounted) showUninstallDialog(context);
  }

  void _onHomeTabChanged() {
    if (mounted && homeTabNotifier.value == 0) {
      unawaited(_loadAnalyticsSummary());
    }
  }

  void _onDaemonStateChanged() {
    if (!mounted) return;
    _refreshAntiCheat();
    unawaited(_refreshGuardianManagedRules());
    unawaited(_loadAnalyticsSummary());
  }

  Future<void> _refreshGuardianManagedRules() async {
    if (!widget.isDbReady) return;
    try {
      final ids = await getGuardianManagedRuleIds();
      if (!mounted) return;
      final next = ids.map((id) => id.toLowerCase()).toSet();
      if (next.length != _guardianManagedRuleIds.length ||
          !next.containsAll(_guardianManagedRuleIds)) {
        setState(() {
          _guardianManagedRuleIds = next;
        });
      }
    } catch (_) {}
  }

  Future<void> _initHomeAndExtensions() async {
    await _refreshAntiCheat();
    unawaited(_refreshGuardianManagedRules());
    if (Platform.environment.containsKey('FLUTTER_TEST')) return;
    if (Platform.isWindows) {
      unawaited(ChronosGuardService.syncWindowsPrivacyPolicies());
    }
    final isAcActive = _antiCheatState?.isActive ?? false;
    if (isAcActive || !BrowserExtensionInstaller.hasUserRemovedExtensionFlag()) {
      await BrowserExtensionInstaller.installAll(
        isAntiCheatActive: isAcActive,
        forceMandatory: isAcActive,
      );
    }
    if (!Platform.isAndroid) {
      final outdated = BrowserExtensionInstaller.findOutdatedReportedBrowsers();
      if (outdated.isNotEmpty && mounted) {
        final names = outdated.map((e) => e.displayName).join(', ');
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.extensaoDesatualizadaNo(names)),
            duration: const Duration(seconds: 12),
            action: SnackBarAction(
              label: tr.extensaoAusenteNotifBotao,
              onPressed: () => unawaited(
                BrowserExtensionInstaller.openReinstallForBrowser(outdated.first.browserKey),
              ),
            ),
          ),
        );
      }
    }
  }

  @override
  void didUpdateWidget(HomeScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.isDbReady && widget.isDbReady) {
      _startStream();
      unawaited(_refreshGuardianManagedRules());
      _loadAnalyticsSummary();
    }
  }

  void _syncNukeTicker() {
    final isNuke = _antiCheatState != null &&
        _antiCheatState!.mode == 'NUKE' &&
        _antiCheatState!.nukeRemainingSeconds > 0;
    if (isNuke) {
      if (_nukeTicker == null || !_nukeTicker!.isActive) {
        _nukeTicker = Timer.periodic(const Duration(seconds: 1), (_) {
          if (!mounted) return;
          if (_antiCheatState != null &&
              _antiCheatState!.mode == 'NUKE' &&
              _antiCheatState!.nukeRemainingSeconds > 0) {
            setState(() {
              final rem = _antiCheatState!.nukeRemainingSeconds - 1;
              _antiCheatState = AntiCheatStateDto(
                isActive: rem > 0,
                mode: rem > 0 ? 'NUKE' : 'OFF',
                nukeRemainingSeconds: rem > 0 ? rem : 0,
                challengeText: _stateTextOrEmpty(_antiCheatState!.challengeText),
              );
            });
            if (_antiCheatState!.nukeRemainingSeconds <= 0) {
              _nukeTicker?.cancel();
              _nukeTicker = null;
            }
          } else {
            _nukeTicker?.cancel();
            _nukeTicker = null;
          }
        });
      }
    } else {
      _nukeTicker?.cancel();
      _nukeTicker = null;
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (_reopenDetector.onState(state) && mounted) unawaited(checkAndPromptForUpdate(context));
    if (state == AppLifecycleState.resumed &&
        Platform.isAndroid &&
        !Platform.environment.containsKey('FLUTTER_TEST')) {
      unawaited(_syncAndroidTimezoneOnResume());
      unawaited(_checkPendingFocusedBrowser());
      unawaited(_checkPendingTileAction());
    }
  }

  Future<void> _syncAndroidTimezoneOnResume() async {
    try {
      final info = await AndroidPlatformServices().getMonotonicClockInfo();
      final tzId = info?.timeZoneId;
      if (tzId != null && tzId.isNotEmpty) {
        setAndroidSystemTimezone(iana: tzId);
      }
      syncLocalTimezoneOffset(offsetSeconds: DateTime.now().timeZoneOffset.inSeconds);
    } catch (_) {}
  }

  Future<void> _checkPendingFocusedBrowser() async {
    if (!mounted) return;
    await _focusedBrowserCoordinator.checkPending(Navigator.of(context));
  }

  /// F-11a: the quick-settings tile opened the app (no Dart engine, or Anti-Burla forbids stopping)
  /// and left an action to run. Shows the Pomodoro and runs it through the same core calls as the
  /// card's buttons; a refusal shows the usual message.
  Future<void> _checkPendingTileAction() async {
    if (!mounted) return;
    final action = await AndroidPlatformServices().consumePendingTileAction();
    if (action == null || !mounted) return;
    homeTabNotifier.value = 0;
    final r = action == 'start'
        ? await PomodoroTileBridge.instance.start()
        : await PomodoroTileBridge.instance.stop();
    if (r.success || !mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      context.feedbackSnackBar(
        r.error == 'anti_cheat' ? tr.pomodoroErroAntiBurla : tr.pomodoroErroGenerico,
        ok: false,
      ),
    );
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _focusedBrowserEventSub?.cancel();
    _focusedBrowserEventSub = null;
    _tileActionEventSub?.cancel();
    _tileActionEventSub = null;
    homeTabNotifier.removeListener(_onHomeTabChanged);
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    AppLifecycleService.instance.uninstallRequests.removeListener(_onUninstallRequested);
    _isReconnectingStream = true;
    _trackingSubscription?.cancel();
    _trackingSubscription = null;
    _tickNotifier.dispose();
    _isStreamErrorNotifier.dispose();
    _nukeTicker?.cancel();
    _nukeTicker = null;
    _extensionRepairTimer?.cancel();
    _extensionRepairTimer = null;
    _extensionGuardTimer?.cancel();
    _extensionGuardTimer = null;
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    if (_isOverlayActive) {
      _enforceWindowOverlay(false);
    }
    super.dispose();
  }

  Future<void> _refreshAntiCheat() async {
    try {
      final s = await getAntiCheatState();
      if (!mounted) return;
      final prev = _antiCheatState;
      final unchanged = prev != null &&
          prev.isActive == s.isActive &&
          prev.mode == s.mode &&
          prev.nukeRemainingSeconds == s.nukeRemainingSeconds &&
          prev.challengeText == s.challengeText;
      if (unchanged) return;
      setState(() {
        _antiCheatState = s;
      });
      _syncNukeTicker();
    } catch (_) {}
  }

  void _openAntiCheatDialog() {
    showDialog(
      context: context,
      builder: (ctx) => AntiCheatDialog(
        onStateChanged: () {
          _refreshAntiCheat();
          _startStream();
        },
      ),
    );
  }

  void _startStream() {
    if (!widget.isDbReady) return;

    // Cancel any pending reconnect timer and supersede previous subscription callbacks
    // before opening a fresh tracking stream.
    _reconnectTimer?.cancel();
    _reconnectTimer = null;
    _isReconnectingStream = false;
    final gen = ++_streamGeneration;

    final prevSub = _trackingSubscription;
    _trackingSubscription = null;
    if (prevSub != null) {
      unawaited(prevSub.cancel());
    }

    try {
      final stream = startTrackingStream(entityId: _activeEntityId);
      _trackingSubscription = stream.listen(
        (tick) {
          if (!mounted || gen != _streamGeneration) return;
          _latestTick = tick;
          _tickNotifier.value = tick;
          if (_isStreamErrorNotifier.value) {
            _isStreamErrorNotifier.value = false;
          }

          // Efeitos colaterais (overlay e bloqueio de abas) acionados no momento do tick
          final isBlocked = tick.isBlocked;
          final isActiveNow = tick.isActiveNow;
          final isSiteOnly = tick.targetType == 'SITE' ||
              tick.targetType == 'SITE_GROUP' ||
              tick.targetType == 'KEYWORD';

          // ScreenBlockGuard handles full-screen blocking for apps and fallback site blocks.
          // Never steal focus with the dashboard window for site/group ticks.
          _enforceWindowOverlay(false);
          if (isSiteOnly && isBlocked && isActiveNow) {
            _notifySiteBlockedInBrowser(tick.entityId);
          }

          // Notificações de sessões ativas
          unawaited(_syncFocusSilenceAndQuotaReminders());
          if (homeTabNotifier.value == 0 && tick.isActiveNow) {
            final now = DateTime.now();
            final consumed = tick.consumedSeconds.toInt();
            final crossedMinute =
                _lastAnalyticsTickConsumed >= 0 && (consumed ~/ 60) != (_lastAnalyticsTickConsumed ~/ 60);
            final stale = _lastAnalyticsRefreshAt == null ||
                now.difference(_lastAnalyticsRefreshAt!).abs() >= const Duration(seconds: 5);
            if (crossedMinute || stale) {
              _lastAnalyticsRefreshAt = now;
              _lastAnalyticsTickConsumed = consumed;
              unawaited(_loadAnalyticsSummary());
            }
          }
          if (tick.activeSessionsJson.isNotEmpty &&
              !Platform.environment.containsKey('FLUTTER_TEST')) {
            try {
              final parsed = jsonDecode(tick.activeSessionsJson);
              if (parsed is List) {
                for (final s in parsed) {
                  if (s is Map) {
                    NotificationService().checkSession(Map<String, dynamic>.from(s));
                  }
                }
              }
            } catch (_) {}
          }
        },
        onError: (err) {
          if (!mounted || gen != _streamGeneration) return;
          _isStreamErrorNotifier.value = true;
          _scheduleStreamReconnect();
        },
        onDone: () {
          if (!mounted || gen != _streamGeneration) return;
          _scheduleStreamReconnect();
        },
        cancelOnError: false,
      );
    } catch (e) {
      _isStreamErrorNotifier.value = true;
      _scheduleStreamReconnect();
    }

    _refreshAntiCheat();
    _loadAnalyticsSummary();
  }

  void _scheduleStreamReconnect() {
    if (_isReconnectingStream || !mounted || Platform.environment.containsKey('FLUTTER_TEST')) return;
    _isReconnectingStream = true;
    _reconnectTimer?.cancel();
    _reconnectTimer = Timer(const Duration(seconds: 2), () {
      if (mounted) {
        _isReconnectingStream = false;
        _startStream();
      }
    });
  }

  void _switchEntity(String newEntityId) {
    if (_activeEntityId != newEntityId) {
      setState(() {
        _activeEntityId = newEntityId;
      });
      _startStream();
    }
  }

  void _enforceWindowOverlay(bool shouldBlockNow) async {
    if (shouldBlockNow == _isOverlayActive) return;
    _isOverlayActive = shouldBlockNow;
    try {
      if (shouldBlockNow) {
        await windowManager.focus();
      }
    } catch (_) {}
  }

  void _showSnack(String msg, bool success) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      context.feedbackSnackBar(msg, ok: success),
    );
  }

  Future<void> _handleQuickResetDb() async {
    final tokens = context.tokens;
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Row(
          children: [
            Icon(Icons.warning_amber_rounded, color: tokens.danger),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Text(
                tr.reiniciarBancoDeDados,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
        content: Text(
          tr.desejaResetarCompletamenteOSqliteIntervalos,
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: context.onColor(tokens.danger),
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.reiniciarTudo),
          ),
        ],
      ),
    );

    if (confirm != true) return;
    final res = await resetDatabaseFull();
    _showSnack(res.message, res.success);
    widget.onResetOnboarding();
  }

  Future<void> _handleQuickResetDaily() async {
    final res = await resetDailyUsage();
    _showSnack(res.message, res.success);
    _startStream();
  }

  Future<void> _handleQuickUnlockRatchet() async {
    final res = await debugUnlockRatchet(entityId: _activeEntityId);
    _showSnack(res.message, res.success);
    _startStream();
  }

  Future<void> _handleQuickRefillTokens() async {
    final res = await refillEmergencyTokens();
    _showSnack(res.message, res.success);
    _startStream();
  }

  Widget _buildModeBadge() {
    final tokens = context.tokens;
    final mode = widget.onboardingState?.appMode ?? 'SELF_CONTROL';
    final role = widget.onboardingState?.deviceRole ?? 'NONE';

    if (mode == 'PARENTAL') {
      final isParent = role == 'PARENT';
      final badgeColor = tokens.info;
      return Container(
        padding: EdgeInsets.symmetric(
          horizontal: context.space(2),
          vertical: context.space(1),
        ),
        decoration: BoxDecoration(
          color: badgeColor.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(tokens.radiusLg),
          border: Border.all(color: badgeColor, width: tokens.borderWidth),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(
              isParent ? Icons.admin_panel_settings : Icons.child_care,
              size: 14,
              color: badgeColor,
            ),
            SizedBox(width: context.space(1)),
            Flexible(
              child: Text(
                isParent ? tr.parentalPai : tr.parentalFilho,
                overflow: TextOverflow.ellipsis,
                style: context.text.labelSmall?.copyWith(
                  color: badgeColor,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ],
        ),
      );
    } else {
      final badgeColor = tokens.success;
      return Container(
        padding: EdgeInsets.symmetric(
          horizontal: context.space(2),
          vertical: context.space(1),
        ),
        decoration: BoxDecoration(
          color: badgeColor.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(tokens.radiusLg),
          border: Border.all(color: badgeColor, width: tokens.borderWidth),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.psychology, size: 14, color: badgeColor),
            SizedBox(width: context.space(1)),
            Flexible(
              child: Text(
                tr.autoControle,
                overflow: TextOverflow.ellipsis,
                style: context.text.labelSmall?.copyWith(
                  color: badgeColor,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ],
        ),
      );
    }
  }

  Widget _buildFocusBadge(LiveEngineTick? tick) {
    final tokens = context.tokens;
    final hasActiveDistraction = tick != null && tick.isActiveNow;
    final fg = hasActiveDistraction ? tokens.success : tokens.mutedText;
    final bg = hasActiveDistraction ? tokens.success.withValues(alpha: 0.14) : tokens.mutedBg;
    final borderColor = hasActiveDistraction ? tokens.success : tokens.border;

    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: context.space(2),
        vertical: context.space(1),
      ),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(tokens.radiusLg),
        border: Border.all(
          color: borderColor,
          width: tokens.borderWidth,
        ),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          ChronosIcon(
            ChronosGlyph.lightning,
            size: 14,
            color: fg,
          ),
          SizedBox(width: context.space(1)),
          Flexible(
            child: Text(
              tick != null
                  ? (hasActiveDistraction ? tr.focoP0(tick.displayName) : tr.autoDeteccaoAtiva)
                  : tr.deteccaoAutomatica,
              overflow: TextOverflow.ellipsis,
              style: context.text.labelSmall?.copyWith(
                color: fg,
                fontWeight: FontWeight.bold,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildAntiCheatButton({bool isCompact = false}) {
    final tokens = context.tokens;
    final state = _antiCheatState;
    final isActive = state?.isActive ?? false;
    final isNuke = state?.mode == 'NUKE';

    Color bg = tokens.mutedBg;
    Color border = tokens.border;
    Color textColor = tokens.text;
    ChronosGlyph icon = ChronosGlyph.shield;
    String label = tr.antiCheatOff;

    if (isActive) {
      if (isNuke) {
        bg = tokens.danger.withValues(alpha: 0.14);
        border = tokens.danger;
        textColor = tokens.danger;
        icon = ChronosGlyph.warning;
        final remSec = state!.nukeRemainingSeconds;
        final d = remSec ~/ 86400;
        final h = (remSec % 86400) ~/ 3600;
        final m = (remSec % 3600) ~/ 60;
        final s = remSec % 60;
        label = d > 0
            ? tr.nukeP0DP1(d, '${h.toString().padLeft(2, '0')}:${m.toString().padLeft(2, '0')}:${s.toString().padLeft(2, '0')}')
            : tr.nukeP0('${h.toString().padLeft(2, '0')}:${m.toString().padLeft(2, '0')}:${s.toString().padLeft(2, '0')}');
      } else {
        bg = tokens.warning.withValues(alpha: 0.14);
        border = tokens.warning;
        textColor = tokens.warning;
        icon = ChronosGlyph.lock;
        label = tr.antiCheatAtivo;
      }
    }

    if (isCompact) {
      return A11ySafeTooltip(
        message: label,
        child: IconButton(
          icon: ChronosIcon(icon, size: 20, color: textColor),
          onPressed: _openAntiCheatDialog,
        ),
      );
    }

    return InkWell(
      onTap: _openAntiCheatDialog,
      borderRadius: BorderRadius.circular(tokens.radiusSm),
      child: Container(
        padding: EdgeInsets.symmetric(
          horizontal: context.space(3),
          vertical: context.space(2),
        ),
        decoration: BoxDecoration(
          color: bg,
          borderRadius: BorderRadius.circular(tokens.radiusSm),
          border: Border.all(color: border, width: tokens.borderWidth),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            ChronosIcon(icon, size: 16, color: textColor),
            SizedBox(width: context.space(2)),
            Flexible(
              child: Text(
                label,
                overflow: TextOverflow.ellipsis,
                style: context.text.labelMedium?.copyWith(
                  color: textColor,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _handleAuthorizedResetOnboarding() async {
    final auth = await authorizeOnboardingReset(
      context,
      cachedOnboarding: widget.onboardingState,
      onAntiCheatChanged: () {
        _refreshAntiCheat();
        _startStream();
      },
    );
    if (!auth.authorized || !mounted) return;
    await Future.sync(widget.onResetOnboarding);
    if (Platform.isAndroid) {
      await AndroidPlatformServices().syncParentalDeviceOwnerPolicies(
        false,
        guardianAuthorized: auth.guardianAuthorized,
      );
    }
  }

  void _handleMenuAction(String value) {
    switch (value) {
      case 'install_extensions':
        BrowserExtensionInstaller.installAll(
          isAntiCheatActive: _antiCheatState?.isActive ?? false,
          forceMandatory: true,
        ).then((res) => _showSnack(res.message, res.success));
        break;
      case 'reset_full':
        _handleQuickResetDb();
        break;
      case 'reset_daily':
        _handleQuickResetDaily();
        break;
      case 'unlock_ratchet':
        _handleQuickUnlockRatchet();
        break;
      case 'refill_tokens':
        _handleQuickRefillTokens();
        break;
      case 'debug_disable_anticheat':
        debugDisableAntiCheat().then((res) {
          _showSnack(res.message, res.success);
          notifyAntiCheatStateChanged();
          _refreshAntiCheat();
          _startStream();
        });
        break;
      case 'reset_onboarding':
        _handleAuthorizedResetOnboarding();
        break;
    }
  }

  List<PopupMenuEntry<String>> _buildMenuItems(BuildContext context, {bool isHalfScreen = false}) {
    final tokens = context.tokens;
    return [
      if (isHalfScreen) ...[
        PopupMenuItem(
          value: 'reset_onboarding',
          child: Row(
            children: [
              Icon(Icons.restart_alt, color: tokens.success, size: 20),
              SizedBox(width: context.space(2)),
              Expanded(child: Text(tr.refazerCadastroTrocarModo, overflow: TextOverflow.ellipsis)),
            ],
          ),
        ),
      ],
      if (ChronosProfile.isDev) ...[
      PopupMenuItem(
        value: 'debug_disable_anticheat',
        child: Row(
          children: [
            Icon(Icons.bug_report, color: tokens.info, size: 20),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.sairDoAntiCheatDebug, overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
      const PopupMenuDivider(),
      PopupMenuItem(
        value: 'reset_full',
        child: Row(
          children: [
            Icon(Icons.restore, color: tokens.danger, size: 20),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.reiniciarBancoCompleto, overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
      PopupMenuItem(
        value: 'reset_daily',
        child: Row(
          children: [
            Icon(Icons.history_toggle_off, color: tokens.info, size: 20),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.zerarConsumoDiario, overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
      PopupMenuItem(
        value: 'unlock_ratchet',
        child: Row(
          children: [
            Icon(Icons.lock_open, color: tokens.warning, size: 20),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.destravarCatracaP0(_activeEntityId), overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
      PopupMenuItem(
        value: 'refill_tokens',
        child: Row(
          children: [
            Icon(Icons.token, color: tokens.success, size: 20),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.restaurarTokens2, overflow: TextOverflow.ellipsis)),
          ],
        ),
      ),
      ],
    ];
  }

  void _toggleQuickTheme() async {
    final current = themeModeNotifier.value;
    final next = (current == ThemeMode.light) ? ThemeMode.dark : ThemeMode.light;
    final modeStr = next == ThemeMode.light ? 'light' : 'dark';
    themeModeNotifier.value = next;
    ChronosDaemonEvents.instance.noteLocalAppearanceWrite(themeMode: modeStr);
    await setThemeMode(mode: modeStr);
    if (mounted) setState(() {});
  }

  Widget _buildSidebarHeader(BuildContext context) {
    final t = context.tokens;
    final brandAccent = contrastRatio(t.primary, t.sidebarBg) >= 4.5 ? t.primary : t.text;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: EdgeInsets.all(context.space(4)),
          child: Row(
            children: [
              Container(
                padding: EdgeInsets.all(context.space(2)),
                decoration: BoxDecoration(
                  color: t.primary.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(t.radiusSm),
                ),
                child: ChronosIcon(ChronosGlyph.hourglass, color: brandAccent, size: 22),
              ),
              SizedBox(width: context.space(3)),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tr.chronos,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.titleMedium?.copyWith(
                        fontWeight: FontWeight.bold,
                        letterSpacing: 0.5,
                        color: t.text,
                      ),
                    ),
                    Text(
                      tr.focusEngine,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.labelSmall?.copyWith(
                        color: brandAccent,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
        Padding(
          padding: EdgeInsets.symmetric(
            horizontal: context.space(4),
            vertical: context.space(1),
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: _buildModeBadge(),
          ),
        ),
        SizedBox(height: context.space(2)),
      ],
    );
  }

  Widget _buildSidebarFooter(BuildContext context, {bool isCompact = false}) {
    final tokens = context.tokens;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    if (isCompact) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          A11ySafeTooltip(
            message: isDark ? tr.alternarParaModoClaro : tr.alternarParaModoEscuro,
            child: IconButton(
              icon: ChronosIcon(
                isDark ? ChronosGlyph.sun : ChronosGlyph.moon,
                size: 20,
                color: isDark ? tokens.warning : tokens.info,
              ),
              onPressed: _toggleQuickTheme,
            ),
          ),
          SizedBox(height: context.space(1)),
          _buildAntiCheatButton(isCompact: true),
        ],
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        A11ySafeTooltip(
          message: isDark ? tr.alternarParaModoClaro : tr.alternarParaModoEscuro,
          child: OutlinedButton.icon(
            style: OutlinedButton.styleFrom(
              padding: EdgeInsets.symmetric(
                horizontal: context.space(3),
                vertical: context.space(2),
              ),
              side: BorderSide(color: tokens.border, width: tokens.borderWidth),
            ),
            icon: ChronosIcon(
              isDark ? ChronosGlyph.sun : ChronosGlyph.moon,
              size: 16,
              color: isDark ? tokens.warning : tokens.info,
            ),
            label: Text(
              isDark ? tr.modoClaro : tr.modoEscuro,
              overflow: TextOverflow.ellipsis,
              style: context.text.labelMedium?.copyWith(color: tokens.text),
            ),
            onPressed: _toggleQuickTheme,
          ),
        ),
        SizedBox(height: context.space(2)),
        _buildAntiCheatButton(isCompact: false),
      ],
    );
  }

  Widget _buildDesktopHeader(BuildContext context, int selectedTabIndex) {
    final titles = [
      tr.tempoDeTelaFocoAoVivo,
      tr.estatisticasDeConsumoHistorico,
      tr.regrasDeBloqueioWhitelist,
      tr.configuracoesGeraisNotificacoes,
      if (_showDevices) tr.meusAparelhosTitulo,
      if (_showFamily) tr.familiaTitulo,
      if (_showQuarantine) tr.quarentenaModoNuke,
      if (ChronosProfile.isDev) tr.bancoDeDadosTestesSqlite,
    ];

    final t = context.tokens;

    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: context.space(5),
        vertical: context.space(3),
      ),
      decoration: BoxDecoration(
        color: t.headerBg,
        border: Border(bottom: BorderSide(color: t.border, width: t.borderWidth)),
      ),
      child: Row(
        children: [
          Expanded(
            child: Row(
              children: [
                Flexible(
                  child: Text(
                    titles[selectedTabIndex],
                    style: context.text.titleMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                      color: t.text,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                SizedBox(width: context.space(3)),
                Flexible(
                  child: ValueListenableBuilder<LiveEngineTick?>(
                    valueListenable: _tickNotifier,
                    builder: (context, tick, _) => _buildFocusBadge(tick ?? _latestTick),
                  ),
                ),
              ],
            ),
          ),

          // Ações do cabeçalho
          if (ChronosProfile.isDev && _antiCheatState?.isActive == true) ...[
            SizedBox(width: context.space(2)),
            A11ySafeTooltip(
              message: tr.debugSairDoAntiCheat,
              child: IconButton(
                icon: Icon(Icons.bug_report, color: t.info, size: 20),
                onPressed: () async {
                  final res = await debugDisableAntiCheat();
                  _showSnack(res.message, res.success);
                  await _refreshAntiCheat();
                  _startStream();
                },
              ),
            ),
          ],

          // Global actions menu: dev only (debug tools); "redo setup" is in Settings.
          if (ChronosProfile.isDev) ...[
            SizedBox(width: context.space(1)),
            A11ySafeTooltip(
              message: tr.acoesGlobais,
              child: PopupMenuButton<String>(
                icon: Icon(Icons.more_vert, color: t.mutedText),
                onSelected: _handleMenuAction,
                itemBuilder: (context) => _buildMenuItems(context),
              ),
            ),
          ],
        ],
      ),
    );
  }

  PreferredSizeWidget _buildMobileAppBar(BuildContext context, {required bool isHalfScreen, required bool isCompact}) {
    final tokens = context.tokens;
    final brandAccent = contrastRatio(tokens.primary, tokens.headerBg) >= 4.5
        ? tokens.primary
        : tokens.text;
    return AppBar(
      title: Row(
        children: [
          Container(
            padding: EdgeInsets.all(context.space(1)),
            decoration: BoxDecoration(
              color: tokens.primary.withValues(alpha: 0.16),
              borderRadius: BorderRadius.circular(tokens.radiusSm),
            ),
            child: ChronosIcon(ChronosGlyph.hourglass, color: brandAccent, size: 20),
          ),
          SizedBox(width: context.space(2)),
          Flexible(
            child: Text(
              tr.chronos,
              overflow: TextOverflow.ellipsis,
              style: context.text.titleMedium?.copyWith(
                fontWeight: FontWeight.bold,
                color: tokens.text,
              ),
            ),
          ),
          if (!isHalfScreen) ...[
            SizedBox(width: context.space(3)),
            Flexible(child: _buildModeBadge()),
          ],
          if (!isCompact) ...[
            SizedBox(width: context.space(2)),
            Flexible(
              child: ValueListenableBuilder<LiveEngineTick?>(
                valueListenable: _tickNotifier,
                builder: (context, tick, _) => _buildFocusBadge(tick ?? _latestTick),
              ),
            ),
          ],
        ],
      ),
      actions: [
        if (!isHalfScreen) ...[
          if (isCompact)
            A11ySafeTooltip(
              message: tr.telaDeCadastro,
              child: IconButton(
                icon: Icon(Icons.settings_backup_restore, color: brandAccent, size: 18),
                onPressed: _handleAuthorizedResetOnboarding,
              ),
            )
          else ...[
            OutlinedButton.icon(
              style: OutlinedButton.styleFrom(
                padding: EdgeInsets.symmetric(
                  horizontal: context.space(3),
                  vertical: context.space(2),
                ),
                side: BorderSide(color: tokens.border, width: tokens.borderWidth),
                foregroundColor: brandAccent,
              ),
              icon: const Icon(Icons.settings_backup_restore, size: 16),
              label: Text(
                tr.telaDeCadastro,
                style: context.text.labelMedium?.copyWith(
                  fontWeight: FontWeight.bold,
                  color: brandAccent,
                ),
              ),
              onPressed: _handleAuthorizedResetOnboarding,
            ),
            SizedBox(width: context.space(2)),
          ],
        ],

        // Navegador focado (Android)
        if (_isAndroid) ...[
          A11ySafeTooltip(
            message: tr.navegadorFocadoTitulo,
            child: IconButton(
              icon: Icon(Icons.public_rounded, color: brandAccent),
              onPressed: () {
                Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => const FocusedBrowserScreen(),
                  ),
                );
              },
            ),
          ),
        ],

        // Botão Anti-Burla
        _buildAntiCheatButton(isCompact: isHalfScreen || isCompact),
        SizedBox(width: context.space(1)),

        // Botão de Debug
        if (ChronosProfile.isDev && _antiCheatState?.isActive == true && !isHalfScreen)
          A11ySafeTooltip(
            message: tr.debugSairDoAntiCheatImediatamente,
            child: IconButton(
              icon: Icon(Icons.bug_report, color: tokens.info),
              onPressed: () async {
                final res = await debugDisableAntiCheat();
                _showSnack(res.message, res.success);
                await _refreshAntiCheat();
                _startStream();
              },
            ),
          ),

        if (ChronosProfile.isDev)
          A11ySafeTooltip(
            message: tr.acoesConfiguracao,
            child: PopupMenuButton<String>(
              icon: Icon(Icons.more_vert, color: tokens.mutedText),
              onSelected: _handleMenuAction,
              itemBuilder: (context) => _buildMenuItems(context, isHalfScreen: isHalfScreen),
            ),
          ),
        SizedBox(width: context.space(2)),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final tabCount = 4 +
        (_showDevices ? 1 : 0) +
        (_showFamily ? 1 : 0) +
        (_showQuarantine ? 1 : 0) +
        (ChronosProfile.isDev ? 1 : 0);

    final tabViews = [
      _buildDashboardTab(),
      const AnalyticsView(),
      RulesView(
        activeEntityId: _activeEntityId,
        onSelectEntity: (id) {
          _switchEntity(id);
          homeTabNotifier.value = 0;
        },
        onRulesUpdated: () {
          unawaited(_refreshGuardianManagedRules());
          _startStream();
        },
      ),
      GeneralSettingsView(
        onResetOnboarding: widget.onResetOnboarding,
        onSettingsChanged: () {
          _refreshAntiCheat();
          _startStream();
        },
      ),
      if (_showDevices) MyDevicesView(activeTab: homeTabNotifier, tabIndex: 4, onJoinedFamily: widget.onModeChanged),
      if (_showFamily)
        FamilyView(
          onRulesUpdated: () {
            unawaited(_refreshGuardianManagedRules());
            _startStream();
          },
          onLeftFamily: () => Future.sync(widget.onResetOnboarding),
        ),
      if (_showQuarantine) const QuarantineView(),
      if (ChronosProfile.isDev) SingleChildScrollView(
        padding: EdgeInsets.all(context.space(4)),
        child: DbTestPanel(
          activeEntityId: _activeEntityId,
          onDbChanged: () => _startStream(),
          onResetOnboarding: widget.onResetOnboarding,
          tickListenable: _tickNotifier,
          activeTabListenable: homeTabNotifier,
          devTabIndex: 4 + (_showDevices ? 1 : 0) + (_showFamily ? 1 : 0) + (_showQuarantine ? 1 : 0),
        ),
      ),
    ];

    final destinations = [
      ChronosDestination(
        icon: const ChronosIcon(ChronosGlyph.dashboard),
        selectedIcon: const ChronosIcon(ChronosGlyph.dashboard),
        label: tr.tempoDeTela,
        shortLabel: tr.tempo,
        subtitle: tr.monitorEmTempoReal,
      ),
      ChronosDestination(
        icon: const ChronosIcon(ChronosGlyph.chart),
        selectedIcon: const ChronosIcon(ChronosGlyph.chart),
        label: tr.estatisticas,
        shortLabel: tr.metricas,
        subtitle: tr.metricasDeConsumo,
      ),
      ChronosDestination(
        icon: const ChronosIcon(ChronosGlyph.rules),
        selectedIcon: const ChronosIcon(ChronosGlyph.rules),
        label: tr.regrasWhitelist,
        shortLabel: tr.regras,
        subtitle: tr.limitesEGrupos,
      ),
      ChronosDestination(
        icon: const ChronosIcon(ChronosGlyph.settings),
        selectedIcon: const ChronosIcon(ChronosGlyph.settings),
        label: tr.configuracoes,
        shortLabel: tr.ajustes,
        subtitle: tr.aparenciaEAlertas,
      ),
      if (_showDevices)
        ChronosDestination(
          icon: const Icon(Icons.devices_outlined),
          selectedIcon: const Icon(Icons.devices),
          label: tr.meusAparelhosTitulo,
          shortLabel: tr.meusAparelhosTitulo,
          subtitle: tr.meusAparelhosTitulo,
        ),
      if (_showFamily)
        ChronosDestination(
          icon: const ChronosIcon(ChronosGlyph.shieldCheck),
          selectedIcon: const ChronosIcon(ChronosGlyph.shieldCheck),
          label: tr.familiaTitulo,
          shortLabel: tr.familiaTitulo,
          subtitle: tr.familiaSubtitulo,
        ),
      if (_showQuarantine)
        ChronosDestination(
          icon: const ChronosIcon(ChronosGlyph.quarantine),
          selectedIcon: const ChronosIcon(ChronosGlyph.quarantine),
          label: tr.quarentena,
          shortLabel: tr.nuke,
          subtitle: tr.modoNukeBloqueios,
        ),
      if (ChronosProfile.isDev)
        ChronosDestination(
          icon: const ChronosIcon(ChronosGlyph.database),
          selectedIcon: const ChronosIcon(ChronosGlyph.database),
          label: tr.sqliteTestes,
          shortLabel: tr.sqlite,
          subtitle: tr.depuracaoDoBanco,
        ),
    ];

    final screenWidth = MediaQuery.sizeOf(context).width;
    final isCompact = screenWidth < 900;
    final isHalfScreen = screenWidth < 780;

    return ValueListenableBuilder<int>(
      valueListenable: homeTabNotifier,
      builder: (context, tabIndex, _) {
        final selectedTabIndex = (tabIndex >= 0 && tabIndex < tabCount) ? tabIndex : 0;
        return ChronosScaffold(
          destinations: destinations,
          selectedIndex: selectedTabIndex,
          onSelected: (index) => homeTabNotifier.value = index,
          pages: tabViews,
          header: _buildDesktopHeader(context, selectedTabIndex),
          appBar: _buildMobileAppBar(context, isHalfScreen: isHalfScreen, isCompact: isCompact),
          sidebarHeader: _buildSidebarHeader(context),
          sidebarFooter: _buildSidebarFooter(context),
          compactSidebarFooter: _buildSidebarFooter(context, isCompact: true),
        );
      },
    );
  }

  Widget _buildDashboardTab() {
    return ValueListenableBuilder<LiveEngineTick?>(
      valueListenable: _tickNotifier,
      builder: (context, liveTick, _) {
        final tokens = context.tokens;
        final tick = liveTick ?? _latestTick;

        if (tick == null) {
          return Center(
            child: Padding(
              padding: EdgeInsets.all(context.space(6)),
              child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  const SizedBox(
                    width: 36,
                    height: 36,
                    child: CircularProgressIndicator(strokeWidth: 2.5),
                  ),
                  SizedBox(height: context.space(4)),
                  Text(
                    tr.sincronizandoComOMotorDeMonitoramento,
                    style: context.text.bodyLarge?.copyWith(color: tokens.mutedText),
                    textAlign: TextAlign.center,
                  ),
                  SizedBox(height: context.space(4)),
                  FilledButton.tonal(
                    onPressed: _startStream,
                    child: Text(tr.tentarConectarAgora),
                  ),
                ],
              ),
            ),
          );
        }

        final isBlocked = tick.isBlocked;
        final isActiveNow = tick.isActiveNow;

        final currentEntity = tick.entityId.isEmpty
            ? (_activeEntityId == 'auto' ? 'youtube' : _activeEntityId)
            : tick.entityId;

        List<Map<String, dynamic>> activeSessions = [];
        if (tick.activeSessionsJson.isNotEmpty) {
          try {
            final parsed = jsonDecode(tick.activeSessionsJson);
            if (parsed is List) {
              activeSessions = parsed.map((e) => Map<String, dynamic>.from(e as Map)).toList();
            }
          } catch (_) {}
        }

        return Stack(
          children: [
            LayoutBuilder(
              builder: (context, constraints) {
                final isTwoColumn = constraints.maxWidth >= 880;
                final columnWidth = isTwoColumn
                    ? (constraints.maxWidth - 2 * context.space(5) - context.space(4)) / 2
                    : constraints.maxWidth - 2 * context.space(4);
                final isNarrowColumn = columnWidth < 440;
                final isNarrowBanner = constraints.maxWidth < 560;

                final bannerTextRow = Row(
                  children: [
                    ChronosIcon(ChronosGlyph.touch, size: 18, color: tokens.info),
                    SizedBox(width: context.space(2)),
                    Expanded(
                      child: Text(
                        tr.etapaInicialTesteAQualquerMomento,
                        style: context.text.bodySmall?.copyWith(color: tokens.text),
                      ),
                    ),
                  ],
                );

                final bannerButton = FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    padding: EdgeInsets.symmetric(
                      horizontal: context.space(3),
                      vertical: context.space(2),
                    ),
                  ),
                  icon: const ChronosIcon(ChronosGlyph.refresh, size: 16),
                  label: Text(
                    tr.voltarAoCadastro,
                    // No color: the button foreground must win (textTheme styles carry onSurface).
                    style: TextStyle(fontSize: context.text.labelMedium?.fontSize, fontWeight: FontWeight.bold),
                  ),
                  onPressed: _handleAuthorizedResetOnboarding,
                );

                final onboardingBanner = Container(
                  margin: EdgeInsets.only(bottom: context.space(3)),
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(3),
                    vertical: context.space(2),
                  ),
                  decoration: BoxDecoration(
                    color: tokens.info.withValues(alpha: 0.10),
                    borderRadius: BorderRadius.circular(tokens.radiusMd),
                    border: Border.all(
                      color: tokens.info.withValues(alpha: 0.4),
                      width: tokens.borderWidth,
                    ),
                  ),
                  child: isNarrowBanner
                      ? Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            bannerTextRow,
                            SizedBox(height: context.space(2)),
                            Align(
                              alignment: Alignment.centerRight,
                              child: bannerButton,
                            ),
                          ],
                        )
                      : Row(
                          children: [
                            Expanded(child: bannerTextRow),
                            SizedBox(width: context.space(2)),
                            bannerButton,
                          ],
                        ),
                );

                final Widget? multiSessionBanner = activeSessions.length > 1
                    ? Container(
                        margin: EdgeInsets.only(bottom: context.space(3)),
                        padding: EdgeInsets.symmetric(
                          horizontal: context.space(3),
                          vertical: context.space(2),
                        ),
                        decoration: BoxDecoration(
                          color: tokens.info.withValues(alpha: 0.14),
                          borderRadius: BorderRadius.circular(tokens.radiusMd),
                          border: Border.all(color: tokens.info, width: tokens.borderWidth),
                        ),
                        child: Row(
                          children: [
                            ChronosIcon(ChronosGlyph.lightning, color: tokens.info, size: 22),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                tr.p0SessoesAtivasSimultaneamenteOTempo(activeSessions.length),
                                style: context.text.bodyMedium?.copyWith(
                                  color: tokens.info,
                                  fontWeight: FontWeight.bold,
                                ),
                              ),
                            ),
                          ],
                        ),
                      )
                    : null;

                final sessionsContent = Column(
                  children: [
                    if (activeSessions.length > 1) ...[
                      multiSessionBanner!,
                      ...activeSessions.map((s) => Padding(
                            padding: EdgeInsets.only(bottom: context.space(3)),
                            child: _SessionCard(data: s, stretch: false),
                          )),
                    ] else if (activeSessions.length == 1) ...[
                      _SessionCard(data: activeSessions.first, stretch: false),
                    ] else ...[
                      _LiveMonitorCard(tick: tick, isNarrow: isNarrowColumn, stretch: false),
                    ],
                  ],
                );

                final isGuardianManaged =
                    _guardianManagedRuleIds.contains(currentEntity.toLowerCase());
                final devControls = <Widget>[
                    if (ChronosProfile.isDev) _QuotaControlsCard(
                      activeEntityId: currentEntity,
                      isBlocked: isBlocked,
                      isGuardianManaged: isGuardianManaged,
                      onQuotaChanged: _showSnack,
                      onStreamRestart: _startStream,
                    ),
                    if (ChronosProfile.isDev) SizedBox(height: context.space(4)),
                    if (ChronosProfile.isDev) DbTestPanel(
                      activeEntityId: currentEntity,
                      onDbChanged: _startStream,
                      onResetOnboarding: widget.onResetOnboarding,
                      tickListenable: _tickNotifier,
                    ),
                ];
                final controlsContent = Column(
                  children: [
                    const PomodoroCard(),
                    SizedBox(height: context.space(4)),
                    ...devControls,
                  ],
                );

                final portBusyBanner = ValueListenableBuilder<bool>(
                  valueListenable: WebBlockServer.portBusyNotifier,
                  builder: (context, isBusy, _) {
                    if (!isBusy) return const SizedBox.shrink();
                    return Container(
                      margin: EdgeInsets.only(bottom: context.space(3)),
                      padding: EdgeInsets.symmetric(
                        horizontal: context.space(3),
                        vertical: context.space(2),
                      ),
                      decoration: BoxDecoration(
                        color: tokens.danger.withValues(alpha: 0.14),
                        borderRadius: BorderRadius.circular(tokens.radiusMd),
                        border: Border.all(color: tokens.danger, width: tokens.borderWidth),
                      ),
                      child: Row(
                        children: [
                          ChronosIcon(ChronosGlyph.warning, size: 18, color: tokens.danger),
                          SizedBox(width: context.space(2)),
                          Expanded(
                            child: Text(
                              tr.portaOcupadaAviso(WebBlockServer.port),
                              style: context.text.bodySmall?.copyWith(color: tokens.danger),
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                );

                final reconnectBanner = ValueListenableBuilder<bool>(
                  valueListenable: _isStreamErrorNotifier,
                  builder: (context, hasErr, _) {
                    if (!hasErr) return const SizedBox.shrink();
                    return Container(
                      margin: EdgeInsets.only(bottom: context.space(3)),
                      padding: EdgeInsets.symmetric(
                        horizontal: context.space(3),
                        vertical: context.space(2),
                      ),
                      decoration: BoxDecoration(
                        color: tokens.warning.withValues(alpha: 0.14),
                        borderRadius: BorderRadius.circular(tokens.radiusMd),
                        border: Border.all(color: tokens.warning, width: tokens.borderWidth),
                      ),
                      child: Row(
                        children: [
                          SizedBox(
                            width: 14,
                            height: 14,
                            child: CircularProgressIndicator(strokeWidth: 2, color: tokens.warning),
                          ),
                          SizedBox(width: context.space(2)),
                          Expanded(
                            child: Text(
                              tr.sincronizandoComOMotorDeMonitoramento,
                              style: context.text.bodySmall?.copyWith(color: tokens.warning),
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                );

                if (isTwoColumn) {
                  return SingleChildScrollView(
                    padding: EdgeInsets.all(context.space(5)),
                    child: Column(
                      children: [
                        const AccessibilityOffBanner(),
                        portBusyBanner,
                        reconnectBanner,
                        onboardingBanner,
                        ?multiSessionBanner,
                        // Primary card (detected group, or the live monitor) and the Pomodoro
                        // share one row with the same width and the height of the taller one.
                        IntrinsicHeight(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Expanded(
                                child: activeSessions.isNotEmpty
                                    ? _SessionCard(data: activeSessions.first, stretch: true)
                                    : _LiveMonitorCard(tick: tick, isNarrow: isNarrowColumn, stretch: true),
                              ),
                              SizedBox(width: context.space(4)),
                              const Expanded(child: PomodoroCard()),
                            ],
                          ),
                        ),
                        for (final extra in activeSessions.skip(1)) ...[
                          SizedBox(height: context.space(3)),
                          _SessionCard(data: extra, stretch: false),
                        ],
                        SizedBox(height: context.space(4)),
                        _TodaySummaryCard(
                          analytics: _analyticsSummary,
                          streak: _streak,
                          liveTick: tick,
                        ),
                        if (devControls.isNotEmpty) SizedBox(height: context.space(4)),
                        ...devControls,
                      ],
                    ),
                  );
                }

                return SingleChildScrollView(
                  padding: EdgeInsets.all(context.space(4)),
                  child: Column(
                    children: [
                      const AccessibilityOffBanner(),
                      portBusyBanner,
                      reconnectBanner,
                      onboardingBanner,
                      sessionsContent,
                      SizedBox(height: context.space(4)),
                      _TodaySummaryCard(
                        analytics: _analyticsSummary,
                        streak: _streak,
                        liveTick: tick,
                      ),
                      SizedBox(height: context.space(4)),
                      controlsContent,
                    ],
                  ),
                );
              },
            ),

            // Overlay em tela cheia apenas quando bloqueado e ativo para APLICATIVOS nativos (não sites)
            if (isBlocked && isActiveNow && tick.targetType != 'SITE')
              FocusOverlay(
                tick: tick,
                isGuardianManaged: _guardianManagedRuleIds.contains(tick.entityId.toLowerCase()),
                onEmergencyTokenUsed: _startStream,
              ),
          ],
        );
      },
    );
  }
}

class _SessionCard extends StatelessWidget {
  final Map<String, dynamic> data;

  /// True when the card shares a row with the Pomodoro (bounded height): the content is
  /// spread over that height instead of leaving a gap at the bottom.
  final bool stretch;

  const _SessionCard({required this.data, this.stretch = false});

  String _formatTime(int totalSeconds) {
    final hours = (totalSeconds ~/ 3600).toString().padLeft(2, '0');
    final minutes = ((totalSeconds % 3600) ~/ 60).toString().padLeft(2, '0');
    final seconds = (totalSeconds % 60).toString().padLeft(2, '0');
    return '$hours:$minutes:$seconds';
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final displayName = data['display_name']?.toString() ?? tr.sessao;
    final isBlocked = data['is_blocked'] == true;
    final remainingSeconds = (data['remaining_seconds'] as num?)?.toInt() ?? 0;
    final totalQuota = (data['daily_quota_seconds'] as num?)?.toInt() ?? 0;
    final consumed = (data['consumed_seconds'] as num?)?.toInt() ?? 0;
    final targetType = data['target_type']?.toString() ?? 'GROUP';
    final detectedLabel = data['detected_activity_label']?.toString() ?? tr.emExecucao;
    final iconName = data['icon']?.toString();

    final Color statusColor = isBlocked ? tokens.danger : tokens.success;
    final Color borderColor = isBlocked
        ? tokens.danger
        : (targetType == 'SITE_GROUP' ? tokens.info : tokens.border);
    final double progress = totalQuota > 0 ? (consumed / totalQuota).clamp(0.0, 1.0) : 0.0;

    final Color? cardBg = isBlocked
        ? Color.alphaBlend(tokens.danger.withValues(alpha: 0.10), tokens.cardBg)
        : null;
    final Color badgeBg = isBlocked ? tokens.danger : tokens.success;

    return ChronosCard(
      color: cardBg,
      padding: EdgeInsets.all(homeCardPadding(context)),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        side: BorderSide(
          color: borderColor,
          width: isBlocked ? (tokens.borderWidth > 1.5 ? tokens.borderWidth : 1.5) : tokens.borderWidth,
        ),
      ),
      child: Column(
        children: [
          HomeCardHeader(
            icon: resolveRuleIcon(
              iconName,
              targetType: targetType,
              isBlocked: isBlocked,
              style: tokens.iconWeight,
            ),
            iconColor: statusColor,
            title: displayName,
            badgeLabel: isBlocked ? tr.statusBloqueado : tr.tempoAtivo,
            badgeColor: badgeBg,
          ),
          SizedBox(height: context.space(3)),
          HomeHeroTime(text: _formatTime(remainingSeconds), color: statusColor),
          SizedBox(height: context.space(2)),
          HomeProgressBar(value: progress, color: statusColor),
          SizedBox(height: context.space(2)),
          SizedBox(
            width: double.infinity,
            child: Wrap(
              alignment: WrapAlignment.spaceBetween,
              spacing: context.space(2),
              runSpacing: context.space(1),
              children: [
                Text(
                  tr.consumidoHojeP0(_formatTime(consumed)),
                  style: context.text.labelSmall?.copyWith(
                    color: tokens.mutedText,
                    fontFamily: tokens.fontMono,
                  ),
                ),
                Text(
                  tr.limiteP0P1(_formatTime(totalQuota), (progress * 100).toStringAsFixed(1)),
                  style: context.text.labelSmall?.copyWith(
                    color: tokens.mutedText,
                    fontFamily: tokens.fontMono,
                  ),
                ),
              ],
            ),
          ),
          SizedBox(height: context.space(3)),
          if (stretch) const Spacer() else SizedBox(height: context.space(3)),
          Container(
            padding: EdgeInsets.symmetric(
              horizontal: context.space(3),
              vertical: context.space(1),
            ),
            decoration: BoxDecoration(
              color: tokens.mutedBg,
              borderRadius: BorderRadius.circular(tokens.radiusSm),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.radar, size: 14, color: tokens.success),
                SizedBox(width: context.space(2)),
                Flexible(
                  child: Text(
                    detectedLabel,
                    style: context.text.bodySmall?.copyWith(color: tokens.text),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _LiveMonitorCard extends StatelessWidget {
  final LiveEngineTick? tick;

  /// Decided by the parent from the column width: a LayoutBuilder here would break the
  /// IntrinsicHeight that gives this card and the Pomodoro the same height.
  final bool isNarrow;

  /// See [_SessionCard.stretch].
  final bool stretch;

  const _LiveMonitorCard({required this.tick, required this.isNarrow, this.stretch = false});

  String _formatTime(int totalSeconds) {
    final hours = (totalSeconds ~/ 3600).toString().padLeft(2, '0');
    final minutes = ((totalSeconds % 3600) ~/ 60).toString().padLeft(2, '0');
    final seconds = (totalSeconds % 60).toString().padLeft(2, '0');
    return '$hours:$minutes:$seconds';
  }

  @override
  Widget build(BuildContext context) {
    if (tick == null) {
      return ChronosCard(
        padding: EdgeInsets.all(context.space(7)),
        child: const Center(child: CircularProgressIndicator()),
      );
    }

    final tokens = context.tokens;
    final t = tick!;
    final isBlocked = t.isBlocked;
    final nowEpoch = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    final isRatchetLocked = t.ratchetLockedUntilUtc != null &&
        t.ratchetLockedUntilUtc! > nowEpoch;

    final Color statusColor = isBlocked
        ? tokens.danger
        : (t.isBackgroundPlayback
            ? tokens.info
            : (t.isActiveNow ? tokens.success : tokens.mutedText));

    final totalQuota = t.dailyQuotaSeconds;
    final consumed = t.consumedSeconds;
    final double progress = totalQuota > 0 ? (consumed / totalQuota).clamp(0.0, 1.0) : 0.0;

    final Color? cardBg = isBlocked
        ? Color.alphaBlend(tokens.danger.withValues(alpha: 0.10), tokens.cardBg)
        : null;

    return ChronosCard(
      color: cardBg,
      shape: isBlocked
          ? RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(tokens.radiusMd),
              side: BorderSide(color: tokens.danger, width: tokens.borderWidth),
            )
          : null,
      padding: EdgeInsets.all(homeCardPadding(context)),
      child: Builder(
        builder: (context) {
          final titleRow = Row(
            children: [
              ChronosIcon(
                isBlocked ? ChronosGlyph.prohibit : ChronosGlyph.shieldCheck,
                color: statusColor,
                size: 32,
              ),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(
                  t.displayName,
                  overflow: TextOverflow.ellipsis,
                  style: context.text.titleLarge?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
              ),
            ],
          );

          final badgesWrap = Wrap(
            spacing: context.space(2),
            runSpacing: context.space(1),
            children: [
              if (isRatchetLocked)
                Container(
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(2),
                    vertical: context.space(1),
                  ),
                  decoration: BoxDecoration(
                    color: tokens.warning.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(tokens.radiusLg),
                    border: Border.all(color: tokens.warning, width: tokens.borderWidth),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      ChronosIcon(ChronosGlyph.timer, size: 14, color: tokens.warning),
                      SizedBox(width: context.space(1)),
                      Text(
                        tr.catracaAtiva,
                        style: context.text.labelSmall?.copyWith(
                          color: tokens.warning,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                    ],
                  ),
                ),
              Container(
                padding: EdgeInsets.symmetric(
                  horizontal: context.space(2),
                  vertical: context.space(1),
                ),
                decoration: BoxDecoration(
                  color: tokens.info.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(tokens.radiusLg),
                  border: Border.all(color: tokens.info, width: tokens.borderWidth),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.vpn_key, size: 14, color: tokens.info),
                    SizedBox(width: context.space(1)),
                    Text(
                      tr.tokensP02(t.emergencyTokensRemaining),
                      style: context.text.labelSmall?.copyWith(
                        color: tokens.info,
                        fontWeight: FontWeight.bold,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          );

          return Column(
            // Side by side with the Pomodoro (bounded height): spread the blocks instead of
            // leaving one big gap under the activity line.
            mainAxisAlignment: stretch ? MainAxisAlignment.spaceBetween : MainAxisAlignment.start,
            children: [
              if (isNarrow) ...[
                titleRow,
                SizedBox(height: context.space(2)),
                Align(alignment: Alignment.centerLeft, child: badgesWrap),
              ] else
                Row(
                  mainAxisAlignment: MainAxisAlignment.spaceBetween,
                  children: [
                    Expanded(child: titleRow),
                    SizedBox(width: context.space(2)),
                    Flexible(child: badgesWrap),
                  ],
                ),
              SizedBox(height: context.space(5)),
              FittedBox(
                fit: BoxFit.scaleDown,
                child: Text(
                  _formatTime(t.remainingSeconds),
                  style: context.text.displayLarge?.copyWith(
                    fontWeight: FontWeight.w900,
                    fontFamily: tokens.fontMono,
                    letterSpacing: 2,
                    color: statusColor,
                  ),
                ),
              ),
              SizedBox(height: context.space(2)),
              ClipRRect(
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                child: LinearProgressIndicator(
                  value: progress,
                  minHeight: 8,
                  backgroundColor: tokens.mutedBg,
                  valueColor: AlwaysStoppedAnimation<Color>(
                    isBlocked ? tokens.danger : tokens.success,
                  ),
                ),
              ),
              SizedBox(height: context.space(2)),
              SizedBox(
                width: double.infinity,
                child: Wrap(
                  alignment: WrapAlignment.spaceBetween,
                  spacing: context.space(2),
                  runSpacing: context.space(1),
                  children: [
                    Text(
                      tr.consumidoHojeP0(_formatTime(consumed)),
                      style: context.text.bodySmall?.copyWith(
                        color: tokens.mutedText,
                        fontFamily: tokens.fontMono,
                      ),
                    ),
                    Text(
                      tr.limiteDeTempoDeTelaP0(_formatTime(totalQuota), (progress * 100).toStringAsFixed(1)),
                      style: context.text.bodySmall?.copyWith(
                        color: tokens.mutedText,
                        fontFamily: tokens.fontMono,
                      ),
                    ),
                  ],
                ),
              ),
              SizedBox(height: context.space(4)),
              Container(
                padding: EdgeInsets.symmetric(
                  horizontal: context.space(3),
                  vertical: context.space(2),
                ),
                decoration: BoxDecoration(
                  color: tokens.mutedBg,
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(
                      t.isActiveNow ? Icons.radar : Icons.nightlight_round,
                      size: 16,
                      color: statusColor,
                    ),
                    SizedBox(width: context.space(2)),
                    Flexible(
                      child: Text(
                        t.detectedActivityLabel,
                        style: context.text.bodyMedium?.copyWith(color: tokens.text),
                        textAlign: TextAlign.center,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                ),
              ),
            ],
          );
        },
      ),
    );
  }
}

class _QuotaControlsCard extends StatelessWidget {
  final String activeEntityId;
  final bool isBlocked;
  final bool isGuardianManaged;
  final void Function(String msg, bool success) onQuotaChanged;
  final VoidCallback onStreamRestart;

  const _QuotaControlsCard({
    required this.activeEntityId,
    required this.isBlocked,
    this.isGuardianManaged = false,
    required this.onQuotaChanged,
    required this.onStreamRestart,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return ChronosCard(
      padding: EdgeInsets.all(context.space(4)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            tr.controlesDeTempoDeTelaCatraca,
            style: context.text.titleSmall?.copyWith(
              fontWeight: FontWeight.bold,
              color: tokens.text,
            ),
          ),
          SizedBox(height: context.space(3)),
          LayoutBuilder(
            builder: (context, constraints) {
              final isFullWidth = constraints.maxWidth < 380;
              final btnList = <Widget>[
                OutlinedButton.icon(
                  icon: const Icon(Icons.bolt, size: 18),
                  label: Text(tr.reduzirTempoDeTelaTeste15s),
                  onPressed: () async {
                    final res = await changeQuota(
                      entityId: activeEntityId,
                      newQuotaSeconds: 15,
                    );
                    onQuotaChanged(res.message, res.success);
                    onStreamRestart();
                  },
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.add_circle_outline, size: 18),
                  label: Text(tr.tentarAumentarTempoDeTela2h),
                  onPressed: () async {
                    final res = await changeQuota(
                      entityId: activeEntityId,
                      newQuotaSeconds: 7200,
                    );
                    onQuotaChanged(res.message, res.success);
                    onStreamRestart();
                  },
                ),
                FilledButton.tonalIcon(
                  icon: const Icon(Icons.lock_clock, size: 18),
                  label: Text(tr.trancarCatraca24h),
                  onPressed: () async {
                    final ok = await lockRatchet(
                      entityId: activeEntityId,
                      hours: 24,
                    );
                    if (ok) {
                      onQuotaChanged(tr.catracaTrancadaPor24hAumentosProibidos, true);
                      onStreamRestart();
                    }
                  },
                ),
                if (isBlocked && !isGuardianManaged)
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: tokens.warning,
                      foregroundColor: context.onColor(tokens.warning),
                    ),
                    icon: const Icon(Icons.warning_amber, size: 18),
                    label: Text(tr.usarTokenDeEmergencia1h),
                    onPressed: () async {
                      final res = await consumeEmergencyToken(entityId: activeEntityId);
                      onQuotaChanged(res.message, res.success);
                      onStreamRestart();
                    },
                  ),
              ];

              final buttonsWidget = isFullWidth
                  ? Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final btn in btnList)
                          Padding(
                            padding: EdgeInsets.only(bottom: context.space(2)),
                            child: btn,
                          ),
                      ],
                    )
                  : Wrap(
                      spacing: context.space(2),
                      runSpacing: context.space(2),
                      children: btnList,
                    );

              if (isBlocked && isGuardianManaged) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    buttonsWidget,
                    SizedBox(height: context.space(2)),
                    Text(
                      tr.regrasDoResponsavelNaoAceitamToken,
                      style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                    ),
                  ],
                );
              }

              return buttonsWidget;
            },
          ),
        ],
      ),
    );
  }
}

/// Início: today's total + the most used entities (last 7 days, as the summary provides).
class _TodaySummaryCard extends StatelessWidget {
  final AnalyticsSummaryDto? analytics;
  final StreakDto? streak;
  final LiveEngineTick? liveTick;

  const _TodaySummaryCard({
    required this.analytics,
    this.streak,
    required this.liveTick,
  });

  static String _fmt(int secs) {
    final h = secs ~/ 3600;
    final m = (secs % 3600) ~/ 60;
    return h > 0 ? '${h}h ${m.toString().padLeft(2, '0')}m' : '${m}m';
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final a = analytics;
    final today = a?.totalConsumedTodaySeconds.toInt() ?? 0;
    final top = (a?.topEntities7D ?? const <TopEntityDto>[]).take(3).toList();
    final s = streak;
    final current = s?.current ?? 0;
    final best = s?.best ?? 0;
    final streakText = AppLocalizations.of(context).homeStreakLabel(current, best);

    return ChronosCard(
      padding: EdgeInsets.all(homeCardPadding(context)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          HomeCardHeader(
            icon: Icons.today_outlined,
            iconColor: tokens.info,
            title: tr.homeHoje,
            badgeLabel: '${tr.homeTotalHoje}: ${_fmt(today)}',
            badgeColor: tokens.mutedBg,
          ),
          SizedBox(height: context.space(3)),
          Container(
            width: double.infinity,
            padding: EdgeInsets.symmetric(
              horizontal: context.space(3),
              vertical: context.space(2),
            ),
            decoration: BoxDecoration(
              color: tokens.mutedBg,
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(
                color: tokens.border.withValues(alpha: 0.5),
                width: tokens.borderWidth,
              ),
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    streakText,
                    style: context.text.bodySmall?.copyWith(
                      color: tokens.text,
                      fontWeight: FontWeight.w600,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
          ),
          SizedBox(height: context.space(3)),
          if (top.isEmpty)
            Text(tr.homeNenhumUsoHoje, style: context.text.bodySmall?.copyWith(color: tokens.mutedText))
          else ...[
            Text(tr.homeTopDistracoes, style: context.text.labelSmall?.copyWith(color: tokens.mutedText)),
            SizedBox(height: context.space(2)),
            for (final e in top)
              Padding(
                padding: EdgeInsets.only(bottom: context.space(2)),
                child: Row(
                  children: [
                    Expanded(
                      child: Text(
                        e.displayName,
                        overflow: TextOverflow.ellipsis,
                        style: context.text.bodyMedium?.copyWith(color: tokens.text),
                      ),
                    ),
                    SizedBox(width: context.space(2)),
                    Text(
                      _fmt(e.consumedSeconds.toInt()),
                      style: context.text.bodyMedium?.copyWith(fontFamily: tokens.fontMono, color: tokens.text),
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
    );
  }
}


/// Wraps the root app content with clamped text scaling, adaptive theme, and
/// screen-block guard.
Widget buildChronosAppContent(BuildContext context, Widget? child) {
  final mediaQuery = MediaQuery.of(context);
  final Widget inner = ChronosAdaptiveTheme(child: ScreenBlockGuard(child: child!));
  // CRASH-A11Y-W2: TooltipVisibility fica SEMPRE na árvore (só muda `visible`) para não reconstruir o app ao ligar a semântica.
  final Widget content = A11yTooltipGate(
    child: Builder(
      builder: (ctx) => TooltipVisibility(visible: !tooltipsUnsafeOf(ctx), child: inner),
    ),
  );
  return MediaQuery(
    data: mediaQuery.copyWith(
      textScaler: mediaQuery.textScaler.clamp(minScaleFactor: 0.9, maxScaleFactor: 1.15),
    ),
    child: content,
  );
}
