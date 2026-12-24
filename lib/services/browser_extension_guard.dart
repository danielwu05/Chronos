import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../src/rust/api/adult.dart';
import '../src/rust/api/simple.dart';
import 'app_locale.dart';
import 'app_profile.dart';
import 'browser_extension_installer.dart';
import 'notification_service.dart';
import 'web_block_server.dart';

/// Supported desktop browser families for EXT-REMOVE enforcement.
const Set<String> kSupportedExtensionBrowserFamilies = {
  'chrome',
  'edge',
  'brave',
  'chromium',
  'firefox',
};

const Duration kExtensionReportGracePeriod = Duration(seconds: 20);
const Duration kReopenWithoutExtensionCooldown = Duration(seconds: 60);
const Duration kInstallerGracePeriod = Duration(seconds: 60);
const Duration kGuideOpenMaxGracePeriod = Duration(minutes: 10);
const Duration kExtensionMissingNotifyCooldown = Duration(seconds: 15);
const String kPendingBreathCloseReason = 'respiro_sem_extensao';

/// Normalizes a browser identifier/family into one of the 5 desktop browser families
/// supported by Chronos extensions (`chrome`, `edge`, `brave`, `chromium`, `firefox`).
/// Returns `null` for unsupported/unknown browsers (CA-17).
String? normalizeSupportedBrowserFamily(String raw) {
  final s = raw.trim().toLowerCase();
  if (s.isEmpty) return null;
  switch (s) {
    case 'edge':
    case 'msedge':
    case 'microsoft-edge':
    case 'microsoft edge':
      return 'edge';
    case 'brave':
    case 'brave-browser':
    case 'brave browser':
      return 'brave';
    case 'chromium':
    case 'chromium-browser':
      return 'chromium';
    case 'chrome':
    case 'google-chrome':
    case 'google chrome':
    case 'chrome-beta':
      return 'chrome';
    case 'firefox':
    case 'firefox-developer':
    case 'firefox-esr':
    case 'mozilla firefox':
    case 'waterfox':
    case 'librewolf':
    case 'zen':
      return 'firefox';
    default:
      return null;
  }
}

/// Returns a human-readable browser name for user notifications.
String browserFamilyDisplayName(String family) {
  switch (normalizeSupportedBrowserFamily(family)) {
    case 'edge':
      return 'Microsoft Edge';
    case 'chrome':
      return 'Google Chrome';
    case 'brave':
      return 'Brave';
    case 'chromium':
      return 'Chromium';
    case 'firefox':
      return 'Firefox';
    default:
      return family;
  }
}

/// Detects private/InPrivate/Incognito browser windows from their window title.
bool isPrivateBrowserWindowTitle(String title) {
  final lower = title.trim().toLowerCase();
  if (lower.isEmpty) return false;
  const markers = [
    'inprivate',
    'incognito',
    'private browsing',
    'navegação privada',
    'navegacao privada',
    'navegação privativa',
    'navegacao privativa',
    'navegação anônima',
    'navegacao anonima',
  ];
  return markers.any(lower.contains);
}

bool isWithinInstallerGracePeriod({
  required DateTime now,
  DateTime? lastInstallAt,
}) {
  if (lastInstallAt == null) return false;
  final installElapsedMs = now.millisecondsSinceEpoch - lastInstallAt.millisecondsSinceEpoch;
  final graceMs = kInstallerGracePeriod.inMilliseconds;
  return installElapsedMs >= -graceMs && installElapsedMs <= graceMs;
}

bool isWithinGuideOpenGracePeriod({
  required DateTime now,
  required bool isGuideOpen,
  DateTime? guideOpenedAt,
}) {
  if (!isGuideOpen || guideOpenedAt == null) return false;
  final elapsedMs = now.millisecondsSinceEpoch - guideOpenedAt.millisecondsSinceEpoch;
  if (elapsedMs < 0) {
    // Clock stepped backwards: never grant infinite grace.
    return false;
  }
  return elapsedMs <= kGuideOpenMaxGracePeriod.inMilliseconds;
}

bool hasFreshExtensionReport({
  required DateTime now,
  DateTime? lastReportAt,
}) {
  if (lastReportAt == null) return false;
  final nowMs = now.millisecondsSinceEpoch;
  if (lastReportAt.millisecondsSinceEpoch > nowMs) {
    // Clock stepped backwards: treat future timestamp as a recent report.
    return true;
  }
  return (nowMs - lastReportAt.millisecondsSinceEpoch) <=
      kExtensionReportGracePeriod.inMilliseconds;
}

bool isWithinBrowserOpenGracePeriod({
  required DateTime now,
  DateTime? browserOpenedAt,
}) {
  if (browserOpenedAt == null) return false;
  final elapsedMs =
      now.millisecondsSinceEpoch - browserOpenedAt.millisecondsSinceEpoch;
  if (elapsedMs < 0) {
    // Clock stepped backwards: never grant infinite grace.
    return false;
  }
  return elapsedMs <= kExtensionReportGracePeriod.inMilliseconds;
}

bool shouldCloseBrowserForPendingBreath({
  required String browserFamily,
  required DateTime now,
  DateTime? lastReportAt,
  DateTime? browserOpenedAt,
  DateTime? lastInstallAt,
  required bool isForegroundWindow,
  required bool hasPendingBreathSite,
  bool isGuideOpen = false,
  DateTime? guideOpenedAt,
}) {
  if (normalizeSupportedBrowserFamily(browserFamily) == null) {
    return false;
  }
  if (!isForegroundWindow || !hasPendingBreathSite) {
    return false;
  }
  if (isWithinInstallerGracePeriod(now: now, lastInstallAt: lastInstallAt) ||
      isWithinGuideOpenGracePeriod(
        now: now,
        isGuideOpen: isGuideOpen,
        guideOpenedAt: guideOpenedAt,
      )) {
    return false;
  }
  if (hasFreshExtensionReport(now: now, lastReportAt: lastReportAt)) {
    return false;
  }
  return !isWithinBrowserOpenGracePeriod(
    now: now,
    browserOpenedAt: browserOpenedAt,
  );
}

/// Pure decision function (EXT-REMOVE): determines whether a running browser family
/// (or one of its private windows) must be closed because the Chronos extension is absent.
bool shouldCloseBrowserWithoutExtension({
  required bool antiCheatActive,
  bool hasParentalGuardianRule = false,
  required String browserFamily,
  required DateTime now,
  DateTime? lastReportAt,
  DateTime? browserOpenedAt,
  bool isPrivateWindow = false,
  bool? incognitoAllowed,
  DateTime? lastInstallAt,
  bool isForegroundWindow = false,
  bool hasPendingBreathSite = false,
  bool isGuideOpen = false,
  DateTime? guideOpenedAt,
}) {
  if (normalizeSupportedBrowserFamily(browserFamily) == null) {
    return false;
  }
  if (isWithinInstallerGracePeriod(now: now, lastInstallAt: lastInstallAt) ||
      isWithinGuideOpenGracePeriod(
        now: now,
        isGuideOpen: isGuideOpen,
        guideOpenedAt: guideOpenedAt,
      )) {
    return false;
  }
  if (shouldCloseBrowserForPendingBreath(
    browserFamily: browserFamily,
    now: now,
    lastReportAt: lastReportAt,
    browserOpenedAt: browserOpenedAt,
    lastInstallAt: lastInstallAt,
    isForegroundWindow: isForegroundWindow,
    hasPendingBreathSite: hasPendingBreathSite,
    isGuideOpen: isGuideOpen,
    guideOpenedAt: guideOpenedAt,
  )) {
    return true;
  }
  if (!antiCheatActive && !hasParentalGuardianRule) {
    return false;
  }

  final reportGraceMs = kExtensionReportGracePeriod.inMilliseconds;
  final nowMs = now.millisecondsSinceEpoch;
  final hasFreshReport = hasFreshExtensionReport(now: now, lastReportAt: lastReportAt);

  if (isPrivateWindow) {
    if (incognitoAllowed == false) {
      return true;
    }
    if (incognitoAllowed != true && hasFreshReport) {
      return true;
    }
  }

  if (hasFreshReport && (!isPrivateWindow || incognitoAllowed == true)) {
    return false;
  }

  if (browserOpenedAt == null) {
    return true;
  }
  if (browserOpenedAt.millisecondsSinceEpoch > nowMs) {
    // Clock stepped backwards since open: treat as newly opened.
    return false;
  }
  return (nowMs - browserOpenedAt.millisecondsSinceEpoch) > reportGraceMs;
}

class OpenBrowserWindowSnapshot {
  final String family;
  final String title;
  final int pid;
  final bool isPrivate;
  final bool isForeground;

  const OpenBrowserWindowSnapshot({
    required this.family,
    required this.title,
    required this.pid,
    required this.isPrivate,
    this.isForeground = false,
  });
}

typedef BrowserCloseCallback = Future<bool> Function(
  String family, {
  required bool privateOnly,
});

typedef BrowserCloseWithReasonCallback = Future<bool> Function(
  String family,
  String reason,
);

typedef PendingBreathTitleCheckCallback = Future<bool> Function(String title);

typedef GuardNotificationCallback = Future<void> Function({
  required String title,
  required String body,
  required String urgency,
  String? tag,
  String? actionLabel,
  Future<void> Function()? onAction,
});

/// Monitors running desktop browsers when Anti-Burla (or parental guardian rule)
/// is active and closes browsers/private windows missing the Chronos extension.
class BrowserExtensionGuard {
  static final BrowserExtensionGuard instance = BrowserExtensionGuard._();

  static DateTime? _lastInstallAt;
  static DateTime? get lastInstallAt => _lastInstallAt;

  static bool _isGuideOpen = false;
  static bool get isGuideOpen => _isGuideOpen;
  static DateTime? _guideOpenedAt;
  static DateTime? get guideOpenedAt => _guideOpenedAt;

  static void markInstallStarted([DateTime? at]) {
    _lastInstallAt = at ?? DateTime.now();
  }

  /// Marks the unpacked extension guide dialog as open, granting up to
  /// [kGuideOpenMaxGracePeriod] (10 min) without renewing on reopen inside that window.
  static void markGuideOpened([DateTime? at]) {
    final now = at ?? DateTime.now();
    if (!_isGuideOpen &&
        (_guideOpenedAt == null ||
            now.isAfter(_guideOpenedAt!.add(kGuideOpenMaxGracePeriod)))) {
      _guideOpenedAt = now;
    }
    _isGuideOpen = true;
  }

  static void markGuideClosed() {
    _isGuideOpen = false;
  }

  @visibleForTesting
  static void resetForTest() {
    _lastInstallAt = null;
    _isGuideOpen = false;
    _guideOpenedAt = null;
    instance._browserOpenedAt.clear();
    instance._lastClosedForMissingExtAt.clear();
    instance._lastNotifiedAt.clear();
  }

  final DateTime Function() _nowFn;
  final bool Function() _isAndroidFn;
  final bool Function() _shouldApplyPoliciesFn;
  final Future<bool> Function() _isEnforcementActiveFn;
  final Future<List<OpenBrowserWindowSnapshot>> Function() _getOpenWindowsFn;
  final Future<Map<String, DateTime>> Function() _getExtensionReportsFn;
  final Future<Map<String, bool>> Function() _getIncognitoAccessFn;
  final BrowserCloseCallback _closeBrowserFn;
  final BrowserCloseWithReasonCallback _closeBrowserWithReasonFn;
  final PendingBreathTitleCheckCallback _hasPendingBreathForTitleFn;
  final GuardNotificationCallback _sendNotificationFn;
  final Future<void> Function(String family) _onReinstallPressedFn;
  final DateTime? Function() _lastInstallAtFn;
  final bool Function() _isGuideOpenFn;
  final DateTime? Function() _guideOpenedAtFn;

  final Map<String, DateTime> _browserOpenedAt = {};
  final Map<String, DateTime> _lastClosedForMissingExtAt = {};
  final Map<String, DateTime> _lastNotifiedAt = {};
  bool _checking = false;

  BrowserExtensionGuard._raw(
    this._nowFn,
    this._isAndroidFn,
    this._shouldApplyPoliciesFn,
    this._isEnforcementActiveFn,
    this._getOpenWindowsFn,
    this._getExtensionReportsFn,
    this._getIncognitoAccessFn,
    this._closeBrowserFn,
    this._closeBrowserWithReasonFn,
    this._hasPendingBreathForTitleFn,
    this._sendNotificationFn,
    this._onReinstallPressedFn,
    this._lastInstallAtFn,
    this._isGuideOpenFn,
    this._guideOpenedAtFn,
  );

  BrowserExtensionGuard._()
      : this._raw(
          DateTime.now,
          () => Platform.isAndroid,
          ChronosProfile.shouldDevApplyPolicies,
          _defaultIsEnforcementActive,
          _defaultGetOpenWindows,
          _defaultGetExtensionReports,
          _defaultGetIncognitoAccess,
          _defaultCloseBrowser,
          _defaultCloseBrowserWithReason,
          _defaultHasPendingBreathForTitle,
          _defaultSendNotification,
          BrowserExtensionInstaller.openReinstallForBrowser,
          () => _lastInstallAt,
          () => _isGuideOpen,
          () => _guideOpenedAt,
        );

  @visibleForTesting
  factory BrowserExtensionGuard.forTest({
    DateTime Function()? nowFn,
    bool Function()? isAndroidFn,
    bool Function()? shouldApplyPoliciesFn,
    required Future<bool> Function() isEnforcementActiveFn,
    required Future<List<OpenBrowserWindowSnapshot>> Function() getOpenWindowsFn,
    required Future<Map<String, DateTime>> Function() getExtensionReportsFn,
    required Future<Map<String, bool>> Function() getIncognitoAccessFn,
    required BrowserCloseCallback closeBrowserFn,
    BrowserCloseWithReasonCallback? closeBrowserWithReasonFn,
    PendingBreathTitleCheckCallback? hasPendingBreathForTitleFn,
    required GuardNotificationCallback sendNotificationFn,
    required Future<void> Function(String family) onReinstallPressedFn,
    DateTime? Function()? lastInstallAtFn,
    bool Function()? isGuideOpenFn,
    DateTime? Function()? guideOpenedAtFn,
  }) =>
      BrowserExtensionGuard._raw(
        nowFn ?? DateTime.now,
        isAndroidFn ?? (() => false),
        shouldApplyPoliciesFn ?? ChronosProfile.shouldDevApplyPolicies,
        isEnforcementActiveFn,
        getOpenWindowsFn,
        getExtensionReportsFn,
        getIncognitoAccessFn,
        closeBrowserFn,
        closeBrowserWithReasonFn ??
            ((family, reason) => closeBrowserFn(family, privateOnly: false)),
        hasPendingBreathForTitleFn ?? ((_) async => false),
        sendNotificationFn,
        onReinstallPressedFn,
        lastInstallAtFn ?? (() => _lastInstallAt),
        isGuideOpenFn ?? (() => _isGuideOpen),
        guideOpenedAtFn ?? (() => _guideOpenedAt),
      );

  static Future<bool> _defaultIsEnforcementActive() async {
    if (!ChronosProfile.shouldDevApplyPolicies()) return false;
    try {
      return isBrowserExtensionEnforcementActive();
    } catch (_) {
      return false;
    }
  }

  static Future<List<OpenBrowserWindowSnapshot>> _defaultGetOpenWindows() async {
    try {
      return getOpenBrowserWindows()
          .map(
            (w) => OpenBrowserWindowSnapshot(
              family: w.family,
              title: w.title,
              pid: w.pid,
              isPrivate: w.isPrivate,
              isForeground: w.isForeground,
            ),
          )
          .toList();
    } catch (_) {
      return const [];
    }
  }

  static Future<Map<String, DateTime>> _defaultGetExtensionReports() async {
    final now = DateTime.now();
    final merged = <String, DateTime>{};
    WebBlockServer.connectedBrowserTimestamps().forEach((k, v) {
      final fam = normalizeSupportedBrowserFamily(k);
      if (fam != null) {
        final prev = merged[fam];
        if (prev == null || v.isAfter(prev)) merged[fam] = v;
      }
    });
    try {
      for (final r in getExtensionReports()) {
        final fam = normalizeSupportedBrowserFamily(r.browser);
        if (fam == null) continue;
        final reportedAt = now.subtract(Duration(seconds: r.ageSeconds.toInt()));
        final prev = merged[fam];
        if (prev == null || reportedAt.isAfter(prev)) {
          merged[fam] = reportedAt;
        }
      }
    } catch (_) {}
    return merged;
  }

  static Future<Map<String, bool>> _defaultGetIncognitoAccess() async {
    final out = <String, bool>{};
    WebBlockServer.incognitoAllowedByBrowser().forEach((k, v) {
      final fam = normalizeSupportedBrowserFamily(k);
      if (fam != null) out[fam] = v;
    });
    try {
      final dto = getIncognitoAccess();
      for (final b in dto.reportedBrowsers) {
        final fam = normalizeSupportedBrowserFamily(b);
        if (fam != null) {
          out[fam] = !dto.deniedBrowsers.any(
            (d) => normalizeSupportedBrowserFamily(d) == fam,
          );
        }
      }
    } catch (_) {}
    return out;
  }

  static Future<bool> _defaultCloseBrowser(
    String family, {
    required bool privateOnly,
  }) async {
    try {
      return closeBrowserWithoutExtension(family: family, privateOnly: privateOnly);
    } catch (_) {
      return false;
    }
  }

  static Future<bool> _defaultCloseBrowserWithReason(
    String family,
    String reason,
  ) async {
    try {
      return closeBrowserWithoutExtension(
        family: family,
        privateOnly: false,
        reason: reason,
      );
    } catch (_) {
      return false;
    }
  }

  static Future<bool> _defaultHasPendingBreathForTitle(String title) async {
    try {
      return browserTitleHasPendingBreath(title: title);
    } catch (_) {
      return false;
    }
  }

  static Future<void> _defaultSendNotification({
    required String title,
    required String body,
    required String urgency,
    String? tag,
    String? actionLabel,
    Future<void> Function()? onAction,
  }) {
    return NotificationService().sendNotification(
      title: title,
      body: body,
      urgency: urgency,
      expireTimeMs: 12000,
      bypassFocusSilence: true,
      tag: tag,
      actionLabel: actionLabel,
      onAction: onAction,
    );
  }

  Future<void> checkAndEnforce() async {
    if (_isAndroidFn() || _checking) return;
    _checking = true;
    try {
      if (!_shouldApplyPoliciesFn()) {
        _browserOpenedAt.clear();
        _lastClosedForMissingExtAt.clear();
        return;
      }
      final active = await _isEnforcementActiveFn();

      final now = _nowFn();
      final windows = await _getOpenWindowsFn();
      final openFamilies = <String>{};
      final privateFamilies = <String>{};
      final foregroundWindowByFamily = <String, OpenBrowserWindowSnapshot>{};

      for (final w in windows) {
        final fam = normalizeSupportedBrowserFamily(w.family);
        if (fam == null) continue;
        openFamilies.add(fam);
        if (w.isPrivate || isPrivateBrowserWindowTitle(w.title)) {
          privateFamilies.add(fam);
        }
        if (w.isForeground) {
          foregroundWindowByFamily[fam] = w;
        }
      }

      _browserOpenedAt.removeWhere((fam, _) => !openFamilies.contains(fam));
      for (final fam in openFamilies) {
        final existing = _browserOpenedAt[fam];
        if (existing != null) {
          if (existing.isAfter(now)) {
            // Clock stepped backwards: reset to now so grace is never infinite.
            _browserOpenedAt[fam] = now;
          }
          continue;
        }
        final lastClosed = _lastClosedForMissingExtAt[fam];
        final inReopenCooldown = lastClosed != null &&
            !now.isBefore(lastClosed) &&
            now.difference(lastClosed) <= kReopenWithoutExtensionCooldown;
        if (inReopenCooldown) {
          _browserOpenedAt[fam] = now.subtract(
            kExtensionReportGracePeriod + const Duration(milliseconds: 1),
          );
        } else {
          _lastClosedForMissingExtAt.remove(fam);
          _browserOpenedAt[fam] = now;
        }
      }
      if (openFamilies.isEmpty) return;

      final reports = await _getExtensionReportsFn();
      final incognitoMap = active
          ? await _getIncognitoAccessFn()
          : const <String, bool>{};
      final installAt = _lastInstallAtFn();
      final guideOpen = _isGuideOpenFn();
      final guideOpenedAt = _guideOpenedAtFn();

      for (final fam in openFamilies) {
        final lastReportAt = reports[fam];
        final fgWindow = foregroundWindowByFamily[fam];
        final openedAt = _browserOpenedAt[fam];

        var closeForPendingBreath = false;
        if (fgWindow != null &&
            !isWithinInstallerGracePeriod(now: now, lastInstallAt: installAt) &&
            !isWithinGuideOpenGracePeriod(
              now: now,
              isGuideOpen: guideOpen,
              guideOpenedAt: guideOpenedAt,
            ) &&
            !hasFreshExtensionReport(now: now, lastReportAt: lastReportAt) &&
            !isWithinBrowserOpenGracePeriod(now: now, browserOpenedAt: openedAt)) {
          final hasPendingBreath = await _hasPendingBreathForTitleFn(fgWindow.title);
          closeForPendingBreath = shouldCloseBrowserForPendingBreath(
            browserFamily: fam,
            now: now,
            lastReportAt: lastReportAt,
            browserOpenedAt: openedAt,
            lastInstallAt: installAt,
            isForegroundWindow: true,
            hasPendingBreathSite: hasPendingBreath,
            isGuideOpen: guideOpen,
            guideOpenedAt: guideOpenedAt,
          );
        }

        final hasPrivate = privateFamilies.contains(fam);
        final incognitoAllowed = incognitoMap[fam];

        final closeWholeBrowser = !closeForPendingBreath &&
            active &&
            shouldCloseBrowserWithoutExtension(
              antiCheatActive: true,
              browserFamily: fam,
              now: now,
              lastReportAt: lastReportAt,
              browserOpenedAt: openedAt,
              isPrivateWindow: false,
              incognitoAllowed: incognitoAllowed,
              lastInstallAt: installAt,
              isGuideOpen: guideOpen,
              guideOpenedAt: guideOpenedAt,
            );

        final closePrivateOnly = !closeForPendingBreath &&
            !closeWholeBrowser &&
            active &&
            hasPrivate &&
            shouldCloseBrowserWithoutExtension(
              antiCheatActive: true,
              browserFamily: fam,
              now: now,
              lastReportAt: lastReportAt,
              browserOpenedAt: openedAt,
              isPrivateWindow: true,
              incognitoAllowed: incognitoAllowed,
              lastInstallAt: installAt,
              isGuideOpen: guideOpen,
              guideOpenedAt: guideOpenedAt,
            );

        if (!closeForPendingBreath && !closeWholeBrowser && !closePrivateOnly) {
          continue;
        }

        final closed = closeForPendingBreath
            ? await _closeBrowserWithReasonFn(fam, kPendingBreathCloseReason)
            : await _closeBrowserFn(
                fam,
                privateOnly: closePrivateOnly,
              );
        if (!closed) continue;

        if (closeForPendingBreath || closeWholeBrowser) {
          // Reopening within 60 s after a missing-extension close must not grant a new 20 s grace.
          _browserOpenedAt.remove(fam);
          _lastClosedForMissingExtAt[fam] = now;
        }

        final lastNotif = _lastNotifiedAt[fam];
        final shouldNotify = lastNotif == null ||
            now.difference(lastNotif) >= kExtensionMissingNotifyCooldown ||
            lastNotif.isAfter(now);
        if (shouldNotify) {
          _lastNotifiedAt[fam] = now;
          if (closeForPendingBreath) {
            await _sendNotificationFn(
              title: tr.extensaoAusenteNotifTitulo,
              body: tr.respiroSemExtensaoNotifCorpo,
              urgency: 'critical',
              tag: 'breath-noext:$fam',
            );
          } else {
            final displayName = browserFamilyDisplayName(fam);
            await _sendNotificationFn(
              title: tr.extensaoAusenteNotifTitulo,
              body: tr.extensaoAusenteNotifCorpo(displayName),
              urgency: 'critical',
              tag: 'ext-missing:$fam',
              actionLabel: tr.extensaoAusenteNotifBotao,
              onAction: () => _onReinstallPressedFn(fam),
            );
          }
        }
      }
    } finally {
      _checking = false;
    }
  }
}
