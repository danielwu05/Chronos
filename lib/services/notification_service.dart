import 'dart:async';

import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/locked_time_format.dart' as locked_time;
import 'package:chronos_app/src/rust/api/simple.dart';

class NotificationService {
  static final NotificationService _instance = NotificationService._internal();
  factory NotificationService() => _instance;
  NotificationService._internal();

  DateTime Function() _now = DateTime.now;

  void setNowForTest(DateTime Function()? fn) {
    _now = fn ?? DateTime.now;
  }

  // Preferências globais de notificação (Configuráveis pela nova aba de Configurações Gerais)
  bool notifyOnAppMonitored = true;
  bool notifyPeriodic = true;
  bool notifyRemaining = true;

  /// When true (e.g. during Pomodoro focus on Windows or when focus DND is active),
  /// Chronos silences its own non-critical notifications.
  bool focusSilencingActive = false;

  int _lastQuotaReminderSeq = 0;

  // Track notifications already sent per session to prevent spamming:
  // sessionKey -> Set of threshold keys notified
  final Map<String, Set<String>> _notifiedThresholds = {};
  // sessionKey -> last periodic interval bucket notified
  final Map<String, int> _lastPeriodicBucket = {};
  // sessionKey -> last seen elapsed seconds (to detect daily usage reset)
  final Map<String, int> _lastElapsedSec = {};
  // sessionKey:appName -> rastreador de notificação de abertura do app
  final Set<String> _monitoredNotifiedApps = {};
  // title\0body -> last sent timestamp (prevents duplicate UI + background alerts)
  final Map<String, DateTime> _recentSentAt = {};
  // entityId -> (dayStartUtc, set of remMins) for minutes-based quota notifications
  final Map<String, ({int dayStartUtc, Set<int> remMins})> _minutesNotifiedToday = {};

  int _currentLockedDayStartUtc() =>
      locked_time.lockedDayStartUtc(_now().millisecondsSinceEpoch ~/ 1000);

  void _recordMinutesNotified(String entityId, int remMins) {
    final day = _currentLockedDayStartUtc();
    final entry = _minutesNotifiedToday[entityId];
    if (entry == null || entry.dayStartUtc != day) {
      _minutesNotifiedToday[entityId] = (dayStartUtc: day, remMins: {remMins});
    } else {
      entry.remMins.add(remMins);
    }
  }

  bool _wasMinutesNotifiedToday(String entityId, int remMins) {
    final day = _currentLockedDayStartUtc();
    final entry = _minutesNotifiedToday[entityId];
    return entry != null && entry.dayStartUtc == day && entry.remMins.contains(remMins);
  }

  /// Whether the desktop's "Do not disturb" mode is on (notifications are then hidden).
  static Future<bool> isDoNotDisturbOn() => PlatformServices.current.isDoNotDisturbOn();

  /// Sends a notification via the active platform backend.
  Future<void> sendNotification({
    required String title,
    required String body,
    String urgency = 'normal', // low, normal, critical
    int expireTimeMs = 5000,
    bool bypassFocusSilence = false,
    String? tag,
    String? actionLabel,
    FutureOr<void> Function()? onAction,
  }) async {
    if (focusSilencingActive && !bypassFocusSilence) {
      return;
    }
    final now = _now();
    _recentSentAt['$title\u0000$body'] = now;
    if (tag != null && tag.isNotEmpty) {
      _recentSentAt['tag:$tag'] = now;
    }
    await PlatformServices.current.sendNotification(
      title: title,
      body: body,
      urgency: urgency,
      expireTimeMs: expireTimeMs,
      appName: tr.chronosFocus,
      tag: tag,
      actionLabel: actionLabel,
      onAction: onAction,
    );
  }

  /// Sends a notification only if an identical `(title, body)` alert was not sent
  /// within [dedupeWindow]. Used by background Android enforcement so Pomodoro and
  /// Anti-Burla alerts do not duplicate active UI card notifications.
  Future<void> sendNotificationIfNotRecent({
    required String title,
    required String body,
    String urgency = 'normal',
    int expireTimeMs = 5000,
    Duration dedupeWindow = const Duration(seconds: 3),
    bool bypassFocusSilence = false,
    String? tag,
  }) async {
    final key = '$title\u0000$body';
    final now = _now();
    final last = _recentSentAt[key];
    if (last != null && now.difference(last) < dedupeWindow) {
      return;
    }
    if (tag != null && tag.isNotEmpty) {
      final lastTag = _recentSentAt['tag:$tag'];
      if (lastTag != null && now.difference(lastTag) < dedupeWindow) {
        return;
      }
    }
    await sendNotification(
      title: title,
      body: body,
      urgency: urgency,
      expireTimeMs: expireTimeMs,
      bypassFocusSilence: bypassFocusSilence,
      tag: tag,
    );
  }

  /// Sends a critical Anti-Burla alert deduplicated over [dedupeWindow].
  Future<void> notifyAntiCheatAlert({
    required String title,
    required String body,
    Duration dedupeWindow = const Duration(seconds: 5),
  }) {
    return sendNotificationIfNotRecent(
      title: title,
      body: body,
      urgency: 'critical',
      expireTimeMs: 0,
      dedupeWindow: dedupeWindow,
      bypassFocusSilence: true,
      tag: 'anticheat',
    );
  }

  /// Seeds the cursor so pre-existing quota reminder events from earlier runs are skipped.
  void seedQuotaReminderCursor(List<QuotaReminderEventDto> existingEvents) {
    for (final ev in existingEvents) {
      final seq = ev.seq.toInt();
      if (seq > _lastQuotaReminderSeq) {
        _lastQuotaReminderSeq = seq;
      }
    }
  }

  /// Dispatches newly recorded configurable quota reminder events via [NotificationService].
  Future<void> dispatchQuotaReminderEvents(List<QuotaReminderEventDto> events) async {
    final pending = <QuotaReminderEventDto>[];
    for (final ev in events) {
      final seq = ev.seq.toInt();
      if (seq <= _lastQuotaReminderSeq) continue;
      _lastQuotaReminderSeq = seq;
      if (ev.remainingSeconds <= 0) continue;
      if (_notifiedThresholds[ev.entityId]?.contains('depleted') ?? false) continue;
      pending.add(ev);
    }
    // If minutes and percent thresholds arrive together, minutes takes precedence.
    pending.sort((a, b) {
      if (a.kind == b.kind) return a.seq.compareTo(b.seq);
      if (a.kind == 'minutes') return -1;
      if (b.kind == 'minutes') return 1;
      return a.seq.compareTo(b.seq);
    });
    for (final ev in pending) {
      final urgency = switch (ev.level) {
        'danger' => 'critical',
        'warning' => 'normal',
        _ => 'low',
      };
      final remMins = (ev.remainingSeconds.toInt() / 60).ceil().clamp(0, 1440);
      if (ev.kind == 'percent' && _wasMinutesNotifiedToday(ev.entityId, remMins)) {
        continue;
      }
      if (ev.kind == 'minutes') {
        _recordMinutesNotified(ev.entityId, remMins);
      }
      final body = ev.kind == 'percent'
          ? tr.lembreteCotaPctCorpo(ev.value.toInt(), remMins)
          : tr.lembreteCotaMinCorpo(remMins);
      await sendNotificationIfNotRecent(
        title: tr.lembreteCotaNotifTitulo(ev.displayName),
        body: body,
        urgency: urgency,
        dedupeWindow: const Duration(seconds: 15),
        tag: 'quota:${ev.entityId}',
      );
    }
  }

  /// Notifica que um aplicativo monitorado acabou de entrar em execução
  void notifyAppStartedMonitoring({
    required String appName,
    required String sessionName,
    String? sessionId,
  }) {
    if (!notifyOnAppMonitored || appName.trim().isEmpty) return;
    final key = '$sessionName:$appName';
    if (_monitoredNotifiedApps.contains(key)) return;
    _monitoredNotifiedApps.add(key);

    final ruleKey = (sessionId != null && sessionId.isNotEmpty) ? sessionId : sessionName;
    sendNotification(
      title: tr.chronosMonitoramentoAtivo,
      body: tr.oAplicativoP0EstaSendoMonitorado(appName, sessionName),
      urgency: 'low',
      tag: 'monitor:$ruleKey',
    );
  }

  void clearMonitoredApp(String sessionName, String appName) {
    _monitoredNotifiedApps.remove('$sessionName:$appName');
  }

  /// Extracts the matched site, app, or media name from an internal
  /// `detected_activity_label` when `detected_target_name` is not provided.
  static String extractMonitoredTargetName(String rawLabel) {
    final trimmed = rawLabel.trim();
    if (trimmed.isEmpty) return '';
    final lower = trimmed.toLowerCase();
    if (lower == 'nenhuma atividade detectada' ||
        lower == 'no activity detected') {
      return '';
    }

    const quotedSuffixMarkers = [
      " visível na tela via '",
      " ativa via web/palavra '",
      " ativo via '",
    ];
    for (final marker in quotedSuffixMarkers) {
      final idx = trimmed.lastIndexOf(marker);
      if (idx != -1) {
        var target = trimmed.substring(idx + marker.length);
        if (target.endsWith("'") && target.length > 1) {
          target = target.substring(0, target.length - 1);
        }
        return target.trim();
      }
    }

    const mediaMarker = ' em reprodução: ';
    final mediaIdx = trimmed.lastIndexOf(mediaMarker);
    if (mediaIdx != -1) {
      return trimmed.substring(mediaIdx + mediaMarker.length).trim();
    }

    const bgMediaPrefix = 'Tocando em 2º plano: ';
    if (trimmed.startsWith(bgMediaPrefix)) {
      return trimmed.substring(bgMediaPrefix.length).trim();
    }

    if (trimmed.startsWith("App '")) {
      const appSuffixes = [
        "' em foco",
        "' no navegador",
        "' com janela aberta",
        "' em 2º plano",
      ];
      for (final suffix in appSuffixes) {
        if (trimmed.endsWith(suffix) &&
            trimmed.length > "App '".length + suffix.length) {
          return trimmed
              .substring("App '".length, trimmed.length - suffix.length)
              .trim();
        }
      }
    }

    if (trimmed.startsWith("Jogo '")) {
      const gameSuffixes = [
        "' em foco",
        "' com janela aberta",
      ];
      for (final suffix in gameSuffixes) {
        if (trimmed.endsWith(suffix) &&
            trimmed.length > "Jogo '".length + suffix.length) {
          return trimmed
              .substring("Jogo '".length, trimmed.length - suffix.length)
              .trim();
        }
      }
      const appIdMarker = "' em execução (AppID ";
      final appIdIdx = trimmed.lastIndexOf(appIdMarker);
      if (appIdIdx > "Jogo '".length && trimmed.endsWith(')')) {
        return trimmed.substring("Jogo '".length, appIdIdx).trim();
      }
    }

    return trimmed;
  }

  /// Processes active sessions and fires notifications if criteria are met.
  void checkSession(Map<String, dynamic> sessionData) {
    final sessionId = sessionData['entity_id']?.toString() ??
        sessionData['id']?.toString() ??
        sessionData['name']?.toString() ??
        'default';
    final name = sessionData['display_name']?.toString() ??
        sessionData['name']?.toString() ??
        tr.sessao;
    final remainingSec = (sessionData['remaining_seconds'] as num?)?.toInt() ??
        (sessionData['remainingSec'] as num?)?.toInt() ??
        0;
    final elapsedSec = (sessionData['consumed_seconds'] as num?)?.toInt() ??
        (sessionData['elapsedSec'] as num?)?.toInt() ??
        0;
    final limitSec = (sessionData['daily_quota_seconds'] as num?)?.toInt() ??
        (sessionData['limitSec'] as num?)?.toInt() ??
        0;
    final notifyMode = sessionData['notify_mode']?.toString() ??
        sessionData['notifyMode']?.toString() ??
        'both';

    // 0. Notifica abertura do app monitorado se configurado
    final rawExplicitTarget = sessionData['detected_target_name'];
    final explicitTarget = rawExplicitTarget?.toString().trim() ?? '';
    final rawDetectedLabel =
        sessionData['detected_activity_label']?.toString().trim() ?? '';
    final detectedApp = rawExplicitTarget != null
        ? explicitTarget
        : extractMonitoredTargetName(rawDetectedLabel);
    final isActiveNow = sessionData['is_active_now'] == true ||
        sessionData['is_active'] == true ||
        (sessionData['is_active_now'] == null && elapsedSec > 0);
    if (isActiveNow && detectedApp.isNotEmpty && notifyOnAppMonitored) {
      notifyAppStartedMonitoring(
        appName: detectedApp,
        sessionName: name,
        sessionId: sessionId,
      );
    } else if (!isActiveNow && detectedApp.isNotEmpty) {
      clearMonitoredApp(name, detectedApp);
    }

    if (notifyMode == 'none') return;

    // Se o consumo foi zerado (reset diário), limpa o histórico de alertas da sessão
    final prevElapsed = _lastElapsedSec[sessionId] ?? 0;
    if (elapsedSec < prevElapsed) {
      resetSession(sessionId);
    }
    _lastElapsedSec[sessionId] = elapsedSec;

    final remainingThresholds = (sessionData['notify_remaining_mins'] as List? ??
                sessionData['notifyRemainingMins'] as List?)
            ?.map((e) => (e as num).toInt())
            .toList() ??
        [15, 5, 1];

    final periodicIntervalMins = ((sessionData['notify_interval_mins'] as num?)?.toInt() ??
            (sessionData['notifyIntervalMins'] as num?)?.toInt() ??
            15)
        .clamp(1, 1440);

    _notifiedThresholds.putIfAbsent(sessionId, () => <String>{});
    final sentKeys = _notifiedThresholds[sessionId]!;

    // 1. Notificações por Tempo Restante
    if (notifyRemaining && (notifyMode == 'remaining' || notifyMode == 'both')) {
      if (!sentKeys.contains('depleted')) {
        final remainingMins = (remainingSec / 60).ceil();
        int? lowestThreshold;
        for (final threshold in remainingThresholds) {
          if (limitSec > 0 && threshold * 60 >= limitSec) {
            continue;
          }
          final key = 'rem_$threshold';
          if (remainingMins <= threshold && remainingSec > 0 && !sentKeys.contains(key)) {
            sentKeys.add(key);
            if (lowestThreshold == null || threshold < lowestThreshold) {
              lowestThreshold = threshold;
            }
          }
        }
        if (lowestThreshold != null) {
          _recordMinutesNotified(sessionId, remainingMins);
          final urgency = lowestThreshold <= 1 ? 'critical' : 'normal';
          sendNotificationIfNotRecent(
            title: tr.chronosTempoDeTelaRestante,
            body: tr.p0RestamApenasP1MinutoP2(name, remainingMins),
            urgency: urgency,
            dedupeWindow: const Duration(seconds: 15),
            tag: 'quota:$sessionId',
          );
        }
      }

      if (remainingSec <= 0 && limitSec > 0 && !sentKeys.contains('depleted')) {
        sentKeys.add('depleted');
        sendNotification(
          title: tr.chronosTempoDeTelaEsgotado,
          body: tr.p0OTempoDeTelaDiario(name),
          urgency: 'critical',
        );
      }
    }

    // 2. Notificações Periódicas (a cada N minutos de uso ativo)
    if (notifyPeriodic && (notifyMode == 'periodic' || notifyMode == 'both')) {
      final intervalSeconds = periodicIntervalMins * 60;
      if (elapsedSec > 0 && intervalSeconds > 0) {
        final currentBucket = elapsedSec ~/ intervalSeconds;
        final prevBucket = _lastPeriodicBucket[sessionId];

        if (prevBucket == null) {
          // Primeira leitura da sessão: se acabou de atingir o múltiplo exato (margem de 2s), notifica
          _lastPeriodicBucket[sessionId] = currentBucket;
          if (currentBucket >= 1 && (elapsedSec % intervalSeconds) <= 2) {
            final elapsedMins = currentBucket * periodicIntervalMins;
            final remMins = (remainingSec / 60).ceil();
            sendNotification(
              title: tr.chronosAlertaPeriodicoP0Min(periodicIntervalMins),
              body: tr.p0P1MinUtilizadosHojeRestam(name, elapsedMins, remMins),
              urgency: 'normal',
            );
          }
        } else if (currentBucket > prevBucket && currentBucket >= 1) {
          _lastPeriodicBucket[sessionId] = currentBucket;
          final elapsedMins = currentBucket * periodicIntervalMins;
          final remMins = (remainingSec / 60).ceil();
          sendNotification(
            title: tr.chronosAlertaPeriodicoP0Min(periodicIntervalMins),
            body: tr.p0P1MinUtilizadosHojeRestam(name, elapsedMins, remMins),
            urgency: 'normal',
          );
        }
      }
    }
  }

  /// Resets tracking for a session (e.g. daily reset or session deletion)
  void resetSession(String sessionId) {
    _notifiedThresholds.remove(sessionId);
    _lastPeriodicBucket.remove(sessionId);
    _lastElapsedSec.remove(sessionId);
    _minutesNotifiedToday.remove(sessionId);
  }

  void resetAll() {
    _notifiedThresholds.clear();
    _lastPeriodicBucket.clear();
    _lastElapsedSec.clear();
    _monitoredNotifiedApps.clear();
    _recentSentAt.clear();
    _minutesNotifiedToday.clear();
    _lastQuotaReminderSeq = 0;
    focusSilencingActive = false;
  }
}
