// ignore_for_file: deprecated_member_use
import 'package:chronos_app/services/app_locale.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/material.dart';
import 'widgets/screen_block_overlay.dart';
import 'widgets/rule_icons.dart';
import 'theme/chronos_icons.dart';
import 'services/chronos_guard_service.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart' show ExternalLibrary;
import 'package:path_provider/path_provider.dart';
import 'package:window_manager/legacy.dart';
import 'package:chronos_app/screens/onboarding_screen.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_daemon_service.dart';
import 'package:chronos_app/services/app_lifecycle_service.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/history.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/widgets/anti_cheat_dialog.dart';
import 'package:chronos_app/widgets/analytics_view.dart';
import 'package:chronos_app/widgets/db_test_panel.dart';
import 'package:chronos_app/widgets/focus_overlay.dart';
import 'package:chronos_app/widgets/quarantine_view.dart';
import 'package:chronos_app/widgets/rules_view.dart';
import 'package:chronos_app/widgets/chronos_card.dart';
import 'package:chronos_app/widgets/pomodoro_card.dart';
import 'package:chronos_app/widgets/home_card_parts.dart';
import 'package:chronos_app/widgets/chronos_scaffold.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/theme/adaptive_theme.dart';
import 'package:chronos_app/widgets/general_settings_view.dart';
import 'package:chronos_app/widgets/update_dialog.dart';
import 'package:chronos_app/widgets/uninstall_dialog.dart';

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
  await windowManager.ensureInitialized();
  await RustLib.init(externalLibrary: _resolveBundledRustLibrary());
  setChronosProfile(dev: ChronosProfile.isDev);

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

  final dir = await getApplicationDocumentsDirectory();
  chronosDbPath = '${dir.path}/${ChronosProfile.dbFileName}';
  await ChronosDaemonService.ensureBackgroundDaemonRunning(dbPath: chronosDbPath);
  final dbOk = await setupDatabase(appDataDir: dir.path);
  await _loadAppLanguage();
  await WebBlockServer.start(port: ChronosProfile.apiPort);
  if (!ChronosProfile.isDev) BrowserExtensionInstaller.ensureExtensionUpdateFrequencyFlags();
  if (!BrowserExtensionInstaller.hasUserRemovedExtensionFlag()) {
    unawaited(BrowserExtensionInstaller.installAll());
  }

  runApp(ChronosApp(isDbReady: dbOk));
}

class ChronosApp extends StatefulWidget {
  final bool isDbReady;
  const ChronosApp({super.key, required this.isDbReady});

  @override
  State<ChronosApp> createState() => _ChronosAppState();
}

class _ChronosAppState extends State<ChronosApp> {
  bool _loading = true;
  bool _isOnboarded = false;
  OnboardingStateDto? _onboardingState;
  int _themeLoadGen = 0;

  @override
  void initState() {
    super.initState();
    _loadTheme();
    _checkOnboarding();
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
    ChronosDaemonEvents.instance.start();
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    unawaited(ChronosDaemonEvents.instance.stop());
    super.dispose();
  }

  Future<void> _onDaemonStateChanged() async {
    await _loadTheme();
    if (!_isOnboarded) return;
    try {
      final lang = await getPrimaryLanguage();
      final nextLocale = localeForCode(lang);
      if (appLocale.value != nextLocale) {
        appLocale.value = nextLocale;
      }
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

  Future<void> _checkOnboarding() async {
    if (!widget.isDbReady) {
      if (mounted) setState(() => _loading = false);
      return;
    }
    try {
      final s = await getOnboardingState();
      if (mounted) {
        setState(() {
          _onboardingState = s;
          _isOnboarded = s.isOnboarded;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _onCompleted() {
    _checkOnboarding();
  }

  void _resetToOnboarding() async {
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
          builder: (context, child) {
            final mediaQuery = MediaQuery.of(context);
            return MediaQuery(
              data: mediaQuery.copyWith(
                textScaler: mediaQuery.textScaler.clamp(minScaleFactor: 0.9, maxScaleFactor: 1.15),
              ),
              child: ChronosAdaptiveTheme(child: ScreenBlockGuard(child: child!)),
            );
          },
          themeMode: themeMode,
          theme: styleSpec.toThemeData(Brightness.light),
          darkTheme: styleSpec.toThemeData(Brightness.dark),
          themeAnimationDuration: Duration.zero,
          home: _loading
              ? const Scaffold(body: Center(child: CircularProgressIndicator()))
              : (!_isOnboarded
                  ? OnboardingScreen(onOnboardingCompleted: _onCompleted)
                  : HomeScreen(
                      isDbReady: widget.isDbReady,
                      onboardingState: _onboardingState,
                      onResetOnboarding: _resetToOnboarding,
                    )),
        );
      },
      ),
    ),
    );
  }
}

class HomeScreen extends StatefulWidget {
  final bool isDbReady;
  final OnboardingStateDto? onboardingState;
  final VoidCallback onResetOnboarding;

  const HomeScreen({
    super.key,
    required this.isDbReady,
    required this.onboardingState,
    required this.onResetOnboarding,
  });

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  /// Quarantine (approve / block programs from temp and download folders) is a
  /// parental tool: hidden in self-control mode.
  bool get _showQuarantine => widget.onboardingState?.appMode == 'PARENTAL';
  String _activeEntityId = 'auto'; // 100% Automático via engine::tick_auto()
  StreamSubscription<LiveEngineTick>? _trackingSubscription;
  final ValueNotifier<LiveEngineTick?> _tickNotifier = ValueNotifier<LiveEngineTick?>(null);
  final ValueNotifier<bool> _isStreamErrorNotifier = ValueNotifier<bool>(false);
  bool _isOverlayActive = false;
  AntiCheatStateDto? _antiCheatState;
  LiveEngineTick? _latestTick;
  AnalyticsSummaryDto? _analyticsSummary;
  StreakDto? _streak;
  Timer? _nukeTicker;
  Timer? _extensionRepairTimer;
  Timer? _reconnectTimer;
  bool _isReconnectingStream = false;
  int _streamGeneration = 0;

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
    _initHomeAndExtensions();
    _startStream();
    _loadAnalyticsSummary();
    // Self-update: ask once per app start when a newer signed release exists.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(checkAndPromptForUpdate(context));
    });
    // "Desinstalar Chronos…" from the tray menu.
    AppLifecycleService.instance.uninstallRequests.addListener(_onUninstallRequested);
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);

    _nukeTicker = Timer.periodic(const Duration(seconds: 1), (_) {
      if (_antiCheatState != null && _antiCheatState!.mode == 'NUKE' && _antiCheatState!.nukeRemainingSeconds > 0) {
        setState(() {
          final rem = _antiCheatState!.nukeRemainingSeconds - 1;
          _antiCheatState = AntiCheatStateDto(
            isActive: rem > 0,
            mode: rem > 0 ? 'NUKE' : 'OFF',
            nukeRemainingSeconds: rem > 0 ? rem : 0,
            challengeText: _stateTextOrEmpty(_antiCheatState!.challengeText),
          );
        });
      }
    });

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
    }
  }

  String _stateTextOrEmpty(String text) => text;

  void _onUninstallRequested() {
    if (mounted) showUninstallDialog(context);
  }

  void _onDaemonStateChanged() {
    if (mounted) _refreshAntiCheat();
  }

  Future<void> _initHomeAndExtensions() async {
    await _refreshAntiCheat();
    if (Platform.environment.containsKey('FLUTTER_TEST')) return;
    final isAcActive = _antiCheatState?.isActive ?? false;
    if (isAcActive || !BrowserExtensionInstaller.hasUserRemovedExtensionFlag()) {
      await BrowserExtensionInstaller.installAll(
        isAntiCheatActive: isAcActive,
        forceMandatory: isAcActive,
      );
    }
  }

  @override
  void didUpdateWidget(HomeScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!oldWidget.isDbReady && widget.isDbReady) {
      _startStream();
      _loadAnalyticsSummary();
    }
  }

  @override
  void dispose() {
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    AppLifecycleService.instance.uninstallRequests.removeListener(_onUninstallRequested);
    _trackingSubscription?.cancel();
    _trackingSubscription = null;
    _tickNotifier.dispose();
    _isStreamErrorNotifier.dispose();
    _nukeTicker?.cancel();
    _extensionRepairTimer?.cancel();
    _reconnectTimer?.cancel();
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
          final isSite = tick.targetType == 'SITE';

          if (!isSite) {
            _enforceWindowOverlay(isBlocked && isActiveNow);
          } else {
            _enforceWindowOverlay(false);
            if (isBlocked && isActiveNow) {
              _notifySiteBlockedInBrowser(tick.entityId);
            }
          }

          // Notificações de sessões ativas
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
    if (_isReconnectingStream || !mounted) return;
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
      return IconButton(
        tooltip: label,
        icon: ChronosIcon(icon, size: 20, color: textColor),
        onPressed: _openAntiCheatDialog,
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
        widget.onResetOnboarding();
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

  Widget _buildSidebarFooter(BuildContext context) {
    final tokens = context.tokens;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Tooltip(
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
            IconButton(
              tooltip: tr.debugSairDoAntiCheat,
              icon: Icon(Icons.bug_report, color: t.info, size: 20),
              onPressed: () async {
                final res = await debugDisableAntiCheat();
                _showSnack(res.message, res.success);
                await _refreshAntiCheat();
                _startStream();
              },
            ),
          ],

          // Global actions menu: dev only (debug tools); "redo setup" is in Settings.
          if (ChronosProfile.isDev) ...[
            SizedBox(width: context.space(1)),
            PopupMenuButton<String>(
              tooltip: tr.acoesGlobais,
              icon: Icon(Icons.more_vert, color: t.mutedText),
              onSelected: _handleMenuAction,
              itemBuilder: (context) => _buildMenuItems(context),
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
            IconButton(
              tooltip: tr.telaDeCadastro,
              icon: Icon(Icons.settings_backup_restore, color: brandAccent, size: 18),
              onPressed: widget.onResetOnboarding,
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
              onPressed: widget.onResetOnboarding,
            ),
            SizedBox(width: context.space(2)),
          ],
        ],

        // Botão Anti-Burla
        _buildAntiCheatButton(isCompact: isHalfScreen || isCompact),
        SizedBox(width: context.space(1)),

        // Botão de Debug
        if (ChronosProfile.isDev && _antiCheatState?.isActive == true && !isHalfScreen)
          IconButton(
            tooltip: tr.debugSairDoAntiCheatImediatamente,
            icon: Icon(Icons.bug_report, color: tokens.info),
            onPressed: () async {
              final res = await debugDisableAntiCheat();
              _showSnack(res.message, res.success);
              await _refreshAntiCheat();
              _startStream();
            },
          ),

        if (ChronosProfile.isDev)
          PopupMenuButton<String>(
            tooltip: tr.acoesConfiguracao,
            icon: Icon(Icons.more_vert, color: tokens.mutedText),
            onSelected: _handleMenuAction,
            itemBuilder: (context) => _buildMenuItems(context, isHalfScreen: isHalfScreen),
          ),
        SizedBox(width: context.space(2)),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final tabCount = 4 + (_showQuarantine ? 1 : 0) + (ChronosProfile.isDev ? 1 : 0);

    final tabViews = [
      _buildDashboardTab(),
      const AnalyticsView(),
      RulesView(
        activeEntityId: _activeEntityId,
        onSelectEntity: (id) {
          _switchEntity(id);
          homeTabNotifier.value = 0;
        },
        onRulesUpdated: () => _startStream(),
      ),
      GeneralSettingsView(
        onResetOnboarding: widget.onResetOnboarding,
        onSettingsChanged: () {
          _refreshAntiCheat();
          _startStream();
        },
      ),
      if (_showQuarantine) const QuarantineView(),
      if (ChronosProfile.isDev) SingleChildScrollView(
        padding: EdgeInsets.all(context.space(4)),
        child: DbTestPanel(
          activeEntityId: _activeEntityId,
          onDbChanged: () => _startStream(),
          onResetOnboarding: widget.onResetOnboarding,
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
                  onPressed: widget.onResetOnboarding,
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

                final devControls = <Widget>[
                    if (ChronosProfile.isDev) _QuotaControlsCard(
                      activeEntityId: currentEntity,
                      isBlocked: isBlocked,
                      onQuotaChanged: _showSnack,
                      onStreamRestart: _startStream,
                    ),
                    if (ChronosProfile.isDev) SizedBox(height: context.space(4)),
                    if (ChronosProfile.isDev) DbTestPanel(
                      activeEntityId: currentEntity,
                      onDbChanged: _startStream,
                      onResetOnboarding: widget.onResetOnboarding,
                    ),
                ];
                final controlsContent = Column(
                  children: [
                    const PomodoroCard(),
                    SizedBox(height: context.space(4)),
                    ...devControls,
                  ],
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
  final void Function(String msg, bool success) onQuotaChanged;
  final VoidCallback onStreamRestart;

  const _QuotaControlsCard({
    required this.activeEntityId,
    required this.isBlocked,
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
                if (isBlocked)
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

              if (isFullWidth) {
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final btn in btnList)
                      Padding(
                        padding: EdgeInsets.only(bottom: context.space(2)),
                        child: btn,
                      ),
                  ],
                );
              }

              return Wrap(
                spacing: context.space(2),
                runSpacing: context.space(2),
                children: btnList,
              );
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
    final streakDays = current == 1 ? '1 dia seguido' : '$current dias seguidos';
    final streakText = '🔥 $streakDays na meta · recorde $best';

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
