import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:path_provider/path_provider.dart';

import '../platform/android_platform_services.dart';
import '../src/rust/api/adult.dart';
import '../src/rust/api/android.dart';
import '../src/rust/api/grayscale.dart';
import '../src/rust/api/pomodoro.dart';
import '../src/rust/api/simple.dart';
import '../src/rust/api/sync.dart';
import '../src/rust/frb_generated.dart';
import 'adult_domain_list.dart';
import 'app_locale.dart';
import 'app_profile.dart';
import 'chronos_daemon_service.dart';
import 'notification_service.dart';
import 'pomodoro_tile_bridge.dart';
import 'self_guard.dart';
import 'web_block_server.dart';
import 'whitelist_service.dart';

/// Summary of Android permissions required for usage tracking, app/site blocking, DNS VPN, Device Admin, and Device Owner.
class AndroidPermissionsSummary {
  final bool usageStats;
  final bool accessibility;
  final bool notifications;
  final bool overlay;
  final bool batteryOptimizationIgnored;
  final bool vpn;
  final bool deviceAdmin;
  final bool deviceOwner;
  final bool writeSecureSettings;

  const AndroidPermissionsSummary({
    required this.usageStats,
    required this.accessibility,
    required this.notifications,
    required this.overlay,
    required this.batteryOptimizationIgnored,
    this.vpn = false,
    this.deviceAdmin = false,
    this.deviceOwner = false,
    this.writeSecureSettings = false,
  });

  bool get canTrackUsage => usageStats || accessibility;
  bool get canBlockApps => accessibility;
}

/// Thin Dart bridge for Android app and web enforcement.
///
/// Subscribes to foreground app changes (`chronos/platform/events`) and browser
/// address-bar host changes (`chronos/platform/site_events`), delegates all
/// rule/quota/schedule/whitelist/Pomodoro/penalty decisions to the Rust engine
/// (`evaluateForeground`), persists active usage in `usage_intervals` via Rust
/// (`recordUsageInterval`), syncs blocked domains to `ChronosDnsVpnService`,
/// and forwards localized `.arb` block texts to the native Kotlin overlay.
class AndroidEnforcementService {
  static const String chronosPackageName = 'io.github.danielwu05.chronos';

  static bool isOwnPackage(String pkg) {
    final clean = pkg.trim().toLowerCase();
    return clean == chronosPackageName ||
        clean == '$chronosPackageName.dev' ||
        SelfGuard.isChronosAppTarget(clean);
  }
  static const int _dnsSyncIntervalTicks = 5;
  static const int _clockSyncIntervalTicks = 10;
  static const int _rulesRefreshIntervalTicks = 10;
  static const int _pillConfigSyncIntervalTicks = 5;

  static const Set<String> _ignoredUrlSchemes = {
    'about:',
    'chrome:',
    'chrome-extension:',
    'edge:',
    'brave:',
    'moz-extension:',
    'file:',
    'data:',
    'javascript:',
    'blob:',
    'intent:',
    'view-source:',
    'content:',
  };

  static final RegExp _ipv4Regex = RegExp(r'^\d{1,3}(?:\.\d{1,3}){3}$');
  static final RegExp _hostRegex = RegExp(
    r'^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?)+$',
  );
  static final RegExp _tldAlphaRegex = RegExp(r'^[a-z]{2,63}$');
  static final RegExp _tldPunycodeRegex = RegExp(r'^xn--[a-z0-9]{2,59}$');

  static final AndroidEnforcementService instance = AndroidEnforcementService();

  final AndroidPlatformServices _platform;
  final Future<ForegroundDecisionDto> Function(String identity) _evaluateForeground;
  final Future<bool> Function(String identity, int startUtc, int endUtc) _recordUsageInterval;
  final Future<List<String>> Function() _getDnsBlockedDomains;
  final Future<bool> Function()? _startLocalApiServer;
  final Future<bool> Function(String token)? _startLocalApiServerWithToken;
  final Future<AntiCheatStateDto> Function() _getAntiCheatStateFn;
  final Future<OnboardingStateDto> Function() _getOnboardingStateFn;
  final Future<AndroidClockSyncResult> Function({
    required int elapsedRealtimeMs,
    int? wallNowSecs,
    int? bootCount,
  }) _syncTrustedClockFn;
  final Future<AndroidClockSyncResult> Function({
    required int elapsedRealtimeMs,
    int? wallNowSecs,
    int? bootCount,
  }) _notifyTimeChangedFn;
  final void Function(String iana) _setAndroidSystemTimezoneFn;
  final Future<bool> Function({
    required String kind,
    required String detail,
    required bool applyPenaltyIfConfigured,
  }) _recordTamperEventFn;
  final Future<bool> Function() _applyTamperPenaltyFn;
  final Future<bool> Function() _hasSiteRulesFn;
  final Future<List<RuleItemDto>> Function() _getRulesFn;
  final Future<PomodoroStateDto?> Function() _getPomodoroStateFn;
  final Future<GrayscaleConfigDto?> Function() _getGrayscaleConfigFn;
  final Future<FocusFiltersDto?> Function() _getFocusFiltersFn;
  final Future<bool> Function() _getDesktopPillEnabledFn;
  final Future<String> Function() _getUiStyleFn;
  final Future<String> Function() _getThemeModeFn;
  final Future<bool> Function({
    required String entity,
    required String ruleId,
    required String kind,
  }) _recordOpenAttemptFn;
  final Future<int> Function(String ruleIdOrEntity) _getTodayAttemptsCountFn;
  final Future<void> Function(String entityId) _startBreathFn;
  final Future<void> Function(String entityId, String? entity) _completeBreathFn;
  final Future<void> Function(String entityId, String? entity) _giveUpBreathFn;
  final Future<List<QuotaReminderEventDto>> Function({
    required String entityId,
    required String displayName,
    required int dailyQuotaSeconds,
    required int consumedSeconds,
    required int remainingSeconds,
  }) _evaluateQuotaRemindersFn;
  final bool Function() _takeDiskFullNoticeFn;
  final NotificationService _notificationService;
  final AdultFilterDto Function() _getAdultFilterFn;
  final String? Function() _getAdultDomainListPathFn;
  final bool Function(String browser) _isBrowserExtensionConnected;
  final bool Function(String browser) _isBrowserInternalTab;
  final Future<FilterGuardDecisionDto?> Function({
    required String packageName,
    String? browserFamily,
    String? siteHost,
    bool? browserExtensionConnected,
  }) _evaluateFilterGuardFn;
  final List<String> Function() _getActiveFilterGuardServicesFn;
  final Future<List<WhitelistGroupDto>> Function() _getWhitelistGroupsFn;
  final AppLocalizations Function() _l10n;
  final DateTime Function() _now;
  final Timer Function(Duration interval, void Function() onTick) _breathTimerFactory;
  final Duration tickInterval;

  StreamSubscription<String?>? _foregroundSub;
  StreamSubscription<String?>? _siteSub;
  StreamSubscription<Map<String, dynamic>>? _systemSub;
  StreamSubscription<String>? _internalTabSub;
  Timer? _tickTimer;
  Timer? _breathTimer;
  Future<void> _serialQueue = Future<void>.value();
  bool _running = false;
  VoidCallback? _daemonRevisionListener;

  String? _currentPackageName;
  bool _currentHasActiveRule = false;
  bool _isCurrentPackageBlocked = false;
  int? _lastTickSec;
  ({String sessionName, String label})? _activeMonitoredApp;

  String? _currentSiteHost;
  /// VISIBLE-COUNT: último segundo gravado por identidade visível sem foco.
  final Map<String, int> _visibleLastTickSec = <String, int>{};
  bool _currentSiteHasActiveRule = false;
  bool _isCurrentSiteBlocked = false;
  int? _lastSiteTickSec;
  ({String sessionName, String label})? _activeMonitoredSite;

  String? _shownBlockIdentity;
  bool _shownBlockIsSite = false;
  String? _shownFilterGuardIdentity;
  String? _shownFilterGuardServiceId;
  String? _failedNavSiteKey;
  String? _lastSyncedFilterGuardKey;
  String? _lastDismissedSite;
  DateTime? _lastDismissedSiteTime;
  // BLOCK-PAGE: última vez que a aba foi levada à página /blocked (por site).
  String? _lastBlockPageHost;
  DateTime? _lastBlockPageAt;
  String? _blockPageNavPendingHost;
  // Site cuja página /blocked está na aba agora (voltar dela ao site não é tentativa nova).
  String? _onBlockPageForHost;
  ({
    String entityId,
    String identity,
    String displayName,
    String packageName,
    bool isSite,
    int totalSeconds,
    DateTime startedAt,
  })? _activeBreath;

  /// Set while the device is locked: the breath countdown stands still.
  DateTime? _breathPausedAt;
  String? _lastSyncedDnsKey;
  String? _lastSyncedAdultListKey;
  bool _promptedVpnThisSession = false;
  bool _managedDnsVpnStarted = false;
  int _ticksSinceDnsSync = 0;
  int _ticksSinceClockSync = 0;
  int _ticksSinceRulesRefresh = 0;
  int _ticksSincePillConfigSync = 0;
  Map<String, Map<String, dynamic>> _ruleNotifSettingsByEntityId = {};
  Map<String, ({String? icon, String targetType})> _ruleMetaByEntityId = {};
  ({
    String activityKey,
    String entityId,
    String displayName,
    String targetType,
    int remainingSeconds,
    int dailyQuotaSeconds,
    bool isBlocked,
  })? _lastAppPillCandidate;
  ({
    String activityKey,
    String entityId,
    String displayName,
    String targetType,
    int remainingSeconds,
    int dailyQuotaSeconds,
    bool isBlocked,
  })? _lastSitePillCandidate;
  String? _lastSentPillConfigKey;
  String? _lastSentPillStateKey;
  bool? _lastSentPillActive;
  int _lastPillQuotaNoticeSeq = 0;
  String? _lastPomodoroPhase;
  int? _lastAppliedGrayscalePct;

  String? _localApiToken;
  bool? _dbReadyOverride;
  final bool Function()? _isDbReadyFn;
  final Future<bool> Function() _hasLoadedRulesSnapshotFn;
  bool? _lastSyncedAntiCheatActive;
  bool? _lastSyncedParentalDeviceOwnerActive;
  bool _accessibilityDisableLogged = false;
  bool _accessibilityReturnPenaltyPending = false;
  VoidCallback? _localeListener;
  final Map<String, String?> _appLabelCache = {};
  Map<String, String> _ruleAppLabelCache = {};

  AndroidEnforcementService({
    AndroidPlatformServices? platform,
    Future<ForegroundDecisionDto> Function(String identity)? evaluateForegroundFn,
    Future<bool> Function(String identity, int startUtc, int endUtc)? recordUsageIntervalFn,
    Future<List<String>> Function()? getDnsBlockedDomainsFn,
    Future<bool> Function()? hasSiteRulesFn,
    Future<List<RuleItemDto>> Function()? getRulesFn,
    Future<PomodoroStateDto?> Function()? getPomodoroStateFn,
    Future<GrayscaleConfigDto?> Function()? getGrayscaleConfigFn,
    Future<FocusFiltersDto?> Function()? getFocusFiltersFn,
    Future<bool> Function()? getDesktopPillEnabledFn,
    Future<String> Function()? getUiStyleFn,
    Future<String> Function()? getThemeModeFn,
    Future<bool> Function({
      required String entity,
      required String ruleId,
      required String kind,
    })? recordOpenAttemptFn,
    Future<int> Function(String ruleIdOrEntity)? getTodayAttemptsCountFn,
    Future<void> Function(String entityId)? startBreathFn,
    Future<void> Function(String entityId, String? entity)? completeBreathFn,
    Future<void> Function(String entityId, String? entity)? giveUpBreathFn,
    Future<List<QuotaReminderEventDto>> Function({
      required String entityId,
      required String displayName,
      required int dailyQuotaSeconds,
      required int consumedSeconds,
      required int remainingSeconds,
    })? evaluateQuotaRemindersFn,
    bool Function()? takeDiskFullNoticeFn,
    NotificationService? notificationService,
    Future<bool> Function()? startLocalApiServerFn,
    Future<bool> Function(String token)? startLocalApiServerWithTokenFn,
    Future<AntiCheatStateDto> Function()? getAntiCheatStateFn,
    Future<OnboardingStateDto> Function()? getOnboardingStateFn,
    Future<AndroidClockSyncResult> Function({
      required int elapsedRealtimeMs,
      int? wallNowSecs,
      int? bootCount,
    })? syncTrustedClockFn,
    Future<AndroidClockSyncResult> Function({
      required int elapsedRealtimeMs,
      int? wallNowSecs,
      int? bootCount,
    })? notifyTimeChangedFn,
    void Function(String iana)? setAndroidSystemTimezoneFn,
    Future<bool> Function({
      required String kind,
      required String detail,
      required bool applyPenaltyIfConfigured,
    })? recordTamperEventFn,
    Future<bool> Function()? applyTamperPenaltyFn,
    AdultFilterDto Function()? getAdultFilterFn,
    String? Function()? getAdultDomainListPathFn,
    bool Function(String browser)? isBrowserExtensionConnectedFn,
    bool Function(String browser)? isBrowserInternalTabFn,
    Future<FilterGuardDecisionDto> Function({
      required String packageName,
      String? browserFamily,
      String? siteHost,
      bool? browserExtensionConnected,
    })? evaluateFilterGuardFn,
    List<String> Function()? getActiveFilterGuardServicesFn,
    Future<List<WhitelistGroupDto>> Function()? getWhitelistGroupsFn,
    AppLocalizations Function()? localizations,
    DateTime Function()? now,
    Timer Function(Duration interval, void Function() onTick)? breathTimerFactory,
    this.tickInterval = const Duration(seconds: 1),
    bool isDbReady = true,
    bool Function()? isDbReadyFn,
    Future<bool> Function()? hasLoadedRulesSnapshotFn,
  })  : _platform = platform ?? AndroidPlatformServices(),
        _dbReadyOverride = isDbReady ? null : false,
        _isDbReadyFn = isDbReadyFn ?? (() => true),
        _hasLoadedRulesSnapshotFn =
            hasLoadedRulesSnapshotFn ?? _defaultHasLoadedRulesSnapshot,
        _evaluateForeground =
            evaluateForegroundFn ?? ((identity) => evaluateForeground(identity: identity)),
        _recordUsageInterval = recordUsageIntervalFn ??
            ((identity, startUtc, endUtc) => recordUsageInterval(
                  identity: identity,
                  startUtc: startUtc,
                  endUtc: endUtc,
                )),
        _getDnsBlockedDomains = getDnsBlockedDomainsFn ?? (() => getDnsBlockedDomains()),
        _getAdultFilterFn = getAdultFilterFn ?? (() => getAdultFilter()),
        _getAdultDomainListPathFn =
            getAdultDomainListPathFn ?? (() => adultDomainListPath()),
        _hasSiteRulesFn = hasSiteRulesFn ?? _defaultHasSiteRules,
        _getRulesFn = getRulesFn ?? _defaultGetRules,
        _getPomodoroStateFn = getPomodoroStateFn ?? _defaultGetPomodoroState,
        _getGrayscaleConfigFn = getGrayscaleConfigFn ?? _defaultGetGrayscaleConfig,
        _getFocusFiltersFn = getFocusFiltersFn ?? _defaultGetFocusFilters,
        _getDesktopPillEnabledFn = getDesktopPillEnabledFn ?? _defaultGetDesktopPillEnabled,
        _getUiStyleFn = getUiStyleFn ?? _defaultGetUiStyle,
        _getThemeModeFn = getThemeModeFn ?? _defaultGetThemeMode,
        _recordOpenAttemptFn = recordOpenAttemptFn ?? _defaultRecordOpenAttempt,
        _getTodayAttemptsCountFn =
            getTodayAttemptsCountFn ?? _defaultGetTodayAttemptsCount,
        _startBreathFn = startBreathFn ?? _defaultStartBreath,
        _completeBreathFn = completeBreathFn ?? _defaultCompleteBreath,
        _giveUpBreathFn = giveUpBreathFn ?? _defaultGiveUpBreath,
        _evaluateQuotaRemindersFn =
            evaluateQuotaRemindersFn ?? _defaultEvaluateQuotaReminders,
        _takeDiskFullNoticeFn =
            takeDiskFullNoticeFn ?? (() => takeDiskFullNotice()),
        _notificationService = notificationService ?? NotificationService(),
        _startLocalApiServer = startLocalApiServerFn,
        _startLocalApiServerWithToken = startLocalApiServerWithTokenFn,
        _getAntiCheatStateFn = getAntiCheatStateFn ?? (() => getAntiCheatState()),
        _getOnboardingStateFn = getOnboardingStateFn ?? (() => getOnboardingState()),
        _syncTrustedClockFn = syncTrustedClockFn ??
            (({required int elapsedRealtimeMs, int? wallNowSecs, int? bootCount}) =>
                syncAndroidTrustedClock(
                  elapsedRealtimeMs: elapsedRealtimeMs,
                  wallNowSecs: wallNowSecs,
                  bootCount: bootCount,
                )),
        _notifyTimeChangedFn = notifyTimeChangedFn ??
            (({required int elapsedRealtimeMs, int? wallNowSecs, int? bootCount}) =>
                notifyAndroidTimeChanged(
                  elapsedRealtimeMs: elapsedRealtimeMs,
                  wallNowSecs: wallNowSecs,
                  bootCount: bootCount,
                )),
        _setAndroidSystemTimezoneFn = setAndroidSystemTimezoneFn ??
            ((iana) => setAndroidSystemTimezone(iana: iana)),
        _recordTamperEventFn = recordTamperEventFn ??
            (({required String kind, required String detail, required bool applyPenaltyIfConfigured}) =>
                recordAndroidTamperEvent(
                  kind: kind,
                  detail: detail,
                  applyPenaltyIfConfigured: applyPenaltyIfConfigured,
                )),
        _applyTamperPenaltyFn = applyTamperPenaltyFn ?? (() => applyAndroidTamperPenalty()),
        _isBrowserExtensionConnected =
            isBrowserExtensionConnectedFn ?? WebBlockServer.isBrowserExtensionConnected,
        _isBrowserInternalTab = isBrowserInternalTabFn ??
            ((browser) => WebBlockServer.isBrowserInternalTabActive(browser, now: (now ?? DateTime.now)())),
        _evaluateFilterGuardFn =
            evaluateFilterGuardFn ?? _defaultEvaluateFilterGuard,
        _getActiveFilterGuardServicesFn =
            getActiveFilterGuardServicesFn ?? _defaultGetActiveFilterGuardServices,
        _getWhitelistGroupsFn = getWhitelistGroupsFn ?? _defaultGetWhitelistGroups,
        _l10n = localizations ?? (() => tr),
        _now = now ?? DateTime.now,
        _breathTimerFactory = breathTimerFactory ??
            ((interval, onTick) => Timer.periodic(interval, (_) => onTick()));

  static Future<bool> _defaultHasLoadedRulesSnapshot() async {
    try {
      return await hasLoadedRulesSnapshot();
    } catch (_) {
      return false;
    }
  }

  static Future<bool> _defaultHasSiteRules() async {
    try {
      return (await getAllSiteRulesStatus()).isNotEmpty;
    } catch (_) {
      return false;
    }
  }

  static Future<List<WhitelistGroupDto>> _defaultGetWhitelistGroups() async {
    try {
      return await getAllWhitelistGroups();
    } catch (_) {
      return const [];
    }
  }

  static Future<FilterGuardDecisionDto?> _defaultEvaluateFilterGuard({
    required String packageName,
    String? browserFamily,
    String? siteHost,
    bool? browserExtensionConnected,
  }) async {
    try {
      return await evaluateAndroidFilterGuard(
        packageName: packageName,
        browserFamily: browserFamily,
        siteHost: siteHost,
        browserExtensionConnected: browserExtensionConnected,
      );
    } catch (_) {
      return null;
    }
  }

  static List<String> _defaultGetActiveFilterGuardServices() {
    try {
      return getActiveFilterGuardServices();
    } catch (_) {
      return const [];
    }
  }

  static Future<List<RuleItemDto>> _defaultGetRules() async {
    try {
      return await getAllRules();
    } catch (_) {
      return const [];
    }
  }

  static Future<PomodoroStateDto?> _defaultGetPomodoroState() async {
    try {
      return await getPomodoroState();
    } catch (_) {
      return null;
    }
  }

  static Future<GrayscaleConfigDto?> _defaultGetGrayscaleConfig() async {
    try {
      return await getGrayscaleConfig();
    } catch (_) {
      return null;
    }
  }

  static Future<FocusFiltersDto?> _defaultGetFocusFilters() async {
    try {
      return await getFocusFilters();
    } catch (_) {
      return null;
    }
  }

  static Future<bool> _defaultGetDesktopPillEnabled() async {
    try {
      return getDesktopPillEnabled();
    } catch (_) {
      return true;
    }
  }

  static Future<String> _defaultGetUiStyle() async {
    try {
      return await getUiStyle();
    } catch (_) {
      return '';
    }
  }

  static Future<String> _defaultGetThemeMode() async {
    try {
      return await getThemeMode();
    } catch (_) {
      return 'dark';
    }
  }

  static Future<bool> _defaultRecordOpenAttempt({
    required String entity,
    required String ruleId,
    required String kind,
  }) async {
    try {
      return await recordOpenAttempt(entity: entity, ruleId: ruleId, kind: kind);
    } catch (_) {
      return false;
    }
  }

  static Future<int> _defaultGetTodayAttemptsCount(String ruleIdOrEntity) async {
    try {
      return (await getTodayAttemptsCount(ruleIdOrEntity: ruleIdOrEntity)).toInt();
    } catch (_) {
      return 0;
    }
  }

  static Future<void> _defaultStartBreath(String entityId) async {
    try {
      await startBreathPrompt(entityId: entityId);
    } catch (_) {}
  }

  static Future<void> _defaultCompleteBreath(String entityId, String? entity) async {
    try {
      await completeBreathPrompt(entityId: entityId, entity: entity);
    } catch (_) {}
  }

  static Future<void> _defaultGiveUpBreath(String entityId, String? entity) async {
    try {
      await giveUpBreathPrompt(entityId: entityId, entity: entity, address: '');
    } catch (_) {}
  }

  static Future<List<QuotaReminderEventDto>> _defaultEvaluateQuotaReminders({
    required String entityId,
    required String displayName,
    required int dailyQuotaSeconds,
    required int consumedSeconds,
    required int remainingSeconds,
  }) async {
    try {
      return await evaluateQuotaRemindersForEntity(
        entityId: entityId,
        displayName: displayName,
        dailyQuotaSeconds: dailyQuotaSeconds,
        consumedSeconds: consumedSeconds,
        remainingSeconds: remainingSeconds,
      );
    } catch (_) {
      return const [];
    }
  }

  bool get isRunning => _running;
  bool get isDbReady => _dbReadyOverride ?? _isDbReadyFn?.call() ?? true;
  void setDbReady(bool ready) {
    _dbReadyOverride = ready;
  }
  String? get currentPackageName => _currentPackageName;
  String? get currentSiteHost => _currentSiteHost;

  /// Reads the current Android permission state for onboarding checks.
  Future<AndroidPermissionsSummary> getPermissionsSummary() async {
    final map = await _platform.getPermissionsStatus();
    return AndroidPermissionsSummary(
      usageStats: map['usageStats'] ?? false,
      accessibility: map['accessibility'] ?? false,
      notifications: map['notifications'] ?? false,
      overlay: map['overlay'] ?? false,
      batteryOptimizationIgnored: map['batteryOptimizationIgnored'] ?? false,
      vpn: map['vpn'] ?? false,
      deviceAdmin: map['deviceAdmin'] ?? false,
      deviceOwner: map['deviceOwner'] ?? false,
      writeSecureSettings: map['writeSecureSettings'] ?? false,
    );
  }

  /// Opens the Android Accessibility settings screen so the user can enable Chronos.
  Future<bool> openAccessibilityOnboarding() => _platform.openAccessibilitySettings();

  /// Opens the Android Device Admin prompt so the user can activate Anti-Burla protection.
  Future<bool> openDeviceAdminOnboarding() => _platform.requestDeviceAdmin();

  /// Returns whether Chronos Device Admin is currently active.
  Future<bool> isDeviceAdminActive() => _platform.isDeviceAdminActive();

  /// Returns whether Chronos is currently active as Android Device Owner.
  Future<bool> isDeviceOwnerApp() => _platform.isDeviceOwnerApp();

  /// Applies or clears Device Owner parental policies (`setUninstallBlocked`,
  /// `DISALLOW_SAFE_BOOT`, `DISALLOW_FACTORY_RESET`, `DISALLOW_ADD_USER`).
  Future<bool> syncParentalDeviceOwnerPolicies({required bool active}) =>
      _platform.syncParentalDeviceOwnerPolicies(active);

  /// Returns (or generates on first use) the secret token for the local 127.0.0.1 API.
  Future<String> ensureLocalApiToken() async {
    final cached = _localApiToken;
    if (cached != null && cached.isNotEmpty) return cached;
    final fromPlatform = await _platform.getOrCreateLocalApiToken();
    final token = (fromPlatform != null && fromPlatform.isNotEmpty)
        ? fromPlatform
        : WebBlockServer.generateSecretToken();
    _localApiToken = token;
    return token;
  }

  /// Copies the secret local API token to the clipboard for pairing the Firefox extension.
  Future<bool> copyLocalApiTokenForPairing() async {
    final token = await ensureLocalApiToken();
    return _platform.copyToClipboard(token);
  }

  /// Syncs currently blocked domains from the Rust engine to `ChronosDnsVpnService`
  /// and ensures the local DNS VPN is active whenever any site rule exists.
  Future<void> syncDnsBlockedDomains({
    bool force = false,
    bool ensureVpn = true,
  }) async {
    try {
      if (!isDbReady && !(await _hasLoadedRulesSnapshotFn())) {
        return;
      }
      final domains = await _getDnsBlockedDomains();
      final allBlocked = <String>{};
      allBlocked.addAll(
        domains
            .map((d) => extractHostFromUrl(d) ?? d.trim().toLowerCase())
            .where((d) => d.isNotEmpty),
      );

      AdultFilterDto? af;
      try {
        af = _getAdultFilterFn();
      } catch (_) {}

      final allowedSet = <String>{};
      if (af != null && af.enabled) {
        allowedSet.addAll(
          af.allowlist.map((d) => AdultDomainList.normalizeHost(d)).where((d) => d.isNotEmpty),
        );
        // The exceptions belong to the +18 filter: they must not release a site blocked by a rule
        // (the VPN checks the allowed list first).
        final ruleBlocked = allBlocked.toList();
        allowedSet.removeWhere((a) => ruleBlocked.any((r) => a == r || a.endsWith('.$r')));
        await _platform.setDnsAllowedDomains(allowedSet.toList());

        if (af.dnsProtection) {
          final upstreams = switch (af.dnsProvider.trim().toLowerCase()) {
            'cloudflare' => const ['1.1.1.3', '1.0.0.3'],
            'opendns' => const ['208.67.222.123', '208.67.220.123'],
            _ => const ['94.140.14.15', '94.140.15.16'], // adguard fallback
          };
          await _platform.setDnsUpstreamServers(upstreams);
        } else {
          await _platform.setDnsUpstreamServers(const []);
        }

        if (af.useDomainList) {
          for (final d in AdultDomainList.loadedDomains) {
            if (!AdultDomainList.isAllowlisted(d, af.allowlist)) {
              allBlocked.add(d);
            }
          }
        }
      } else {
        await _platform.setDnsAllowedDomains(const []);
        await _platform.setDnsUpstreamServers(const []);
      }

      final normalized = allBlocked.toList()..sort();
      final key = normalized.join(',');
      if (force || key != _lastSyncedDnsKey) {
        final ok = await _platform.setDnsBlockedDomains(normalized);
        if (ok) {
          _lastSyncedDnsKey = key;
        }
      }

      String? adultListPath;
      if (af != null && af.enabled && af.useDomainList) {
        try {
          final rawPath = _getAdultDomainListPathFn()?.trim();
          if (rawPath != null && rawPath.isNotEmpty) {
            adultListPath = rawPath;
          }
        } catch (_) {}
      }
      final adultListKey = _computeAdultListSyncKey(adultListPath);
      if (force || adultListKey != _lastSyncedAdultListKey) {
        final ok = await _platform.setDnsAdultListPath(adultListPath);
        if (ok) {
          _lastSyncedAdultListKey = adultListKey;
        }
      }

      if (ensureVpn) {
        await _ensureDnsVpnActiveIfNeeded(normalized);
      }
    } catch (_) {}
  }

  static String _computeAdultListSyncKey(String? path) {
    if (path == null) return '';
    var mtimeMs = -1;
    try {
      final stat = File(path).statSync();
      if (stat.type != FileSystemEntityType.notFound) {
        mtimeMs = stat.modified.millisecondsSinceEpoch;
      }
    } catch (_) {}
    return '$path|$mtimeMs';
  }

  Future<void> _ensureDnsVpnActiveIfNeeded(List<String> blockedDomains) async {
    AdultFilterDto? af;
    try {
      af = _getAdultFilterFn();
    } catch (_) {}
    final adultVpnWanted = af != null && af.enabled && (af.useDomainList || af.dnsProtection);
    final hasSiteRules = blockedDomains.isNotEmpty || adultVpnWanted || await _hasSiteRulesFn();
    final running = await _platform.isDnsVpnRunning();
    if (!hasSiteRules) {
      if (isDbReady && _managedDnsVpnStarted && running) {
        await _platform.stopDnsVpn();
        _managedDnsVpnStarted = false;
      }
      return;
    }

    if (running) {
      _managedDnsVpnStarted = true;
      return;
    }

    final perms = await _platform.getPermissionsStatus();
    final hasConsent = perms['vpn'] ?? false;
    if (!hasConsent && _promptedVpnThisSession) {
      return;
    }
    if (!hasConsent) {
      _promptedVpnThisSession = true;
    }
    final started = await _platform.startDnsVpn();
    if (started) {
      _managedDnsVpnStarted = true;
    }
  }

  /// Enables the DNS-only local VPN after syncing the blocked domain list.
  Future<bool> startDnsVpn() async {
    await syncDnsBlockedDomains(force: true, ensureVpn: false);
    final ok = await _platform.startDnsVpn();
    if (ok) {
      _managedDnsVpnStarted = true;
    }
    return ok;
  }

  /// Disables the DNS-only local VPN.
  Future<bool> stopDnsVpn() => _platform.stopDnsVpn();

  /// Checks whether the DNS-only local VPN is currently active.
  Future<bool> isDnsVpnRunning() => _platform.isDnsVpnRunning();

  /// Starts listening to foreground app/site events and running 1-second ticks.
  Future<void> start() async {
    if (_running) return;
    _running = true;
    PomodoroTileBridge.instance.register();

    if (_startLocalApiServerWithToken != null) {
      final token = await ensureLocalApiToken();
      unawaited(_startLocalApiServerWithToken(token));
    } else if (_startLocalApiServer != null) {
      unawaited(_startLocalApiServer());
    } else if (Platform.isAndroid) {
      final token = await ensureLocalApiToken();
      unawaited(
        WebBlockServer.start(
          port: ChronosProfile.apiPort,
          authToken: token,
          requireAuth: true,
        ),
      );
    }

    _foregroundSub = _platform.watchForegroundApp().listen(
      (pkg) => unawaited(handleForegroundApp(pkg)),
      onError: (_) {},
    );
    _siteSub = _platform.watchForegroundSite().listen(
      (site) => unawaited(handleForegroundSite(site)),
      onError: (_) {},
    );
    _systemSub = _platform.watchSystemEvents().listen(
      (event) => unawaited(_enqueue(() => _handleSystemEvent(event))),
      onError: (_) {},
    );
    _internalTabSub = WebBlockServer.internalTabChanged.listen((_) {
      if (_running) unawaited(syncGrayscaleNow());
    });

    await _syncTrustedClock(forceTimeChangedCheck: true);
    await _syncAntiCheatProtectionState(force: true);
    await _syncFilterGuardState(force: true);
    await _syncParentalDeviceOwnerPolicies(force: true);
    await syncForegroundNotificationTexts();
    await _refreshRuleNotificationSettings(force: true);
    await _flushPendingTamperEvents();
    await _checkAccessibilityAntiCheat();
    unawaited(_publishInstalledAppsForSync());

    _localeListener = () {
      if (!_running) return;
      unawaited(syncForegroundNotificationTexts());
    };
    appLocale.addListener(_localeListener!);

    final initialPkg = await _platform.getForegroundApp();
    await handleForegroundApp(initialPkg);

    final initialSite = await _platform.getForegroundSite();
    if (initialSite != null) {
      await handleForegroundSite(initialSite);
    }

    await syncDnsBlockedDomains();
    await _syncGrayscale(force: true);
    await _syncPillConfig(force: true);
    await _syncPillOverlay();
    await _checkPomodoroTransitions();

    _daemonRevisionListener = () {
      if (!_running) return;
      unawaited(_enqueue(() async {
        await _syncAntiCheatProtectionState(force: true);
        await _syncFilterGuardState(force: true);
        await _refreshRuleNotificationSettings(force: true);
        await syncDnsBlockedDomains(force: true);
        await _syncGrayscale(force: true);
        await _syncPillConfig(force: true);
        await _syncPillOverlay();
      }));
    };
    ChronosDaemonEvents.instance.revision.addListener(_daemonRevisionListener!);

    _tickTimer?.cancel();
    _tickTimer = Timer.periodic(tickInterval, (_) => unawaited(tick()));
  }

  Future<void> _publishInstalledAppsForSync() async {
    if (!isDbReady) return;
    try {
      final apps = await _platform.getInstalledApps(includeIcons: false);
      if (apps.isEmpty) return;
      await publishLocalInstalledApps(
        apps: [
          for (final a in apps)
            SyncInstalledAppInput(
              id: a.packageName,
              name: a.name,
              exec: a.packageName,
            ),
        ],
      );
    } catch (_) {}
  }

  /// Stops listening and cancels active timers.
  Future<void> stop() async {
    _running = false;
    _tickTimer?.cancel();
    _tickTimer = null;
    _clearActiveBreath();
    if (_daemonRevisionListener != null) {
      ChronosDaemonEvents.instance.revision.removeListener(_daemonRevisionListener!);
      _daemonRevisionListener = null;
    }
    if (_localeListener != null) {
      appLocale.removeListener(_localeListener!);
      _localeListener = null;
    }
    await _foregroundSub?.cancel();
    _foregroundSub = null;
    await _siteSub?.cancel();
    _siteSub = null;
    await _systemSub?.cancel();
    _systemSub = null;
    await _internalTabSub?.cancel();
    _internalTabSub = null;
    _clearActiveMonitoredApp();
    _clearActiveMonitoredSite();
    _lastAppPillCandidate = null;
    _lastSitePillCandidate = null;
    _lastSentPillStateKey = null;
    _lastSentPillActive = false;
    await _platform.hidePillOverlay();
    if ((_lastAppliedGrayscalePct ?? 0) > 0) {
      _lastAppliedGrayscalePct = 0;
      await _platform.clearSystemGrayscale();
    }
  }

  /// Processes a foreground package transition sequentially.
  Future<void> handleForegroundApp(String? packageName) {
    return _enqueue(() => _processForegroundApp(packageName));
  }

  /// Processes a foreground browser URL/host transition sequentially.
  Future<void> handleForegroundSite(String? rawUrlOrHost) {
    return _enqueue(() => _processForegroundSite(rawUrlOrHost));
  }

  /// Executes one 1-second usage/enforcement tick sequentially.
  Future<void> tick() {
    return _enqueue(() => _processTick());
  }

  /// Forces an immediate grayscale re-evaluation and application when running.
  Future<void> syncGrayscaleNow() {
    if (!_running) return Future.value();
    return _enqueue(() => _syncGrayscale(force: true));
  }

  /// Forces an immediate pill configuration and visibility sync when running.
  Future<void> syncPillNow() {
    if (!_running) return Future.value();
    return _enqueue(() async {
      await _syncPillConfig(force: true);
      await _syncPillOverlay();
    });
  }

  /// Forces an immediate FILTER-GUARD sync to Android native storage.
  Future<void> syncFilterGuardNow() {
    if (!_running) {
      return _syncFilterGuardState(force: true);
    }
    return _enqueue(() => _syncFilterGuardState(force: true));
  }

  Future<void> _enqueue(Future<void> Function() task) {
    final next = _serialQueue.then((_) => task()).catchError((_) {});
    _serialQueue = next;
    return next;
  }

  void _clearActiveBreath() {
    _activeBreath = null;
    _breathPausedAt = null;
    _breathTimer?.cancel();
    _breathTimer = null;
  }

  /// Waiting with the screen off or locked is not breathing. Returns `true` while paused;
  /// on return, moves the start forward by the time spent locked.
  Future<bool> _syncBreathPause() async {
    final inUse = await _platform.isScreenInUse();
    final active = _activeBreath;
    if (active == null) return false;
    if (!inUse) {
      _breathPausedAt ??= _now();
      return true;
    }
    final pausedAt = _breathPausedAt;
    if (pausedAt != null) {
      _breathPausedAt = null;
      _activeBreath = (
        entityId: active.entityId,
        identity: active.identity,
        displayName: active.displayName,
        packageName: active.packageName,
        isSite: active.isSite,
        totalSeconds: active.totalSeconds,
        startedAt: active.startedAt.add(_now().difference(pausedAt)),
      );
    }
    return false;
  }

  void _startBreathTimer() {
    _breathTimer?.cancel();
    _breathTimer = _breathTimerFactory(
      const Duration(seconds: 1),
      () => unawaited(_enqueue(() => _tickActiveBreath())),
    );
  }

  Future<void> _tickActiveBreath() async {
    if (await _syncBreathPause()) return;
    final active = _activeBreath;
    if (active == null || !_running) {
      _breathTimer?.cancel();
      _breathTimer = null;
      return;
    }
    final elapsed = _now().difference(active.startedAt).inSeconds;
    final remaining = active.totalSeconds - elapsed;
    if (remaining <= 0) {
      debugPrint(
        '[BREATH] conclude entityId=${active.entityId} identity=${active.identity} source=tick',
      );
      _clearActiveBreath();
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      await _completeBreathFn(active.entityId, active.identity);
      await _platform.hideBlockScreen();
      return;
    }
    debugPrint('[BREATH] tick entityId=${active.entityId} remaining=$remaining');
    final l10n = _l10n();
    await _platform.showBlockScreen(
      groupName: active.displayName,
      reason: l10n.respiroPergunta(active.displayName),
      timeUntilUnlock: l10n.respiroSegundos(remaining),
      badgeText: l10n.respiroBadge,
      buttonText: l10n.respiroDesistir,
      packageName: active.packageName,
      goHome: false,
      isSite: active.isSite,
    );
  }

  Future<void> _cancelActiveBreathAsGaveUp() async {
    final active = _activeBreath;
    if (active == null) return;
    debugPrint(
      '[BREATH] give_up entityId=${active.entityId} identity=${active.identity}',
    );
    _clearActiveBreath();
    await _giveUpBreathFn(active.entityId, active.identity);
    if (_shownBlockIdentity == active.identity ||
        (active.isSite && _shownBlockIsSite)) {
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      await _platform.hideBlockScreen();
    }
  }

  /// Returns `true` if breath is active and still counting down (caller should skip counting/hiding).
  Future<bool> _handleBreathPrompt({
    required String identity,
    required String packageName,
    required ForegroundDecisionDto decision,
    required bool isSite,
  }) async {
    final entityId = decision.matchedEntityId;
    if (!decision.requiresBreath ||
        decision.isBlocked ||
        decision.breathSeconds.toInt() <= 0 ||
        entityId == null ||
        entityId.isEmpty) {
      if (!(!isSite &&
          isBrowserPackage(packageName) &&
          _activeBreath != null &&
          _activeBreath!.isSite &&
          _currentSiteHost != null)) {
        _clearActiveBreath();
      }
      return false;
    }

    final l10n = _l10n();
    final targetLabel = await _resolveTargetLabel(
      identity: identity,
      decision: decision,
      isSite: isSite,
    );
    final now = _now();
    final existing = _activeBreath;
    if (existing == null || existing.entityId != entityId) {
      final reason = existing == null ? 'novo' : 'trocou';
      debugPrint(
        '[BREATH] create entityId=$entityId identity=$identity isSite=$isSite reason=$reason',
      );
      _activeBreath = (
        entityId: entityId,
        identity: identity,
        displayName: targetLabel,
        packageName: packageName,
        isSite: isSite,
        totalSeconds: decision.breathSeconds.toInt().clamp(1, 60),
        startedAt: now,
      );
      unawaited(_startBreathFn(entityId));
      _startBreathTimer();
    }
    final paused = await _syncBreathPause();
    final active = _activeBreath!;
    final elapsed = (paused ? _breathPausedAt! : now).difference(active.startedAt).inSeconds;
    final remaining = active.totalSeconds - elapsed;
    if (remaining <= 0) {
      debugPrint(
        '[BREATH] conclude entityId=$entityId identity=$identity source=prompt',
      );
      _clearActiveBreath();
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      await _completeBreathFn(entityId, identity);
      await _platform.hideBlockScreen();
      return false;
    }

    _shownBlockIdentity = identity;
    _shownBlockIsSite = isSite;
    if (isSite) {
      _currentSiteHasActiveRule = false;
      _lastSiteTickSec = null;
    } else {
      _currentHasActiveRule = false;
      _lastTickSec = null;
    }
    await _platform.showBlockScreen(
      groupName: targetLabel,
      reason: l10n.respiroPergunta(targetLabel),
      timeUntilUnlock: l10n.respiroSegundos(remaining),
      badgeText: l10n.respiroBadge,
      buttonText: l10n.respiroDesistir,
      packageName: packageName,
      goHome: false,
      isSite: isSite,
    );
    return true;
  }

  Future<void> _processForegroundApp(String? packageName) async {
    final pkg = packageName?.trim();
    if (pkg == null || pkg.isEmpty) {
      await _cancelActiveBreathAsGaveUp();
      _currentPackageName = null;
      _currentHasActiveRule = false;
      _isCurrentPackageBlocked = false;
      _lastTickSec = null;
      _lastAppPillCandidate = null;
      _clearActiveMonitoredApp();
      _clearSiteState();
      await _syncGrayscale();
      await _syncPillOverlay();
      return;
    }

    if (_activeBreath != null &&
        _activeBreath!.identity != pkg &&
        !(_activeBreath!.isSite && isBrowserPackage(pkg))) {
      await _cancelActiveBreathAsGaveUp();
    }

    if (pkg != _currentPackageName) {
      _lastTickSec = null;
      _failedNavSiteKey = null;
      _clearActiveMonitoredApp();
      if (!isBrowserPackage(pkg)) {
        _clearSiteState();
      }
    }
    _currentPackageName = pkg;

    if (isOwnPackage(pkg)) {
      await _cancelActiveBreathAsGaveUp();
      _currentHasActiveRule = false;
      _isCurrentPackageBlocked = false;
      _shownFilterGuardIdentity = null;
      _shownFilterGuardServiceId = null;
      _failedNavSiteKey = null;
      _lastTickSec = null;
      _lastAppPillCandidate = null;
      _clearActiveMonitoredApp();
      _clearSiteState();
      await _syncGrayscale();
      await _syncPillOverlay();
      return;
    }

    if (!isBrowserPackage(pkg)) {
      final blockedByFilterGuard = await _applyFilterGuardForNativeApp(pkg);
      if (blockedByFilterGuard) {
        await _syncGrayscale();
        await _syncPillOverlay();
        return;
      }
    }

    if (isBrowserPackage(pkg) && _currentSiteHost == null) {
      final site = extractHostFromUrl(await _platform.getForegroundSite());
      if (site != null) {
        _currentSiteHost = site;
      }
    }

    await _ensureAppLabelLoaded(pkg);
    final decision = await _evaluateForeground(pkg);
    await _applyAppDecision(pkg, decision);
    await _syncGrayscale();
    await _syncPillOverlay();
  }

  Future<void> _processForegroundSite(String? rawUrlOrHost) async {
    final host = extractHostFromUrl(rawUrlOrHost);
    // Na página /blocked o Android informa null ou só "127.0.0.1".
    final raw = (rawUrlOrHost ?? '').trim().toLowerCase();
    final onLocalPage = host == null || raw.startsWith('127.0.0.1') || raw.contains('://127.0.0.1');
    if (onLocalPage) {
      if (_blockPageNavPendingHost != null) _onBlockPageForHost = _blockPageNavPendingHost;
    } else if (host != _onBlockPageForHost) {
      _onBlockPageForHost = null;
    }
    if (host != _blockPageNavPendingHost) {
      // Saiu do site (ex.: já está na página /blocked): uma volta ao site navega de novo.
      _blockPageNavPendingHost = null;
    }
    if (_activeBreath != null && _activeBreath!.isSite && host != _activeBreath!.identity) {
      await _cancelActiveBreathAsGaveUp();
    }
    if (host != _currentSiteHost) {
      _lastSiteTickSec = null;
      _failedNavSiteKey = null;
      _clearActiveMonitoredSite();
    }
    if (host != null && host != _lastDismissedSite) {
      _lastDismissedSite = null;
      _lastDismissedSiteTime = null;
    }
    _currentSiteHost = host;
    debugPrint(
      '[SITE] fgSite raw=$rawUrlOrHost host=$host pkg=$_currentPackageName '
      'pkgBlocked=$_isCurrentPackageBlocked onLocal=$onLocalPage '
      'failedNav=$_failedNavSiteKey onBlockFor=$_onBlockPageForHost pending=$_blockPageNavPendingHost',
    );

    if (host == null) {
      _currentSiteHasActiveRule = false;
      _isCurrentSiteBlocked = false;
      _lastSiteTickSec = null;
      _lastSitePillCandidate = null;
      _failedNavSiteKey = null;
      _clearActiveMonitoredSite();
      if (_shownBlockIsSite &&
          !_isCurrentPackageBlocked &&
          _currentPackageName != null &&
          !isLauncherPackage(_currentPackageName!)) {
        _shownBlockIdentity = null;
        _shownBlockIsSite = false;
        _shownFilterGuardIdentity = null;
        _shownFilterGuardServiceId = null;
        await _platform.hideBlockScreen();
      }
      await _syncPillOverlay();
      return;
    }

    if (_isCurrentPackageBlocked) {
      debugPrint('[SITE] skip host=$host reason=package_blocked');
      await _syncPillOverlay();
      return;
    }

    final originalUrl = resolveOriginalBlockedUrl(rawUrlOrHost, host);

    if (await _applyFilterGuardForBrowserSite(host, originalUrl: originalUrl)) {
      await _syncPillOverlay();
      return;
    }

    final decision = await _evaluateSiteWithAdult(host);
    debugPrint(
      '[SITE] eval host=$host blocked=${decision.isBlocked} '
      'entity=${decision.matchedEntityId} reason=${decision.reason} '
      'breath=${decision.requiresBreath} rem=${decision.remainingSeconds}',
    );
    await _applySiteDecision(host, decision, originalUrl: originalUrl);
    await _syncPillOverlay();
  }

  Future<ForegroundDecisionDto> _evaluateSiteWithAdult(String host) async {
    final decision = await _evaluateForeground(host);
    if (decision.isBlocked) return decision;
    try {
      final af = _getAdultFilterFn();
      if (af.enabled && af.useDomainList) {
        if (!AdultDomainList.isAllowlisted(host, af.allowlist) &&
            AdultDomainList.isAdultDomain(host)) {
          return ForegroundDecisionDto(
            identity: host,
            isBlocked: true,
            isWhitelisted: false,
            matchedEntityId: 'adult_filter',
            displayName: 'Conteúdo adulto',
            reason: 'adult',
            customReason: null,
            secondsUntilUnlock: null,
            remainingSeconds: 0,
            dailyQuotaSeconds: 0,
            consumedSeconds: 0,
            breathSeconds: 0,
            requiresBreath: false,
            breathGraceUntilUtc: null,
          );
        }
      }
    } catch (_) {}
    return decision;
  }

  void _clearSiteState() {
    _currentSiteHost = null;
    _currentSiteHasActiveRule = false;
    _isCurrentSiteBlocked = false;
    _lastSiteTickSec = null;
    _lastSitePillCandidate = null;
    _failedNavSiteKey = null;
    _clearActiveMonitoredSite();
  }

  Future<void> _processTick() async {
    await _syncAntiCheatProtectionState();
    await _syncFilterGuardState();
    await _syncParentalDeviceOwnerPolicies();
    await _checkAccessibilityAntiCheat();
    await _flushPendingTamperEvents();

    _ticksSinceClockSync++;
    if (_ticksSinceClockSync >= _clockSyncIntervalTicks) {
      _ticksSinceClockSync = 0;
      await _syncTrustedClock();
    }

    _ticksSinceRulesRefresh++;
    if (_ticksSinceRulesRefresh >= _rulesRefreshIntervalTicks) {
      _ticksSinceRulesRefresh = 0;
      await _refreshRuleNotificationSettings();
    }

    _ticksSincePillConfigSync++;
    if (_ticksSincePillConfigSync >= _pillConfigSyncIntervalTicks) {
      _ticksSincePillConfigSync = 0;
      await _syncPillConfig();
    }

    await _checkPomodoroTransitions();
    await _recordVisibleWindows();

    // The foreground app stays the same with the screen off or locked: that is not usage.
    final screenInUse = await _platform.isScreenInUse();
    if (!screenInUse) {
      _lastTickSec = null;
      _lastSiteTickSec = null;
    }

    final pkg = _currentPackageName;
    if (pkg != null && pkg.isNotEmpty && pkg != chronosPackageName) {
      final nowSec = _now().millisecondsSinceEpoch ~/ 1000;

      if (screenInUse && !_isCurrentPackageBlocked && _currentHasActiveRule) {
        final startSec = _computeTickStartSec(_lastTickSec, nowSec);
        if (startSec != null) {
          _lastTickSec = nowSec;
          try {
            await _recordUsageInterval(pkg, startSec, nowSec);
          } catch (_) {}
        }
      }

      final siteHost = _currentSiteHost;
      if (screenInUse &&
          !_isCurrentPackageBlocked &&
          !_isCurrentSiteBlocked &&
          _currentSiteHasActiveRule &&
          siteHost != null) {
        final startSec = _computeTickStartSec(_lastSiteTickSec, nowSec);
        if (startSec != null) {
          _lastSiteTickSec = nowSec;
          try {
            await _recordUsageInterval(siteHost, startSec, nowSec);
          } catch (_) {}
        }
      }

      if (_currentSiteHost == null && isBrowserPackage(pkg)) {
        _currentSiteHost = extractHostFromUrl(await _platform.getForegroundSite());
      }

      if (!isBrowserPackage(pkg) && await _applyFilterGuardForNativeApp(pkg)) {
        await _syncGrayscale();
        await _syncPillOverlay();
        _ticksSinceDnsSync++;
        if (_ticksSinceDnsSync >= _dnsSyncIntervalTicks ||
            _isCurrentPackageBlocked ||
            _isCurrentSiteBlocked) {
          _ticksSinceDnsSync = 0;
          await syncDnsBlockedDomains();
        }
        return;
      }

      final appDecision = await _evaluateForeground(pkg);
      await _applyAppDecision(pkg, appDecision);
    }

    await _syncGrayscale();
    await _syncPillOverlay();

    _ticksSinceDnsSync++;
    if (_ticksSinceDnsSync >= _dnsSyncIntervalTicks ||
        _isCurrentPackageBlocked ||
        _isCurrentSiteBlocked) {
      _ticksSinceDnsSync = 0;
      await syncDnsBlockedDomains();
    }
  }

  /// VISIBLE-COUNT (EC-U6): app/site em janela visível sem foco também gasta cota (só gasta: o
  /// bloqueio ativo segue no foco). O Rust casa a identidade com as regras, recusa regra bloqueada
  /// e conta cada regra no máximo 1x por segundo (mesmo vindo do foco e de outra janela).
  Future<void> _recordVisibleWindows() async {
    final apps = await _platform.getVisibleApps();
    final nowSec = _now().millisecondsSinceEpoch ~/ 1000;
    final seen = <String>{};
    for (final app in apps) {
      for (final id in [app.packageName, if (app.host != null) app.host!]) {
        final clean = id.trim();
        if (clean.isEmpty ||
            clean == chronosPackageName ||
            isLauncherPackage(clean) ||
            !seen.add(clean)) {
          continue;
        }
        // O foco já grava a própria identidade neste tick.
        if (clean == _currentPackageName || clean == _currentSiteHost) continue;
        final startSec = _computeTickStartSec(_visibleLastTickSec[clean], nowSec);
        if (startSec == null) continue;
        _visibleLastTickSec[clean] = nowSec;
        try {
          await _recordUsageInterval(clean, startSec, nowSec);
        } catch (_) {}
      }
    }
    _visibleLastTickSec.removeWhere((k, _) => !seen.contains(k));
  }

  /// Returns `startSec` for the usage interval ending at `nowSec`, or `null` if
  /// this second was already recorded. When the clock moves backward
  /// (`nowSec < lastTickSec`), lowers the anchor instead of waiting for the
  /// clock to catch up.
  static int? _computeTickStartSec(int? lastTickSec, int nowSec) {
    if (lastTickSec != null && nowSec == lastTickSec) return null;
    final isNormalAdvance =
        lastTickSec != null && nowSec > lastTickSec && nowSec - lastTickSec <= 3;
    return isNormalAdvance ? lastTickSec : nowSec - 1;
  }

  Future<void> _applyAppDecision(String pkg, ForegroundDecisionDto decision) async {
    _currentHasActiveRule = !decision.isWhitelisted && decision.matchedEntityId != null;
    _isCurrentPackageBlocked = decision.isBlocked;
    _lastAppPillCandidate = _candidateFromDecision(
      activityKey: 'app:$pkg',
      decision: decision,
      fallbackTargetType: 'APP',
    );

    if (decision.isBlocked) {
      _clearActiveBreath();
      _emitSessionNotifications(identity: pkg, decision: decision, isSite: false);
      await _showDecisionBlockScreen(
        identity: pkg,
        packageName: pkg,
        decision: decision,
        isSite: false,
      );
      return;
    }

    if (await _handleBreathPrompt(
      identity: pkg,
      packageName: pkg,
      decision: decision,
      isSite: false,
    )) {
      if (_currentSiteHost != null) {
        debugPrint('[SITE] skip_in_app_decision pkg=$pkg site=$_currentSiteHost reason=app_breath_active');
      }
      return;
    }

    _emitSessionNotifications(identity: pkg, decision: decision, isSite: false);
    _lastTickSec ??= _currentHasActiveRule ? (_now().millisecondsSinceEpoch ~/ 1000) : null;

    if (_currentSiteHost != null && isBrowserPackage(pkg)) {
      debugPrint('[SITE] appDecision_site pkg=$pkg site=$_currentSiteHost');
      if (await _applyFilterGuardForBrowserSite(_currentSiteHost!)) {
        return;
      }
      final siteDecision = await _evaluateSiteWithAdult(_currentSiteHost!);
      await _applySiteDecision(_currentSiteHost!, siteDecision);
      return;
    }

    if (!decision.isWhitelisted &&
        !isBrowserPackage(pkg) &&
        pkg != chronosPackageName &&
        await _applyUnknownBrowserGuard(pkg)) {
      return;
    }

    final shown = _shownBlockIdentity;
    if (shown != null && (shown == pkg || !isLauncherPackage(pkg))) {
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      _shownFilterGuardIdentity = null;
      _shownFilterGuardServiceId = null;
      await _platform.hideBlockScreen();
    }
  }

  Future<void> _applySiteDecision(
    String host,
    ForegroundDecisionDto decision, {
    String? originalUrl,
  }) async {
    _currentSiteHasActiveRule = !decision.isWhitelisted && decision.matchedEntityId != null;
    _isCurrentSiteBlocked = decision.isBlocked;
    _lastSitePillCandidate = _candidateFromDecision(
      activityKey: 'site:$host',
      decision: decision,
      fallbackTargetType: 'SITE',
    );

    if (decision.isBlocked) {
      if (_lastDismissedSite != null &&
          _lastDismissedSite == host &&
          _lastDismissedSiteTime != null &&
          _now().difference(_lastDismissedSiteTime!).inSeconds < 5) {
        debugPrint('[SITE] skip host=$host reason=dismissed_recently');
        return;
      }
      _lastDismissedSite = null;
      _lastDismissedSiteTime = null;
      _clearActiveBreath();
      _emitSessionNotifications(identity: host, decision: decision, isSite: true);
      if (await _navigateToBlockedPage(host, decision, originalUrl: originalUrl)) {
        return;
      }
      // A-TABS: se o usuário saiu da página (ex.: abriu lista de abas/histórico/menu)
      // enquanto tentávamos navegar, não abrir a tela nativa em cima.
      if (_currentSiteHost != host || !isBrowserPackage(_currentPackageName)) {
        debugPrint(
          '[SITE] skip_fallback_screen host=$host reason=left_page '
          'currentSite=$_currentSiteHost pkg=$_currentPackageName',
        );
        return;
      }
      await _showDecisionBlockScreen(
        identity: host,
        packageName: _currentPackageName ?? host,
        decision: decision,
        isSite: true,
      );
      return;
    }

    if (await _handleBreathPrompt(
      identity: host,
      packageName: _currentPackageName ?? host,
      decision: decision,
      isSite: true,
    )) {
      debugPrint('[SITE] breath_active host=$host entity=${decision.matchedEntityId}');
      return;
    }

    _emitSessionNotifications(identity: host, decision: decision, isSite: true);
    _lastSiteTickSec ??=
        _currentSiteHasActiveRule ? (_now().millisecondsSinceEpoch ~/ 1000) : null;

    if (_shownBlockIsSite && !_isCurrentPackageBlocked) {
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      _shownFilterGuardIdentity = null;
      _shownFilterGuardServiceId = null;
      await _platform.hideBlockScreen();
    }
  }

  /// BLOCK-PAGE: a aba do site bloqueado vai para a página `/blocked` do servidor local, sem
  /// abrir a tela de bloqueio do Chronos. A tentativa conta uma vez a cada 10 s por site
  /// (voltar e cair de novo no site não é tentativa nova). `false` → caller usa a tela.
  Future<bool> _navigateToBlockedPage(
    String host,
    ForegroundDecisionDto decision, {
    String? originalUrl,
  }) async {
    final pkg = _currentPackageName;
    if (pkg == null || !isBrowserPackage(pkg)) {
      debugPrint('[SITE] nav_blocked skip host=$host reason=not_browser pkg=$pkg');
      return false;
    }
    final navKey = '$pkg|$host';
    if (_failedNavSiteKey == navKey) {
      debugPrint('[SITE] nav_blocked skip host=$host reason=failed_nav_key key=$navKey');
      return false;
    }
    final now = _now();
    final sameHost = _lastBlockPageHost == host && _lastBlockPageAt != null;
    final sinceLast = sameHost ? now.difference(_lastBlockPageAt!) : null;
    // A barra ainda mostra o site enquanto a página carrega: não repetir a navegação.
    if (_blockPageNavPendingHost == host && sinceLast != null && sinceLast < const Duration(seconds: 2)) {
      debugPrint('[SITE] nav_blocked skip host=$host reason=pending_debounce ms=${sinceLast.inMilliseconds}');
      return true;
    }
    final entity = decision.matchedEntityId ?? '';
    final blockReason = decision.reason == 'pomodoro' ? 'focus' : null;
    final url = blockedPageUrl(
      port: ChronosProfile.apiPort,
      entityId: entity,
      host: host,
      reason: blockReason,
      originalUrl: originalUrl,
    );
    final ok = await _platform.navigateBrowserTo(packageName: pkg, url: url);
    debugPrint('[SITE] nav_blocked host=$host pkg=$pkg ok=$ok onBlockFor=$_onBlockPageForHost url=$url');
    if (!ok) {
      _failedNavSiteKey = navKey;
      return false;
    }
    _failedNavSiteKey = null;
    final cameFromBlockPage = _onBlockPageForHost == host;
    if (entity.isNotEmpty &&
        !cameFromBlockPage &&
        (sinceLast == null || sinceLast >= const Duration(seconds: 10))) {
      await _recordOpenAttemptFn(entity: host, ruleId: entity, kind: 'blocked');
    }
    _lastBlockPageHost = host;
    _lastBlockPageAt = now;
    _blockPageNavPendingHost = host;
    _onBlockPageForHost = null;
    if (_shownBlockIsSite) {
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      await _platform.hideBlockScreen();
    }
    return true;
  }

  /// Preserves an explicit `http://` or `https://` scheme from the observed URL
  /// when available, falling back to `https://$host` when only a bare host was seen.
  @visibleForTesting
  static String resolveOriginalBlockedUrl(String? rawUrlOrHost, String host) {
    final trimmed = (rawUrlOrHost ?? '').trim();
    final uri = Uri.tryParse(trimmed);
    if (uri != null &&
        (uri.scheme == 'http' || uri.scheme == 'https') &&
        uri.host.isNotEmpty) {
      return trimmed;
    }
    return 'https://$host';
  }

  @visibleForTesting
  static String blockedPageUrl({
    required int port,
    required String entityId,
    required String host,
    String? reason,
    String? originalUrl,
  }) {
    final targetUrl = resolveOriginalBlockedUrl(originalUrl, host);
    return 'http://127.0.0.1:$port/blocked'
        '?entity=${Uri.encodeQueryComponent(entityId)}'
        '&site=${Uri.encodeQueryComponent(host)}'
        '${(reason != null && reason.isNotEmpty) ? '&reason=${Uri.encodeQueryComponent(reason)}' : ''}'
        '&url=${Uri.encodeQueryComponent(targetUrl)}'
        '&via=nav';
  }

  Future<void> _showDecisionBlockScreen({
    required String identity,
    required String packageName,
    required ForegroundDecisionDto decision,
    required bool isSite,
  }) async {
    final isNewTransition = _shownBlockIdentity != identity;
    _shownBlockIdentity = identity;
    _shownBlockIsSite = isSite;
    if (isSite) {
      _lastSiteTickSec = null;
    } else {
      _lastTickSec = null;
    }

    final ruleId = decision.matchedEntityId;
    if (isNewTransition && ruleId != null && ruleId.isNotEmpty) {
      await _recordOpenAttemptFn(
        entity: identity,
        ruleId: ruleId,
        kind: 'blocked',
      );
    }

    final l10n = _l10n();
    final targetLabel = await _resolveTargetLabel(
      identity: identity,
      decision: decision,
      isSite: isSite,
    );
    var reasonText = localizeReason(
      l10n,
      decision.reason,
      decision.customReason,
      isSite: isSite,
    );
    final lookupKey = (ruleId != null && ruleId.isNotEmpty) ? ruleId : identity;
    final attemptsToday = lookupKey.isNotEmpty ? await _getTodayAttemptsCountFn(lookupKey) : 0;
    if (attemptsToday > 0) {
      final attemptsLine = l10n.tentativasAbrirHoje(targetLabel, attemptsToday);
      reasonText = reasonText.isEmpty ? attemptsLine : '$reasonText\n$attemptsLine';
    }
    final unlockText = localizeUnlock(
      l10n,
      decision.reason,
      decision.secondsUntilUnlock?.toInt(),
    );

    await _platform.showBlockScreen(
      groupName: targetLabel,
      reason: reasonText,
      timeUntilUnlock: unlockText,
      badgeText: l10n.bloqueioBadge,
      buttonText: isSite ? l10n.entendiVoltar : l10n.voltarParaInicio,
      packageName: packageName,
      goHome: !isSite,
      isSite: isSite,
    );
  }

  /// Extracts and normalizes a bare lowercase hostname (without `www.`) from an
  /// address-bar string or URL. Returns `null` for internal browser pages,
  /// search queries, `localhost`, or IP literals.
  static String? extractHostFromUrl(String? raw) {
    final trimmed = raw?.trim();
    if (trimmed == null || trimmed.isEmpty || trimmed.length > 2048) return null;
    for (var i = 0; i < trimmed.length; i++) {
      final code = trimmed.codeUnitAt(i);
      if (code <= 0x20 || code == 0x7F) return null;
    }

    var candidate = trimmed.toLowerCase();
    for (final scheme in _ignoredUrlSchemes) {
      if (candidate.startsWith(scheme)) return null;
    }

    if (candidate.startsWith('https://')) {
      candidate = candidate.substring('https://'.length);
    } else if (candidate.startsWith('http://')) {
      candidate = candidate.substring('http://'.length);
    } else {
      final colonIdx = candidate.indexOf(':');
      final slashIdx = candidate.indexOf('/');
      if (colonIdx > 0 && (slashIdx == -1 || colonIdx < slashIdx)) {
        final beforeColon = candidate.substring(0, colonIdx);
        final afterColon = candidate.substring(colonIdx + 1);
        final portPart = afterColon.split(RegExp(r'[/?#]')).first;
        final portNum = int.tryParse(portPart);
        if (!beforeColon.contains('.') || portNum == null || portNum < 1 || portNum > 65535) {
          return null;
        }
      }
    }

    final authority = candidate.split(RegExp(r'[/?#]')).first;
    if (authority.isEmpty) return null;

    final atIdx = authority.lastIndexOf('@');
    final hostPort = atIdx >= 0 ? authority.substring(atIdx + 1) : authority;
    if (hostPort.startsWith('[') || hostPort.endsWith(']')) return null;

    final firstColon = hostPort.indexOf(':');
    final lastColon = hostPort.lastIndexOf(':');
    final String hostRaw;
    if (firstColon == -1) {
      hostRaw = hostPort;
    } else if (firstColon == lastColon) {
      final portNum = int.tryParse(hostPort.substring(firstColon + 1));
      if (portNum == null || portNum < 1 || portNum > 65535) return null;
      hostRaw = hostPort.substring(0, firstColon);
    } else {
      return null;
    }

    var host = hostRaw.replaceFirst(RegExp(r'\.+$'), '');
    while (host.startsWith('www.')) {
      host = host.substring(4);
    }
    if (host.isEmpty ||
        host == 'localhost' ||
        host.endsWith('.localhost') ||
        host.endsWith('.local') ||
        _ipv4Regex.hasMatch(host) ||
        !_hostRegex.hasMatch(host)) {
      return null;
    }

    final tld = host.split('.').last;
    if (!_tldAlphaRegex.hasMatch(tld) && !_tldPunycodeRegex.hasMatch(tld)) {
      return null;
    }
    return host;
  }

  static bool isBrowserPackage(String? packageName) {
    final pkg = packageName?.trim().toLowerCase();
    if (pkg == null || pkg.isEmpty) return false;
    return AndroidPlatformServices.knownBrowserSpecs.any((spec) => spec.packageName == pkg);
  }

  /// Canonical browser family (`firefox`, `chrome`, `edge`, ...) matching
  /// `WebBlockServer.isBrowserExtensionConnected`.
  static String? browserFamilyForPackage(String? packageName) {
    final pkg = packageName?.trim().toLowerCase();
    if (pkg == null || pkg.isEmpty) return null;
    for (final spec in AndroidPlatformServices.knownBrowserSpecs) {
      if (spec.packageName == pkg) {
        if (spec.family == 'firefox') return 'firefox';
        if (spec.id.startsWith('chrome')) return 'chrome';
        return spec.id;
      }
    }
    return null;
  }

  static bool isLauncherPackage(String packageName) {
    final lower = packageName.trim().toLowerCase();
    return lower.contains('launcher') ||
        lower.endsWith('.home') ||
        lower.contains('trebuchet') ||
        lower.contains('lawnchair');
  }

  static String localizeReason(
    AppLocalizations l10n,
    String reasonCode,
    String? customReason, {
    bool isSite = false,
  }) {
    final baseReason = switch (reasonCode.trim().toLowerCase()) {
      'forced' => isSite ? l10n.motivoSiteForcado : l10n.motivoForcado,
      'penalty' => l10n.motivoPenalidade,
      'window' => l10n.motivoJanela,
      'leisure' => l10n.motivoLazer,
      'pomodoro' => l10n.motivoPomodoro,
      'quota' => l10n.motivoQuota,
      'adult' => l10n.conteudoAdultoDetectadoNaTela,
      _ => l10n.bloqueadoPelasRegras,
    };
    final custom = customReason?.trim();
    if (custom != null && custom.isNotEmpty) {
      return '$baseReason\n“$custom”';
    }
    return baseReason;
  }

  static String localizeUnlock(
    AppLocalizations l10n,
    String reasonCode,
    int? secondsUntilUnlock,
  ) {
    if (secondsUntilUnlock != null && secondsUntilUnlock > 0) {
      return l10n.liberaEm(formatDuration(secondsUntilUnlock));
    }
    return switch (reasonCode.trim().toLowerCase()) {
      'forced' => l10n.bloqueioManualAtivo,
      'window' => l10n.foraDoHorarioPermitido,
      'pomodoro' => l10n.ateOFimDoCicloDeFoco,
      'adult' => l10n.bloqueioManualAtivo,
      _ => '',
    };
  }

  static String formatDuration(int seconds) {
    final clamped = seconds < 0 ? 0 : seconds;
    final hours = clamped ~/ 3600;
    final mins = (clamped % 3600) ~/ 60;
    final secs = clamped % 60;
    if (hours > 0) {
      return mins > 0 ? '${hours}h ${mins}min' : '${hours}h';
    }
    if (mins > 0) {
      return secs > 0 ? '${mins}min ${secs}s' : '${mins}min';
    }
    return '${secs}s';
  }

  Future<bool> _readAntiCheatActive() async {
    try {
      final state = await _getAntiCheatStateFn();
      return state.isActive;
    } catch (_) {
      return _lastSyncedAntiCheatActive ?? false;
    }
  }

  Future<List<String>> _loadAllowedAppPackages() async {
    try {
      final groups = await _getWhitelistGroupsFn();
      if (groups.isEmpty) return const [];
      final parsed = WhitelistService.parseAllGroups(groups);
      final pkgs = <String>{};
      for (final item in parsed.apps) {
        final id = WhitelistService.appIdentity(item.raw, item.name);
        if (id.isNotEmpty) pkgs.add(id);
      }
      final sorted = pkgs.toList()..sort();
      return sorted;
    } catch (_) {
      return const [];
    }
  }

  Future<void> _syncFilterGuardState({bool force = false}) async {
    if (!isDbReady) return;
    List<String> active = const [];
    try {
      active = _getActiveFilterGuardServicesFn();
    } catch (_) {
      return;
    }
    final normalized = active.map((e) => e.trim().toLowerCase()).where((e) => e.isNotEmpty).toList()
      ..sort();
    final connectedBrowsers = <String>[
      if (_isBrowserExtensionConnected('firefox')) 'firefox',
    ];
    final allowedPackages = await _loadAllowedAppPackages();
    final apiPort = ChronosProfile.apiPort;
    final key =
        '${normalized.join(',')}|ext=${connectedBrowsers.join(',')}|port=$apiPort|allow=${allowedPackages.join(',')}';
    if (!force && key == _lastSyncedFilterGuardKey) return;
    _lastSyncedFilterGuardKey = key;
    final l10n = _l10n();
    await _platform.syncFilterGuardState(
      activeServices: normalized,
      badgeText: l10n.filtroSemSuporteBadge,
      openButtonText: l10n.abrirNoNavegadorFocado,
      dismissButtonText: l10n.voltarParaInicio,
      reasonTemplate: l10n.filtroSemSuporteAndroid('{service}'),
      connectedExtensionBrowsers: connectedBrowsers,
      apiPort: apiPort,
      allowedPackages: allowedPackages,
      unsupportedBrowserReason: l10n.navegadorSemSuporteAviso,
    );
  }

  Future<bool> _applyUnknownBrowserGuard(String pkg) async {
    final protectionActive =
        (await _readAntiCheatActive()) || _lastSyncedParentalDeviceOwnerActive == true;
    if (!protectionActive) return false;
    final isUnknown = await _platform.isUnknownBrowserPackage(pkg);
    if (!isUnknown) return false;

    _clearActiveBreath();
    _currentHasActiveRule = false;
    _isCurrentPackageBlocked = true;
    _lastTickSec = null;
    _shownBlockIdentity = pkg;
    _shownBlockIsSite = false;
    _shownFilterGuardIdentity = pkg;
    _shownFilterGuardServiceId = 'unsupported_browser';
    await _ensureAppLabelLoaded(pkg);
    final label = _appLabelCache[pkg]?.trim().isNotEmpty == true
        ? _appLabelCache[pkg]!.trim()
        : pkg;
    final l10n = _l10n();
    await _platform.showBlockScreen(
      groupName: label,
      reason: l10n.navegadorSemSuporteAviso,
      timeUntilUnlock: '',
      badgeText: l10n.filtroSemSuporteBadge,
      buttonText: l10n.abrirNoNavegadorFocado,
      dismissButtonText: l10n.voltarParaInicio,
      packageName: pkg,
      goHome: true,
      isSite: false,
      actionServiceId: 'unsupported_browser',
    );
    return true;
  }

  Future<FilterGuardDecisionDto?> _evaluateFilterGuardSafe({
    required String packageName,
    String? browserFamily,
    String? siteHost,
    bool? browserExtensionConnected,
  }) async {
    try {
      return await _evaluateFilterGuardFn(
        packageName: packageName,
        browserFamily: browserFamily,
        siteHost: siteHost,
        browserExtensionConnected: browserExtensionConnected,
      );
    } catch (_) {
      return null;
    }
  }

  Future<bool> _applyFilterGuardForNativeApp(String pkg) async {
    final guard = await _evaluateFilterGuardSafe(packageName: pkg);
    if (guard == null) return false;
    final shouldBlock =
        guard.action == 'block_native' || guard.action == 'block_native_app';
    if (!shouldBlock) {
      if (_shownFilterGuardIdentity == pkg) {
        _shownFilterGuardIdentity = null;
        _shownFilterGuardServiceId = null;
        if (_shownBlockIdentity == pkg) {
          _shownBlockIdentity = null;
          _shownBlockIsSite = false;
          await _platform.hideBlockScreen();
        }
      }
      return false;
    }

    _clearActiveBreath();
    _currentHasActiveRule = false;
    _isCurrentPackageBlocked = true;
    _lastTickSec = null;
    await _showFilterGuardBlockScreen(
      identity: pkg,
      packageName: pkg,
      guard: guard,
      isSite: false,
    );
    return true;
  }

  Future<bool> _applyFilterGuardForBrowserSite(
    String host, {
    String? originalUrl,
  }) async {
    final pkg = _currentPackageName ?? '';
    final browserFamily = browserFamilyForPackage(pkg);
    final extConnected = browserFamily != null && _isBrowserExtensionConnected(browserFamily);
    final guard = await _evaluateFilterGuardSafe(
      packageName: pkg,
      browserFamily: browserFamily,
      siteHost: host,
      browserExtensionConnected: extConnected,
    );
    debugPrint(
      '[SITE] guard host=$host pkg=$pkg family=$browserFamily ext=$extConnected '
      'action=${guard?.action} svc=${guard?.serviceId} reason=${guard?.reason}',
    );
    if (guard == null) return false;
    final shouldBlock =
        guard.action == 'redirect_browser' || guard.action == 'block_browser_site';
    if (!shouldBlock) {
      if (_shownFilterGuardIdentity != null) {
        final shownFg = _shownFilterGuardIdentity;
        _shownFilterGuardIdentity = null;
        _shownFilterGuardServiceId = null;
        if (shownFg == host && _shownBlockIdentity == host && _shownBlockIsSite) {
          _shownBlockIdentity = null;
          _shownBlockIsSite = false;
          await _platform.hideBlockScreen();
        }
      }
      return false;
    }

    if (_lastDismissedSite != null &&
        _lastDismissedSite == host &&
        _lastDismissedSiteTime != null &&
        _now().difference(_lastDismissedSiteTime!).inSeconds < 5) {
      debugPrint('[SITE] guard skip host=$host reason=dismissed_recently');
      return true;
    }
    _lastDismissedSite = null;
    _lastDismissedSiteTime = null;
    _clearActiveBreath();
    _currentSiteHasActiveRule = false;
    _isCurrentSiteBlocked = true;
    _lastSiteTickSec = null;

    if (await _navigateFilterGuardToBlockedPage(
      host,
      guard,
      originalUrl: originalUrl,
    )) {
      return true;
    }
    if (_currentSiteHost != host || !isBrowserPackage(_currentPackageName)) {
      debugPrint(
        '[SITE] guard skip_fallback_screen host=$host reason=left_page '
        'currentSite=$_currentSiteHost pkg=$_currentPackageName',
      );
      return true;
    }
    await _showFilterGuardBlockScreen(
      identity: host,
      packageName: _currentPackageName ?? host,
      guard: guard,
      isSite: true,
    );
    return true;
  }

  Future<bool> _navigateFilterGuardToBlockedPage(
    String host,
    FilterGuardDecisionDto guard, {
    String? originalUrl,
  }) async {
    final pkg = _currentPackageName;
    if (pkg == null || !isBrowserPackage(pkg)) {
      debugPrint('[SITE] guard_nav skip host=$host reason=not_browser pkg=$pkg');
      return false;
    }
    final navKey = '$pkg|$host';
    if (_failedNavSiteKey == navKey) {
      debugPrint('[SITE] guard_nav skip host=$host reason=failed_nav_key key=$navKey');
      return false;
    }
    final now = _now();
    final sameHost = _lastBlockPageHost == host && _lastBlockPageAt != null;
    final sinceLast = sameHost ? now.difference(_lastBlockPageAt!) : null;
    if (_blockPageNavPendingHost == host &&
        sinceLast != null &&
        sinceLast < const Duration(seconds: 2)) {
      debugPrint('[SITE] guard_nav skip host=$host reason=pending_debounce ms=${sinceLast.inMilliseconds}');
      return true;
    }
    final svcName = guard.serviceName.trim().isNotEmpty ? guard.serviceName.trim() : guard.serviceId;
    final targetUrl = resolveOriginalBlockedUrl(originalUrl, host);
    final url = guard.blockedUrl.trim().isNotEmpty
        ? guard.blockedUrl.trim()
        : 'http://127.0.0.1:${ChronosProfile.apiPort}/blocked'
            '?entity=filter_guard'
            '&reason=filter_unsupported'
            '&site=${Uri.encodeQueryComponent(host)}'
            '&rule=${Uri.encodeQueryComponent(svcName)}'
            '&url=${Uri.encodeQueryComponent(targetUrl)}';
    final ok = await _platform.navigateBrowserTo(packageName: pkg, url: url);
    debugPrint('[SITE] guard_nav host=$host pkg=$pkg ok=$ok url=$url');
    if (!ok) {
      _failedNavSiteKey = navKey;
      return false;
    }
    _failedNavSiteKey = null;
    // FILTER-GUARD never records open attempts (`open_attempts`) or tamper events.
    _lastBlockPageHost = host;
    _lastBlockPageAt = now;
    _blockPageNavPendingHost = host;
    _onBlockPageForHost = null;
    if (_shownBlockIsSite) {
      _shownBlockIdentity = null;
      _shownBlockIsSite = false;
      _shownFilterGuardIdentity = null;
      _shownFilterGuardServiceId = null;
      await _platform.hideBlockScreen();
    }
    return true;
  }

  Future<void> _showFilterGuardBlockScreen({
    required String identity,
    required String packageName,
    required FilterGuardDecisionDto guard,
    required bool isSite,
  }) async {
    if (isSite &&
        _shownBlockIdentity == identity &&
        _shownBlockIsSite &&
        _shownFilterGuardIdentity == identity &&
        _shownFilterGuardServiceId == guard.serviceId) {
      return;
    }
    _shownBlockIdentity = identity;
    _shownBlockIsSite = isSite;
    _shownFilterGuardIdentity = identity;
    _shownFilterGuardServiceId = guard.serviceId;
    if (isSite) {
      _lastSiteTickSec = null;
    } else {
      _lastTickSec = null;
    }
    final l10n = _l10n();
    final serviceDisplay = guard.serviceName.trim().isNotEmpty
        ? guard.serviceName.trim()
        : (guard.serviceId.isNotEmpty ? guard.serviceId : identity);
    final reasonText = isSite
        ? '${l10n.filtroSemSuporteNavegadorMotivo}\n${l10n.filtroSemSuporteAndroid(serviceDisplay)}'
        : l10n.filtroSemSuporteAndroid(serviceDisplay);

    await _platform.showBlockScreen(
      groupName: serviceDisplay,
      reason: reasonText,
      timeUntilUnlock: '',
      badgeText: l10n.filtroSemSuporteBadge,
      buttonText: l10n.abrirNoNavegadorFocado,
      dismissButtonText: isSite ? l10n.entendiVoltar : l10n.voltarParaInicio,
      packageName: packageName,
      goHome: !isSite,
      isSite: isSite,
      actionServiceId: guard.serviceId.isNotEmpty ? guard.serviceId : null,
    );
  }

  Future<void> _syncAntiCheatProtectionState({bool force = false}) async {
    if (!isDbReady && !(await _hasLoadedRulesSnapshotFn())) return;
    final active = await _readAntiCheatActive();
    if (!force && _lastSyncedAntiCheatActive == active) return;
    _lastSyncedAntiCheatActive = active;
    final l10n = _l10n();
    await _platform.setAntiCheatProtectionState(
      antiCheatActive: active,
      blockTitle: 'Chronos Anti-Burla',
      blockReason: l10n.oAntiCheatImpedeVoceDe,
      blockBadge: l10n.bloqueioBadge,
      blockButton: l10n.voltarParaInicio,
      a11yNotifTitle: 'Acessibilidade do Chronos desligada',
      a11yNotifBody: 'O Anti-Burla está ativo. Toque para reativar a Acessibilidade do Chronos.',
    );
  }

  Future<void> _syncParentalDeviceOwnerPolicies({bool force = false}) async {
    if (!isDbReady) return;
    final OnboardingStateDto onboarding;
    try {
      onboarding = await _getOnboardingStateFn();
    } catch (_) {
      return;
    }
    final shouldLock = onboarding.isOnboarded &&
        onboarding.appMode.toUpperCase() == 'PARENTAL' &&
        onboarding.deviceRole.toUpperCase() != 'PARENT';
    if (!force && _lastSyncedParentalDeviceOwnerActive == shouldLock) return;
    await _platform.setParentalModeActive(shouldLock);
    final isOwner = await _platform.isDeviceOwnerApp();
    if (!isOwner) {
      _lastSyncedParentalDeviceOwnerActive = shouldLock;
      return;
    }
    final ok = await _platform.syncParentalDeviceOwnerPolicies(shouldLock);
    if (ok) {
      _lastSyncedParentalDeviceOwnerActive = shouldLock;
    }
  }

  /// Syncs localized texts for the persistent Android foreground service notification.
  Future<void> syncForegroundNotificationTexts() async {
    final l10n = _l10n();
    await _platform.syncForegroundNotificationTexts(
      title: l10n.servicoNotificacaoTitulo,
      body: l10n.servicoNotificacaoCorpo,
      channelDescription: l10n.servicoNotificacaoCanalDescricao,
    );
  }

  Future<void> _ensureAppLabelLoaded(String packageName) async {
    final pkg = packageName.trim();
    if (pkg.isEmpty || _appLabelCache.containsKey(pkg)) return;
    final label = await _platform.getAppLabel(pkg);
    _appLabelCache[pkg] = label;
  }

  String _resolveTargetLabelSync({
    required String identity,
    required ForegroundDecisionDto decision,
    required bool isSite,
  }) {
    final l10n = _l10n();
    final cleanId = identity.trim();
    if (isSite) {
      if (decision.matchedEntityId == 'adult_filter') {
        return cleanId.isNotEmpty
            ? '$cleanId · ${l10n.conteudoAdultoDetectadoNaTela}'
            : l10n.conteudoAdultoDetectadoNaTela;
      }
      if (cleanId.isNotEmpty) return cleanId;
      final display = decision.displayName?.trim();
      if (display != null && display.isNotEmpty) return display;
      return l10n.appBloqueadoFallback;
    }

    final entityId = decision.matchedEntityId?.trim() ?? '';
    if (cleanId.isNotEmpty) {
      final byRuleAndPkg = _ruleAppLabelCache['$entityId\u0000${cleanId.toLowerCase()}'];
      if (byRuleAndPkg != null && byRuleAndPkg.isNotEmpty) return byRuleAndPkg;
      final byPkg = _ruleAppLabelCache['\u0000${cleanId.toLowerCase()}'];
      if (byPkg != null && byPkg.isNotEmpty) return byPkg;
      final fromPm = _appLabelCache[cleanId]?.trim();
      if (fromPm != null && fromPm.isNotEmpty) return fromPm;
    }

    final displayName = decision.displayName?.trim();
    if (displayName != null && displayName.isNotEmpty) return displayName;
    if (cleanId.isNotEmpty) return cleanId;
    return l10n.appBloqueadoFallback;
  }

  Future<String> _resolveTargetLabel({
    required String identity,
    required ForegroundDecisionDto decision,
    required bool isSite,
  }) async {
    if (!isSite && identity.trim().isNotEmpty) {
      await _ensureAppLabelLoaded(identity);
    }
    return _resolveTargetLabelSync(
      identity: identity,
      decision: decision,
      isSite: isSite,
    );
  }

  Future<void> _refreshRuleNotificationSettings({bool force = false}) async {
    if (!force && _ruleMetaByEntityId.isNotEmpty) return;
    final rules = await _getRulesFn();
    if (rules.isEmpty && _ruleMetaByEntityId.isEmpty) return;
    final next = <String, Map<String, dynamic>>{};
    final nextLabels = <String, String>{};
    final nextMeta = <String, ({String? icon, String targetType})>{};
    for (final rule in rules) {
      nextMeta[rule.entityId] = (icon: rule.icon, targetType: rule.targetType);
      final raw = rule.pattern.trim();
      if (rule.targetType.toUpperCase() == 'APP' &&
          raw.isNotEmpty &&
          !raw.startsWith('{') &&
          rule.displayName.trim().isNotEmpty) {
        final key = raw.toLowerCase();
        nextLabels['${rule.entityId}\u0000$key'] = rule.displayName.trim();
        nextLabels.putIfAbsent('\u0000$key', () => rule.displayName.trim());
      } else if (raw.startsWith('{')) {
        try {
          final decodedPat = jsonDecode(raw);
          if (decodedPat is Map && decodedPat['apps'] is List) {
            for (final entry in decodedPat['apps'] as List) {
              if (entry is Map) {
                final exec = (entry['exec'] ?? '').toString().trim().toLowerCase();
                final name = (entry['name'] ?? '').toString().trim();
                if (exec.isNotEmpty && name.isNotEmpty) {
                  nextLabels['${rule.entityId}\u0000$exec'] = name;
                  nextLabels.putIfAbsent('\u0000$exec', () => name);
                }
              }
            }
          }
        } catch (_) {}
      }

      final schedRaw = rule.scheduleJson?.trim() ?? '';
      if (schedRaw.isEmpty) continue;
      try {
        final decoded = jsonDecode(schedRaw);
        if (decoded is Map) {
          final map = <String, dynamic>{};
          if (decoded['notify_mode'] is String) {
            map['notify_mode'] = decoded['notify_mode'];
          }
          if (decoded['notify_interval_mins'] is num) {
            map['notify_interval_mins'] = (decoded['notify_interval_mins'] as num).toInt();
          }
          if (decoded['notify_remaining_mins'] is List) {
            map['notify_remaining_mins'] = (decoded['notify_remaining_mins'] as List)
                .whereType<num>()
                .map((e) => e.toInt())
                .toList();
          }
          if (map.isNotEmpty) {
            next[rule.entityId] = map;
          }
        }
      } catch (_) {}
    }
    _ruleNotifSettingsByEntityId = next;
    _ruleAppLabelCache = nextLabels;
    _ruleMetaByEntityId = nextMeta;
  }

  void _clearActiveMonitoredApp() {
    final active = _activeMonitoredApp;
    if (active != null) {
      _notificationService.clearMonitoredApp(active.sessionName, active.label);
      _activeMonitoredApp = null;
    }
  }

  void _clearActiveMonitoredSite() {
    final active = _activeMonitoredSite;
    if (active != null) {
      _notificationService.clearMonitoredApp(active.sessionName, active.label);
      _activeMonitoredSite = null;
    }
  }

  void _emitSessionNotifications({
    required String identity,
    required ForegroundDecisionDto decision,
    required bool isSite,
  }) {
    final entityId = decision.matchedEntityId;
    if (decision.isWhitelisted || entityId == null || entityId.isEmpty) {
      if (isSite) {
        _clearActiveMonitoredSite();
      } else {
        _clearActiveMonitoredApp();
      }
      return;
    }

    final displayName = decision.displayName?.trim();
    final sessionName = (displayName != null && displayName.isNotEmpty) ? displayName : identity;
    final targetLabel = _resolveTargetLabelSync(
      identity: identity,
      decision: decision,
      isSite: isSite,
    );
    final isBlockedNonQuota = decision.isBlocked && decision.reason.trim().toLowerCase() != 'quota';
    final quotaSec = isBlockedNonQuota ? 0 : decision.dailyQuotaSeconds.toInt();
    final remainingSec = decision.remainingSeconds.toInt();
    final consumedSec = decision.consumedSeconds.toInt();
    final isActiveNow = !decision.isBlocked;

    if (isActiveNow) {
      final entry = (sessionName: sessionName, label: targetLabel);
      if (isSite) {
        _activeMonitoredSite = entry;
      } else {
        _activeMonitoredApp = entry;
      }
    } else {
      if (isSite) {
        _clearActiveMonitoredSite();
      } else {
        _clearActiveMonitoredApp();
      }
    }

    final notifPrefs = _ruleNotifSettingsByEntityId[entityId];
    final sessionData = <String, dynamic>{
      'entity_id': entityId,
      'display_name': sessionName,
      'remaining_seconds': remainingSec,
      'consumed_seconds': consumedSec,
      'daily_quota_seconds': quotaSec,
      'is_blocked': decision.isBlocked,
      'is_active_now': isActiveNow,
      'detected_activity_label': targetLabel,
      ...?notifPrefs,
    };
    _notificationService.checkSession(sessionData);

    if (!decision.isBlocked && quotaSec > 0) {
      unawaited(
        _dispatchEntityQuotaReminders(
          entityId: entityId,
          displayName: sessionName,
          dailyQuotaSeconds: quotaSec,
          consumedSeconds: consumedSec,
          remainingSeconds: remainingSec,
        ),
      );
    }
  }

  Future<void> _dispatchEntityQuotaReminders({
    required String entityId,
    required String displayName,
    required int dailyQuotaSeconds,
    required int consumedSeconds,
    required int remainingSeconds,
  }) async {
    try {
      final events = await _evaluateQuotaRemindersFn(
        entityId: entityId,
        displayName: displayName,
        dailyQuotaSeconds: dailyQuotaSeconds,
        consumedSeconds: consumedSeconds,
        remainingSeconds: remainingSeconds,
      );
      if (events.isNotEmpty) {
        await _notificationService.dispatchQuotaReminderEvents(events);
        for (final ev in events) {
          final seq = ev.seq.toInt();
          if (seq == 0 || seq > _lastPillQuotaNoticeSeq) {
            if (seq > 0) _lastPillQuotaNoticeSeq = seq;
            await _platform.showPillQuotaNotice(
              displayName: ev.displayName,
              kind: ev.kind,
              value: ev.value.toInt(),
              level: ev.level,
              seq: seq,
            );
          }
        }
      }
    } catch (_) {}
    try {
      if (_takeDiskFullNoticeFn()) {
        await _notificationService.sendNotification(
          title: 'Chronos',
          body: _l10n().semEspacoContinuaContando,
          bypassFocusSilence: true,
        );
      }
    } catch (_) {}
  }

  ({
    String activityKey,
    String entityId,
    String displayName,
    String targetType,
    int remainingSeconds,
    int dailyQuotaSeconds,
    bool isBlocked,
  })? _candidateFromDecision({
    required String activityKey,
    required ForegroundDecisionDto decision,
    required String fallbackTargetType,
  }) {
    final entityId = decision.matchedEntityId?.trim();
    if (decision.isWhitelisted || decision.isBlocked || entityId == null || entityId.isEmpty) {
      return null;
    }
    final meta = _ruleMetaByEntityId[entityId];
    final display = decision.displayName?.trim();
    return (
      activityKey: activityKey,
      entityId: entityId,
      displayName: (display != null && display.isNotEmpty) ? display : decision.identity,
      targetType: meta?.targetType ?? fallbackTargetType,
      remainingSeconds: decision.remainingSeconds.toInt(),
      dailyQuotaSeconds: decision.dailyQuotaSeconds.toInt(),
      isBlocked: decision.isBlocked,
    );
  }

  ({
    String activityKey,
    String entityId,
    String displayName,
    String targetType,
    int remainingSeconds,
    int dailyQuotaSeconds,
    bool isBlocked,
  })? _activePillCandidate() {
    final pkg = _currentPackageName;
    if (pkg == null ||
        pkg.isEmpty ||
        pkg == chronosPackageName ||
        _isCurrentPackageBlocked ||
        _isCurrentSiteBlocked ||
        _activeBreath != null) {
      return null;
    }
    final appCand = _lastAppPillCandidate;
    final siteCand = _lastSitePillCandidate;
    if (appCand != null && siteCand != null) {
      if (appCand.dailyQuotaSeconds > 0 && siteCand.dailyQuotaSeconds > 0) {
        return appCand.remainingSeconds < siteCand.remainingSeconds ? appCand : siteCand;
      }
      if (siteCand.dailyQuotaSeconds > 0) return siteCand;
      if (appCand.dailyQuotaSeconds > 0) return appCand;
      return siteCand;
    }
    return siteCand ?? appCand;
  }

  Future<void> _syncPillConfig({bool force = false}) async {
    try {
      final enabled = await _getDesktopPillEnabledFn();
      final filters = await _getFocusFiltersFn();
      final uiStyle = await _getUiStyleFn();
      final themeMode = await _getThemeModeFn();
      final alpha = (filters?.hudAlpha ?? 0.94).clamp(0.15, 1.0);
      final scale = (filters?.hudScale ?? 1.0).clamp(0.70, 1.60);
      final hideToEye = filters?.hudHideToEye ?? true;
      final key = '$enabled|$alpha|$scale|$hideToEye|$uiStyle|$themeMode';
      if (!force && key == _lastSentPillConfigKey) return;
      final ok = await _platform.syncPillConfig(
        enabled: enabled,
        alpha: alpha,
        scale: scale,
        hideToEye: hideToEye,
        uiStyle: uiStyle,
        themeMode: themeMode,
      );
      if (ok) {
        _lastSentPillConfigKey = key;
      }
    } catch (_) {}
  }

  Future<void> _syncPillOverlay() async {
    try {
      final cand = _activePillCandidate();
      if (cand == null) {
        if (_lastSentPillActive != false) {
          _lastSentPillActive = false;
          _lastSentPillStateKey = null;
          await _platform.hidePillOverlay();
        }
        return;
      }
      final meta = _ruleMetaByEntityId[cand.entityId];
      final iconName = meta?.icon;
      final targetType = meta?.targetType ?? cand.targetType;
      final stateKey =
          '${cand.activityKey}|${cand.entityId}|${cand.displayName}|$iconName|$targetType|${cand.remainingSeconds}|${cand.dailyQuotaSeconds}|${cand.isBlocked}';
      if (_lastSentPillActive == true && stateKey == _lastSentPillStateKey) {
        return;
      }
      final ok = await _platform.updatePillState(
        active: true,
        activityKey: cand.activityKey,
        entityId: cand.entityId,
        displayName: cand.displayName,
        iconName: iconName,
        targetType: targetType,
        remainingSeconds: cand.remainingSeconds,
        dailyQuotaSeconds: cand.dailyQuotaSeconds,
        isBlocked: cand.isBlocked,
      );
      if (ok) {
        _lastSentPillActive = true;
        _lastSentPillStateKey = stateKey;
      }
    } catch (_) {}
  }

  String? _lastTilePhase;
  int _lastTileCycle = -1;
  int _lastTileRemaining = 0;

  /// F-11a: keeps the quick-settings tile in step with the Pomodoro (also when the change comes
  /// from the app or sync). Pushes only on phase/cycle change or a restart (remaining grew).
  Future<void> _syncPomodoroTile(PomodoroStateDto state) async {
    final remaining = state.remainingSeconds.toInt();
    final changed = state.phase != _lastTilePhase ||
        state.cycle != _lastTileCycle ||
        remaining > _lastTileRemaining + 2;
    _lastTilePhase = state.phase;
    _lastTileCycle = state.cycle;
    _lastTileRemaining = remaining;
    if (!changed) return;
    try {
      await _platform.updatePomodoroTile(phase: state.phase, remainingSeconds: remaining);
    } catch (_) {}
  }

  Future<void> _checkPomodoroTransitions() async {
    final state = await _getPomodoroStateFn();
    if (state == null) return;
    await _syncPomodoroTile(state);
    final prev = _lastPomodoroPhase;
    _lastPomodoroPhase = state.phase;
    if (prev == null || prev == state.phase) return;

    final l10n = _l10n();
    final body = switch (state.phase) {
      'FOCUS' => l10n.pomodoroNotifFoco(state.cycle, state.totalCycles),
      'BREAK' => l10n.pomodoroNotifPausa(state.breakMinutes),
      _ => l10n.pomodoroNotifFim,
    };
    await _notificationService.sendNotificationIfNotRecent(
      title: l10n.pomodoroTitulo,
      body: body,
      urgency: 'normal',
      expireTimeMs: 0,
    );
  }

  Future<void> _syncGrayscale({bool force = false}) async {
    final cfg = await _getGrayscaleConfigFn();
    double intensity = 0.0;
    String scope = 'browser';
    if (cfg != null) {
      intensity = cfg.currentIntensity.isFinite ? cfg.currentIntensity.clamp(0.0, 1.0) : 0.0;
      scope = cfg.scope.trim().toLowerCase();
      if (cfg.mode == 'off') {
        final filters = await _getFocusFiltersFn();
        if (filters?.globalGrayscale == true) {
          intensity = 1.0;
          scope = 'browser';
        }
      }
    } else {
      final filters = await _getFocusFiltersFn();
      if (filters?.globalGrayscale == true) {
        intensity = 1.0;
        scope = 'browser';
      }
    }

    final browserFamily = browserFamilyForPackage(_currentPackageName);
    final extConnected =
        browserFamily != null && _isBrowserExtensionConnected(browserFamily);
    final internalTabFocused =
        browserFamily != null && _isBrowserInternalTab(browserFamily);
    final appliesNow = switch (scope) {
      'system' || 'both' => intensity > 0.001,
      _ => intensity > 0.001 &&
          isBrowserPackage(_currentPackageName) &&
          (!extConnected || internalTabFocused),
    };
    final effectiveIntensity = appliesNow ? intensity : 0.0;
    final pct = (effectiveIntensity * 100.0).round().clamp(0, 100);
    if (!force && pct == _lastAppliedGrayscalePct) return;

    if (pct > 0) {
      final mode = await _platform.setSystemGrayscale(effectiveIntensity);
      if (mode != 'unavailable') {
        _lastAppliedGrayscalePct = pct;
      }
    } else if (_lastAppliedGrayscalePct == null || _lastAppliedGrayscalePct! > 0 || force) {
      await _platform.clearSystemGrayscale();
      _lastAppliedGrayscalePct = 0;
    }
  }

  Future<void> _syncTrustedClock({bool forceTimeChangedCheck = false}) async {
    final info = await _platform.getMonotonicClockInfo();
    final tzId = info?.timeZoneId;
    if (tzId != null && tzId.isNotEmpty) {
      try {
        _setAndroidSystemTimezoneFn(tzId);
      } catch (_) {}
    }
    try {
      syncLocalTimezoneOffset(offsetSeconds: _now().timeZoneOffset.inSeconds);
    } catch (_) {}
    if (info == null) return;
    final pendingTimeChanged = forceTimeChangedCheck ? await _platform.consumePendingTimeChanged() : false;
    try {
      final AndroidClockSyncResult res;
      if (pendingTimeChanged) {
        res = await _notifyTimeChangedFn(
          elapsedRealtimeMs: info.elapsedRealtimeMs,
          wallNowSecs: info.wallNowSecs,
          bootCount: info.bootCount,
        );
      } else {
        res = await _syncTrustedClockFn(
          elapsedRealtimeMs: info.elapsedRealtimeMs,
          wallNowSecs: info.wallNowSecs,
          bootCount: info.bootCount,
        );
      }
      if (res.clockTamperDetected) {
        final detail = res.eventDetail?.trim();
        unawaited(
          _notificationService.notifyAntiCheatAlert(
            title: 'Chronos Anti-Burla',
            body: (detail != null && detail.isNotEmpty)
                ? detail
                : 'Alteração do relógio do dispositivo detectada.',
          ),
        );
      }
    } catch (_) {}
  }

  Future<void> _flushPendingTamperEvents() async {
    final events = await _platform.consumePendingTamperEvents();
    for (final ev in events) {
      final kind = (ev['kind'] ?? '').toString().trim();
      if (kind.isEmpty) continue;
      final detail = (ev['detail'] ?? '').toString();
      final applyPenalty = ev['applyPenaltyIfConfigured'] == true;
      try {
        await _recordTamperEventFn(
          kind: kind,
          detail: detail,
          applyPenaltyIfConfigured: applyPenalty,
        );
      } catch (_) {}
      if (detail.trim().isNotEmpty) {
        await _notificationService.notifyAntiCheatAlert(
          title: 'Chronos Anti-Burla',
          body: detail.trim(),
        );
      }
    }
  }

  Future<void> _checkAccessibilityAntiCheat() async {
    final antiCheatActive = await _readAntiCheatActive();
    final perms = await _platform.getPermissionsStatus();
    if (!perms.containsKey('accessibility')) return;
    final accessibilityEnabled = perms['accessibility'] ?? false;

    if (!antiCheatActive) {
      if (_accessibilityDisableLogged || _accessibilityReturnPenaltyPending) {
        _accessibilityDisableLogged = false;
        _accessibilityReturnPenaltyPending = false;
        await _platform.setAccessibilityReturnPenaltyPending(false);
        await _platform.hideAccessibilityDisabledNotification();
      }
      return;
    }

    if (!accessibilityEnabled) {
      await _platform.showAccessibilityDisabledNotification(
        title: 'Acessibilidade do Chronos desligada',
        body: 'O Anti-Burla está ativo. Toque para reativar a Acessibilidade do Chronos.',
      );
      if (!_accessibilityDisableLogged) {
        _accessibilityDisableLogged = true;
        _accessibilityReturnPenaltyPending = true;
        // Already pending: the Kotlin service (or a previous Dart engine) recorded this event.
        if (await _platform.isAccessibilityReturnPenaltyPending()) return;
        await _platform.setAccessibilityReturnPenaltyPending(true);
        try {
          await _recordTamperEventFn(
            kind: 'accessibility_disabled',
            detail: 'Acessibilidade do Chronos desligada com Anti-Burla ativo',
            applyPenaltyIfConfigured: false,
          );
        } catch (_) {}
      }
      return;
    }

    await _platform.hideAccessibilityDisabledNotification();
    final pendingPenalty = _accessibilityReturnPenaltyPending ||
        await _platform.isAccessibilityReturnPenaltyPending();
    if (pendingPenalty) {
      _accessibilityReturnPenaltyPending = false;
      _accessibilityDisableLogged = false;
      await _platform.setAccessibilityReturnPenaltyPending(false);
      try {
        await _applyTamperPenaltyFn();
      } catch (_) {}
      if (_currentPackageName != null && _currentPackageName != chronosPackageName) {
        try {
          final decision = await _evaluateForeground(_currentPackageName!);
          await _applyAppDecision(_currentPackageName!, decision);
        } catch (_) {}
      }
    }
  }

  /// The app or site that was in front when the device was locked is evaluated at once: no
  /// dismiss cooldown, and the same block is not counted as a new attempt.
  Future<void> _reblockAfterUnlock() async {
    final dismissed = _lastDismissedSite;
    if (dismissed != null && dismissed == _currentSiteHost && _shownBlockIdentity == null) {
      _shownBlockIdentity = dismissed;
      _shownBlockIsSite = true;
      _lastBlockPageHost = dismissed;
      _lastBlockPageAt = _lastDismissedSiteTime;
    }
    _lastDismissedSite = null;
    _lastDismissedSiteTime = null;
    final pkg = _currentPackageName;
    if (pkg == null || isOwnPackage(pkg)) return;
    await _applyAppDecision(pkg, await _evaluateForeground(pkg));
  }

  Future<void> _handleSystemEvent(Map<String, dynamic> event) async {
    final type = (event['type'] ?? '').toString();
    switch (type) {
      case 'tamper':
        final kind = (event['kind'] ?? '').toString().trim();
        if (kind.isEmpty) return;
        final detail = (event['detail'] ?? '').toString();
        final applyPenalty = event['applyPenaltyIfConfigured'] == true;
        try {
          await _recordTamperEventFn(
            kind: kind,
            detail: detail,
            applyPenaltyIfConfigured: applyPenalty,
          );
        } catch (_) {}
        if (detail.trim().isNotEmpty) {
          await _notificationService.notifyAntiCheatAlert(
            title: 'Chronos Anti-Burla',
            body: detail.trim(),
          );
        }
        break;
      case 'time_changed':
        final tzRaw = event['timeZoneId']?.toString().trim();
        if (tzRaw != null && tzRaw.isNotEmpty) {
          try {
            _setAndroidSystemTimezoneFn(tzRaw);
          } catch (_) {}
        }
        final elapsed = event['elapsedRealtimeMs'];
        final wall = event['wallNowSecs'];
        final bootRaw = event['bootCount'];
        if (elapsed is num) {
          try {
            final res = await _notifyTimeChangedFn(
              elapsedRealtimeMs: elapsed.toInt(),
              wallNowSecs: wall is num ? wall.toInt() : null,
              bootCount: (bootRaw is num && bootRaw.toInt() >= 0) ? bootRaw.toInt() : null,
            );
            if (res.clockTamperDetected) {
              final detail = res.eventDetail?.trim();
              unawaited(
                _notificationService.notifyAntiCheatAlert(
                  title: 'Chronos Anti-Burla',
                  body: (detail != null && detail.isNotEmpty)
                      ? detail
                      : 'Alteração do relógio do dispositivo detectada.',
                ),
              );
            }
          } catch (_) {}
        } else {
          await _syncTrustedClock(forceTimeChangedCheck: true);
        }
        if (_currentPackageName != null && _currentPackageName != chronosPackageName) {
          try {
            final decision = await _evaluateForeground(_currentPackageName!);
            await _applyAppDecision(_currentPackageName!, decision);
          } catch (_) {}
        }
        await syncDnsBlockedDomains();
        await _syncGrayscale(force: true);
        break;
      case 'accessibility_changed':
        await _checkAccessibilityAntiCheat();
        break;
      case 'screen_locked':
        if (_activeBreath != null) _breathPausedAt ??= _now();
        break;
      case 'screen_unlocked':
        await _syncBreathPause();
        await _reblockAfterUnlock();
        break;
      case 'overlay_dismissed':
        if (_activeBreath != null) {
          await _cancelActiveBreathAsGaveUp();
        }
        if (_shownBlockIsSite && _shownBlockIdentity != null) {
          _lastDismissedSite = _shownBlockIdentity;
          _lastDismissedSiteTime = _now();
        }
        _shownBlockIdentity = null;
        _shownBlockIsSite = false;
        _shownFilterGuardIdentity = null;
        _shownFilterGuardServiceId = null;
        _failedNavSiteKey = null;
        break;
    }
  }
}

/// Entrypoint for the headless Android `ChronosForegroundService` Dart engine.
@pragma('vm:entry-point')
Future<void> androidEnforcementMain() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  setChronosProfile(dev: ChronosProfile.isDev);
  // ADULT-1: a guarda do Android usa a lista +18 do núcleo (sementes + lista completa).
  AdultDomainList.coreLookup = (host) => adultIsListedDomain(host: host);
  final dir = await getApplicationDocumentsDirectory();
  try {
    final protection = await AndroidPlatformServices().getProtectionStateOutsideDb();
    await setAndroidProtectionStateOutsideDb(state: protection);
  } catch (_) {}
  final dbOk = await setupDatabase(appDataDir: dir.path);
  AndroidEnforcementService.instance.setDbReady(dbOk);
  final exportDir = await AndroidPlatformServices().getExportDirectory();
  if (exportDir != null && exportDir.isNotEmpty) {
    await setUserExportDir(exportDir: exportDir);
  }
  try {
    final onboarding = await getOnboardingState();
    setAppLanguageCode(
      onboarding.isOnboarded ? await getPrimaryLanguage() : systemLanguageCode(),
    );
  } catch (_) {}
  await AndroidEnforcementService.instance.start();
}
