import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/self_guard.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';

import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/cupertino.dart';
import 'package:flutter/material.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../platform/android_platform_services.dart';
import 'chronos_dropdown.dart';
import 'chronos_wheel_picker.dart';
import 'quota_reminder_editor.dart';
import 'rule_icons.dart';
import 'rules_view.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';
import '../services/whitelist_service.dart';
import '../theme/chronos_icons.dart';

import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:chronos_app/src/rust/api/holidays.dart';

import '../theme/breakpoints.dart';
import '../theme/theme_context.dart';

class BlockConfigResult {
  final String entityId;
  final String displayName;
  final int dailyQuotaSeconds;
  final String mode;
  final String targetType; // 'GROUP'
  final String pattern; // JSON string {"apps": [...], "sites": [...]}
  final bool isCompletelyBlocked;
  final int? weekendQuotaSeconds;

  /// Holiday quota (holiday > weekend > weekday); null = use the normal/weekend quota.
  final int? holidayQuotaSeconds;
  final String? scheduleJson;

  /// Optional "why" typed by the user; null = leave unchanged.
  final String? reason;

  /// Optional icon name chosen by the user (e.g. 'sports_esports'); null = default icon.
  final String? icon;

  /// Breath countdown in seconds before opening (0, 5, 10, 20, 30).
  final int breathSeconds;

  /// Optional per-rule quota reminder override; null = leave unchanged.
  final RuleQuotaReminderConfigDto? quotaReminderConfig;

  BlockConfigResult({
    required this.entityId,
    required this.displayName,
    required this.dailyQuotaSeconds,
    required this.mode,
    required this.targetType,
    required this.pattern,
    required this.isCompletelyBlocked,
    this.weekendQuotaSeconds,
    this.holidayQuotaSeconds,
    this.scheduleJson,
    this.reason,
    this.icon,
    this.breathSeconds = 0,
    this.quotaReminderConfig,
  });
}

enum BlockDialogMode { full, timeOnly, appsOnly }

class AddBlockDialog extends StatefulWidget {
  final String defaultMode;
  final RuleItemDto? initialRule;
  final bool isWhitelist;
  final WhitelistGroupDto? initialWhitelistGroup;
  final BlockDialogMode dialogMode;
  final Future<List<InstalledAppDto>> Function()? installedAppsLoader;
  @visibleForTesting
  final bool? isAndroidOverride;
  @visibleForTesting
  final AndroidPlatformServices? androidPlatformOverride;

  const AddBlockDialog({
    super.key,
    this.defaultMode = 'SELF_CONTROL',
    this.initialRule,
    this.isWhitelist = false,
    this.initialWhitelistGroup,
    this.dialogMode = BlockDialogMode.full,
    this.installedAppsLoader,
    this.isAndroidOverride,
    this.androidPlatformOverride,
  });

  static Future<BlockConfigResult?> show(
    BuildContext context, {
    String defaultMode = 'SELF_CONTROL',
    RuleItemDto? initialRule,
    bool isWhitelist = false,
    WhitelistGroupDto? initialWhitelistGroup,
    BlockDialogMode dialogMode = BlockDialogMode.full,
    Future<List<InstalledAppDto>> Function()? installedAppsLoader,
    @visibleForTesting bool? isAndroidOverride,
    @visibleForTesting AndroidPlatformServices? androidPlatformOverride,
  }) {
    return showDialog<BlockConfigResult>(
      context: context,
      barrierDismissible: true,
      builder: (ctx) => AddBlockDialog(
        defaultMode: defaultMode,
        initialRule: initialRule,
        isWhitelist: isWhitelist,
        initialWhitelistGroup: initialWhitelistGroup,
        dialogMode: dialogMode,
        installedAppsLoader: installedAppsLoader,
        isAndroidOverride: isAndroidOverride,
        androidPlatformOverride: androidPlatformOverride,
      ),
    );
  }

  /// Active ISO days (1 = Mon .. 7 = Sun) parsed from `scheduleJson`; empty/missing = all 7 days.
  static Set<int> activeDaysFromScheduleJson(String? scheduleJson) {
    final raw = scheduleJson?.trim() ?? '';
    if (raw.isNotEmpty) {
      try {
        final decoded = jsonDecode(raw);
        if (decoded is Map && decoded['days'] is List) {
          final days = <int>{};
          for (final d in decoded['days'] as List) {
            if (d is num) {
              final v = d.toInt();
              if (v >= 1 && v <= 7) days.add(v);
            }
          }
          if (days.isNotEmpty) return days;
        }
      } catch (_) {}
    }
    return {1, 2, 3, 4, 5, 6, 7};
  }

  static const Set<String> _kPwaWmPrefixes = {
    'chrome-',
    'chromium-',
    'brave-',
    'msedge-',
    'vivaldi-',
    'opera-',
    'helium-',
  };

  static const Set<String> _kBrowserAppExecs = {
    'chromium',
    'chromium-browser',
    'google-chrome',
    'google-chrome-stable',
    'google-chrome-beta',
    'google-chrome-unstable',
    'brave',
    'brave-browser',
    'microsoft-edge',
    'microsoft-edge-stable',
    'opera',
    'vivaldi',
    'vivaldi-stable',
    'helium',
    'com.google.chrome',
    'org.chromium.chromium',
    'com.brave.browser',
    'com.microsoft.edge',
  };

  static String? _normalizeHost(String raw) {
    var h = raw.trim().toLowerCase();
    while (h.startsWith('www.')) {
      h = h.substring(4);
    }
    while (h.endsWith('.')) {
      h = h.substring(0, h.length - 1);
    }
    if (h.isEmpty ||
        !h.contains('.') ||
        h.contains(RegExp(r'[\s/\\?#]')) ||
        h.startsWith('.')) {
      return null;
    }
    return h;
  }

  static String? _extractUrlHost(String url) {
    final lower = url.trim().toLowerCase();
    String? rest;
    if (lower.startsWith('https://')) {
      rest = lower.substring(8);
    } else if (lower.startsWith('http://')) {
      rest = lower.substring(7);
    } else if (lower.startsWith('webapp://')) {
      rest = lower.substring(9);
    }
    if (rest == null) return null;
    final hostPort = rest.split(RegExp(r'[/?#]')).first;
    final host = hostPort.split(':').first;
    return _normalizeHost(host);
  }

  static String? _extractHostFromPwaWmClass(String wmClass) {
    final lower = wmClass.trim().toLowerCase();
    for (final prefix in _kPwaWmPrefixes) {
      if (lower.startsWith(prefix)) {
        final rest = lower.substring(prefix.length);
        final dunder = rest.indexOf('__');
        if (dunder != -1) {
          return _normalizeHost(rest.substring(0, dunder));
        }
        if (rest.endsWith('-default')) {
          return _normalizeHost(rest.substring(0, rest.length - '-default'.length));
        }
        final profileIdx = rest.lastIndexOf('-profile_');
        if (profileIdx != -1) {
          return _normalizeHost(rest.substring(0, profileIdx));
        }
      }
    }
    return null;
  }

  static bool _isPwaWmClass(String wmClass) {
    final lower = wmClass.trim().toLowerCase();
    return (lower.startsWith('crx_') && lower.length > 4) ||
        (lower.startsWith('ffpwa-') && lower.length > 6) ||
        _extractHostFromPwaWmClass(lower) != null;
  }

  static List<String> _splitExecTokens(String cmd) {
    final out = <String>[];
    final cur = StringBuffer();
    String? quote;
    for (var i = 0; i < cmd.length; i++) {
      final c = cmd[i];
      if (quote != null) {
        if (c == '\\' && quote == '"' && i + 1 < cmd.length) {
          cur.write(cmd[++i]);
        } else if (c == quote) {
          quote = null;
        } else {
          cur.write(c);
        }
      } else {
        if (c == '"' || c == "'") {
          quote = c;
        } else if (c.trim().isEmpty) {
          if (cur.isNotEmpty) {
            out.add(cur.toString());
            cur.clear();
          }
        } else {
          cur.write(c);
        }
      }
    }
    if (cur.isNotEmpty) out.add(cur.toString());
    return out;
  }

  static String? _parseWebAppConflictKey(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return null;
    final lower = trimmed.toLowerCase();

    if (lower.startsWith('webapp://')) {
      final rest = lower.substring('webapp://'.length);
      final idx = rest.indexOf('#wmclass=');
      final urlPart = idx == -1 ? rest : rest.substring(0, idx);
      final wmPart = idx == -1 ? null : rest.substring(idx + '#wmclass='.length).trim();
      final host = _extractUrlHost('webapp://$urlPart') ??
          (wmPart != null && wmPart.isNotEmpty ? _extractHostFromPwaWmClass(wmPart) : null);
      if (host != null) return 'webapp:$host';
      if (wmPart != null && wmPart.isNotEmpty) return 'webapp:$wmPart';
      return null;
    }

    if (lower.startsWith('webapp:')) {
      var wm = lower.substring('webapp:'.length);
      if (wm.startsWith('wmclass=')) wm = wm.substring('wmclass='.length);
      wm = wm.trim();
      if (wm.isEmpty) return null;
      final host = _extractHostFromPwaWmClass(wm) ?? _extractUrlHost('webapp://$wm');
      return 'webapp:${host ?? wm}';
    }

    if (lower.startsWith('https://') || lower.startsWith('http://')) {
      final host = _extractUrlHost(lower);
      return host != null ? 'webapp:$host' : null;
    }

    if (!lower.contains(' ') && _isPwaWmClass(lower)) {
      final host = _extractHostFromPwaWmClass(lower);
      return 'webapp:${host ?? lower}';
    }

    if (lower == 'omarchy-launch-webapp' ||
        lower.startsWith('omarchy-webapp-handler-') ||
        lower.contains('omarchy-launch-webapp') ||
        lower.contains('--app=') ||
        lower.contains('--app ') ||
        lower.contains('--app-id=') ||
        lower.contains('--app-id ')) {
      final tokens = _splitExecTokens(trimmed);
      var i = 0;
      while (i < tokens.length) {
        final tok = tokens[i];
        final base = tok.split(RegExp(r'[/\\]')).last.toLowerCase();
        if (base == 'env' || base == 'chronos-launcher-env' || base == 'uwsm-app' || tok == '--') {
          i++;
          continue;
        }
        if (tok.contains('=') && !tok.startsWith('-')) {
          i++;
          continue;
        }
        break;
      }
      final rest = tokens.sublist(i);
      if (rest.isNotEmpty) {
        final firstBase = rest[0].split(RegExp(r'[/\\]')).last.toLowerCase();
        String? classOpt;
        String? appUrl;
        String? appId;
        for (var idx = 1; idx < rest.length; idx++) {
          final arg = rest[idx];
          final al = arg.toLowerCase();
          if (al.startsWith('--app=') && al.length > 6) {
            appUrl = arg.substring(6);
          } else if (al == '--app' && idx + 1 < rest.length) {
            appUrl = rest[++idx];
          } else if (al.startsWith('--app-id=') && al.length > 9) {
            appId = arg.substring(9);
          } else if (al == '--app-id' && idx + 1 < rest.length) {
            appId = rest[++idx];
          } else if (al.startsWith('--class=') && al.length > 8) {
            classOpt = arg.substring(8);
          } else if (al == '--class' && idx + 1 < rest.length) {
            classOpt = rest[++idx];
          }
        }
        if (firstBase == 'omarchy-launch-webapp') {
          for (final a in rest.skip(1)) {
            final al = a.toLowerCase();
            if (al.startsWith('https://') || al.startsWith('http://')) {
              final host = _extractUrlHost(al);
              if (host != null) return 'webapp:$host';
            }
          }
        }
        final isBrowser = _kBrowserAppExecs.contains(firstBase) ||
            (firstBase == 'flatpak' &&
                rest.length >= 3 &&
                rest[1] == 'run' &&
                _kBrowserAppExecs.contains(rest[2].toLowerCase()));
        if (isBrowser || appUrl != null || appId != null) {
          if (appUrl != null) {
            final host = _extractUrlHost(appUrl);
            if (host != null) return 'webapp:$host';
          }
          if (appId != null) {
            if (classOpt != null && classOpt.trim().isNotEmpty) {
              final clsHost = _extractHostFromPwaWmClass(classOpt);
              return 'webapp:${clsHost ?? classOpt.trim().toLowerCase()}';
            }
            return 'webapp:crx_${appId.toLowerCase()}';
          }
        }
      }
    }
    return null;
  }

  /// Normalized app identity matching `rust/src/conflicts.rs` (`webapp:<host>` or binary basename).
  static String normalizeAppConflictKey(String name, String exec) {
    final trimmedExec = exec.trim();
    final raw = trimmedExec.isNotEmpty ? trimmedExec : name.trim();
    final webKey = _parseWebAppConflictKey(raw);
    if (webKey != null) return webKey;

    final lower = raw.toLowerCase();
    if (lower.startsWith('steam://') ||
        lower.startsWith('heroic://') ||
        lower.startsWith('lutris:')) {
      return lower;
    }
    final parts = _splitExecTokens(raw);
    var binPart = '';
    if (parts.length >= 3 && parts[0].toLowerCase() == 'flatpak' && parts[1] == 'run') {
      binPart = parts[2].split('.').last;
    } else if (parts.isNotEmpty) {
      binPart = parts[0];
    }
    final base = binPart.split(RegExp(r'[/\\]')).last.toLowerCase();
    if (base.isNotEmpty) return base;
    return raw.toLowerCase();
  }

  @override
  State<AddBlockDialog> createState() => _AddBlockDialogState();
}

class _AppRuleUsage {
  final String ruleId;
  final String ruleName;
  final Set<int> activeDays;
  final bool isWhitelist;
  const _AppRuleUsage({
    required this.ruleId,
    required this.ruleName,
    required this.activeDays,
    this.isWhitelist = false,
  });
}

class _SavedAppRef {
  final String name;
  final String exec;
  const _SavedAppRef({required this.name, required this.exec});
}

class _AddBlockDialogState extends State<AddBlockDialog> {
  static List<InstalledAppDto>? _globalInstalledAppsCache;
  static final Map<String, Uint8List> _globalAndroidAppIconsCache = {};
  static final Map<String, String> _globalDesktopAppIconPathsCache = {};

  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;
  AndroidPlatformServices get _androidPlatform =>
      widget.androidPlatformOverride ?? AndroidPlatformServices();
  bool get _allowGlobalAppCache =>
      widget.installedAppsLoader == null &&
      widget.isAndroidOverride == null &&
      widget.androidPlatformOverride == null;

  // 0: Composição do Grupo Unificado (Apps & Sites)
  // 1: Tempo de Tela & Salvar (com Relógio Digital, Janela de Horário e Notificações)
  int _step = 0;
  int _groupSubTab = 0; // 0: Apps, 1: Sites

  // Dados do Aplicativo Instalado
  List<InstalledAppDto> _installedApps = [];
  final Map<String, Uint8List> _androidAppIcons = {};
  final Map<String, String> _desktopAppIconPaths = {};
  /// Normalized app identities in a whitelist or in another rule that blocks all 7 days:
  /// hidden from the picker.
  Set<String> _hiddenAppKeys = {};
  /// Normalized app identities in other rules that block only a subset of days.
  Map<String, List<_AppRuleUsage>> _partialAppUsages = {};
  String? _appConflictNotice;
  String? _saveConflictNotice;
  String? _nameError;
  Set<String> _otherRuleNamesLower = const {};
  String? _appsLoadError;
  bool _loadingApps = false;
  final List<_SavedAppRef> _pendingAppEntries = [];

  // Snapshot of initial rule state (used to preserve unchanged pattern/schedule under Anti-Burla
  // and avoid blocking edits to unrelated fields on pre-existing rules).
  Set<String> _initialRuleAppKeys = {};
  List<String> _initialSiteItems = [];
  List<String> _initialKeywordItems = [];
  Set<int> _initialRuleDays = {1, 2, 3, 4, 5, 6, 7};
  String _initialScheduleSignature = '';

  // Dados do Bloqueio Escolhido
  String _selectedId = '';
  String _selectedName = '';
  String _selectedPattern = '';
  String _targetType = 'GROUP';
  String? _selectedIcon;

  // Configuração de Sessão Unificada
  final TextEditingController _groupNameController = TextEditingController(
    text: '',
  );
  final TextEditingController _groupSearchController = TextEditingController();
  late final TextEditingController _reasonController =
      TextEditingController(text: widget.initialRule?.reason ?? '');
  final Set<String> _selectedAppKeys = {};
  final Map<String, InstalledAppDto> _selectedAppObjects = {};
  final Set<String> _lockedAppIdentities = {};
  List<InstalledAppDto> _filteredGroupApps = [];
  // Category tags are data (Portuguese names from the Rust engine); only the chip label
  // is translated (_tagLabel).
  String _selectedTagFilter = 'Todas';
  Map<String, List<String>> _customAppTags = {}; // exec -> [tags]

  // Configuração de Sites e Palavras
  final TextEditingController _siteInputController = TextEditingController();
  final List<String> _siteGroupItems = [];
  final Set<String> _lockedSiteItems = {};
  final List<String> _keywordGroupItems = [];
  String? _duplicateSiteNotice;

  // Tipos de vídeo do YouTube isentos (só na Lista Branca): tipo -> teto diário em minutos (null = sem teto)
  final Map<String, int?> _ytTypes = {};

  // Tempo de Tela Diário e Final de Semana (Padrão 1:00 = 60 minutos)
  int _quotaMinutes = 60;
  bool _isCompletelyBlocked = false;
  bool _customWeekendQuota = false;
  int _weekendQuotaMinutes = 180;
  bool _customHolidayQuota = false;
  int _holidayQuotaMinutes = 240;

  // Seleção de Dias e Presets
  String _daysPreset = 'ALL'; // 'ALL', 'WEEKDAYS', 'WEEKENDS', 'CUSTOM'
  final Set<int> _selectedDays = {1, 2, 3, 4, 5, 6, 7}; // 1 = Seg, 7 = Dom

  // Janela de Horário (Time Window)
  bool _timeWindowEnabled = false;
  TimeOfDay _timeWindowStart = const TimeOfDay(hour: 8, minute: 0);

  /// SCHED-EDGE: janela ligada com início = fim é recusada (o motor trata como desligada).
  bool get _timeWindowInvalid =>
      _timeWindowEnabled &&
      _timeWindowStart.hour == _timeWindowEnd.hour &&
      _timeWindowStart.minute == _timeWindowEnd.minute;
  TimeOfDay _timeWindowEnd = const TimeOfDay(hour: 18, minute: 0);
  String _timeWindowMode = 'BLOCK_INSIDE'; // 'BLOCK_INSIDE' ou 'ALLOW_INSIDE'

  // Configuração de Notificações
  bool _notifyEnabled = true;
  bool _notifyRemaining = true;
  bool _notifyPeriodic = true;
  String _notifyMode = 'both'; // 'remaining', 'periodic', 'both', 'none'
  int _notifyIntervalMins = 15; // Intervalo periódico padrão
  final Set<int> _notifyRemainingThresholds = {15, 5, 1};

  // Respiro antes de abrir (0, 5, 10, 20, 30s) e lembretes de cota por regra
  int _breathSeconds = 0;
  int _initialBreathSeconds = 0;
  bool _antiCheatActive = false;
  bool _reminderUseGlobal = true;
  QuotaReminderConfigDto _reminderConfig = QuotaReminderConfigDto(
    enabled: true,
    percentThresholds: Int64List.fromList([50, 80, 95]),
    remainingMinutesEnabled: true,
    remainingMinutes: Int64List.fromList([5]),
  );

  static String _normalizeSiteToken(String raw) {
    var val = raw.trim().toLowerCase();
    if (val.isEmpty) return '';
    val = val
        .replaceAll('https://', '')
        .replaceAll('http://', '')
        .replaceAll('www.', '')
        .replaceAll(RegExp(r'/+$'), '');
    return val.trim();
  }

  static String _canonicalAppIdentity(String name, String exec) {
    final normExec = exec.trim().toLowerCase();
    final normName = name.trim().toLowerCase();
    return '${normName.isEmpty ? normExec : normName}___$normExec';
  }

  void _hydrateGroupItemsFromRaw(
    String raw, {
    required String fallbackTargetType,
    required bool lockExisting,
  }) {
    void addSite(String candidate) {
      final norm = _normalizeSiteToken(candidate);
      if (norm.isEmpty) return;
      if (!_siteGroupItems.contains(norm)) {
        _siteGroupItems.add(norm);
      }
      if (lockExisting) {
        _lockedSiteItems.add(norm);
      }
    }

    void addApp(String rawName, String rawExec) {
      final exec = rawExec.trim();
      final name = rawName.trim().isEmpty ? exec : rawName.trim();
      if (exec.isEmpty && name.isEmpty) return;
      final resolvedExec = exec.isEmpty ? name : exec;
      final identity = _canonicalAppIdentity(name, resolvedExec);
      final alreadyPending = _pendingAppEntries.any(
        (e) => _canonicalAppIdentity(e.name, e.exec) == identity,
      );
      if (!alreadyPending) {
        _pendingAppEntries.add(_SavedAppRef(name: name, exec: resolvedExec));
      }
      if (lockExisting) {
        _lockedAppIdentities.add(identity);
      }
    }

    final trimmed = raw.trim();
    if (trimmed.startsWith('{')) {
      try {
        final decoded = jsonDecode(trimmed);
        if (decoded is Map) {
          if (decoded['sites'] is List) {
            for (final s in decoded['sites']) {
              if (s is String) addSite(s);
            }
          }
          if (decoded['keywords'] is List) {
            for (final k in decoded['keywords']) {
              if (k is String) {
                final kw = k.trim();
                if (kw.isNotEmpty && !_keywordGroupItems.contains(kw)) {
                  _keywordGroupItems.add(kw);
                }
              }
            }
          }
          if (decoded['apps'] is List) {
            for (final a in decoded['apps']) {
              if (a is String && a.trim().isNotEmpty) {
                addApp(a.trim(), a.trim());
              } else if (a is Map) {
                final ex = (a['exec'] ?? a['name'] ?? '').toString();
                final nm = (a['name'] ?? a['exec'] ?? '').toString();
                addApp(nm, ex);
              }
            }
          }
          if (decoded['yt_types'] is List) {
            for (final t in decoded['yt_types']) {
              if (t is String && t.trim().isNotEmpty) {
                _ytTypes[t.trim()] = null;
              } else if (t is Map && (t['type'] ?? '').toString().isNotEmpty) {
                final cap = t['cap_minutes'];
                _ytTypes[t['type'].toString()] = cap is int && cap > 0
                    ? cap
                    : null;
              }
            }
          }
        }
      } catch (_) {}
    } else if (trimmed.isNotEmpty) {
      for (final p in trimmed.split(',')) {
        final t = p.trim();
        if (t.isEmpty) continue;
        final upper = fallbackTargetType.toUpperCase();
        if (upper == 'SITE' ||
            upper == 'KEYWORD' ||
            upper == 'SITE_GROUP' ||
            (t.contains('.') && !t.endsWith('.exe'))) {
          addSite(t);
        } else {
          addApp(t, t);
        }
      }
    }

    // Semeia imediatamente objetos sintéticos para nunca perder apps já salvos
    // caso o usuário clique em Salvar antes do término do carregamento assíncrono.
    for (final entry in _pendingAppEntries) {
      final synthetic = InstalledAppDto(
        id: 'saved___${_canonicalAppIdentity(entry.name, entry.exec)}',
        name: entry.name,
        exec: entry.exec,
        iconName: '',
        iconPath: '',
      );
      final key = _appUniqueKey(synthetic);
      _selectedAppKeys.add(key);
      _selectedAppObjects[key] = synthetic;
    }
  }

  static String _presetForDays(Set<int> days) {
    if (days.length == 7) return 'ALL';
    if (days.length == 5 &&
        days.containsAll(const {1, 2, 3, 4, 5})) {
      return 'WEEKDAYS';
    }
    if (days.length == 2 && days.containsAll(const {6, 7})) {
      return 'WEEKENDS';
    }
    return 'CUSTOM';
  }

  String _currentScheduleSignature() {
    final sortedDays = _selectedDays.toList()..sort();
    return jsonEncode({
      'preset': _daysPreset,
      'days': sortedDays,
      'weekend': _customWeekendQuota ? _weekendQuotaMinutes : null,
      'tw_en': _timeWindowEnabled,
      'tw_s': _formatTimeOfDay(_timeWindowStart),
      'tw_e': _formatTimeOfDay(_timeWindowEnd),
      'tw_m': _timeWindowMode,
      'nm': _notifyEnabled ? _notifyMode : 'none',
      'ni': _notifyIntervalMins,
    });
  }

  @override
  void initState() {
    super.initState();
    _step = widget.dialogMode == BlockDialogMode.timeOnly ? 1 : 0;
    _groupSearchController.addListener(_onGroupSearchChanged);
    final lockExisting = widget.dialogMode == BlockDialogMode.appsOnly;

    if (widget.initialWhitelistGroup != null) {
      final wl = widget.initialWhitelistGroup!;
      _selectedId = wl.groupId;
      _selectedName = wl.displayName;
      _groupNameController.text = wl.displayName;
      _hydrateGroupItemsFromRaw(
        wl.items,
        fallbackTargetType: 'GROUP',
        lockExisting: lockExisting,
      );
    } else if (widget.initialRule != null) {
      final r = widget.initialRule!;
      _selectedId = r.entityId;
      _selectedName = r.displayName;
      _groupNameController.text = r.displayName;
      _selectedPattern = r.pattern;
      _targetType = r.targetType;
      _selectedIcon = r.icon;
      _quotaMinutes = (r.dailyQuotaSeconds ~/ 60).clamp(0, 1440);
      _isCompletelyBlocked = r.isBlockedCompletely;
      _breathSeconds = r.breathSeconds.toInt();
      _initialBreathSeconds = _breathSeconds;
      _loadAntiCheatAndReminderConfig(r.entityId);

      _hydrateGroupItemsFromRaw(
        r.pattern,
        fallbackTargetType: r.targetType,
        lockExisting: lockExisting,
      );
      _initialRuleAppKeys = {
        for (final app in _selectedAppObjects.values)
          AddBlockDialog.normalizeAppConflictKey(app.name, app.exec),
      };
      _initialSiteItems = List<String>.of(_siteGroupItems);
      _initialKeywordItems = List<String>.of(_keywordGroupItems);

      if (r.weekendQuotaSeconds != null && r.weekendQuotaSeconds! > 0) {
        _customWeekendQuota = true;
        _weekendQuotaMinutes = (r.weekendQuotaSeconds! ~/ 60).clamp(1, 1440);
      }
      try {
        for (final hq in getHolidayQuotas()) {
          if (hq.entityId == r.entityId && hq.seconds > 0) {
            _customHolidayQuota = true;
            _holidayQuotaMinutes = (hq.seconds.toInt() ~/ 60).clamp(15, 720);
          }
        }
      } catch (_) {}

      if (r.scheduleJson != null && r.scheduleJson!.isNotEmpty) {
        try {
          final map = jsonDecode(r.scheduleJson!);
          if (map['days'] is List) {
            final parsedDays = <int>{};
            for (final d in map['days']) {
              if (d is num) {
                final v = d.toInt();
                if (v >= 1 && v <= 7) parsedDays.add(v);
              }
            }
            if (parsedDays.isNotEmpty) {
              _selectedDays
                ..clear()
                ..addAll(parsedDays);
            }
          }
          _daysPreset = map['preset'] is String
              ? map['preset'] as String
              : _presetForDays(_selectedDays);
          if (map['time_window_enabled'] == true) {
            _timeWindowEnabled = true;
            if (map['time_window_start'] is String) {
              final parts = (map['time_window_start'] as String).split(':');
              if (parts.length >= 2) {
                _timeWindowStart = TimeOfDay(
                  hour: int.tryParse(parts[0]) ?? 8,
                  minute: int.tryParse(parts[1]) ?? 0,
                );
              }
            }
            if (map['time_window_end'] is String) {
              final parts = (map['time_window_end'] as String).split(':');
              if (parts.length >= 2) {
                _timeWindowEnd = TimeOfDay(
                  hour: int.tryParse(parts[0]) ?? 18,
                  minute: int.tryParse(parts[1]) ?? 0,
                );
              }
            }
            if (map['time_window_mode'] is String) {
              _timeWindowMode = map['time_window_mode'];
            }
          }
          if (map['notify_mode'] is String) {
            _notifyMode = map['notify_mode'];
            _notifyEnabled = _notifyMode != 'none';
            _notifyRemaining =
                _notifyMode == 'both' || _notifyMode == 'remaining';
            _notifyPeriodic =
                _notifyMode == 'both' || _notifyMode == 'periodic';
          }
          if (map['notify_interval_mins'] is num) {
            _notifyIntervalMins = (map['notify_interval_mins'] as num).toInt();
          }
        } catch (_) {}
      }
      _initialRuleDays = Set<int>.of(_selectedDays);
      _initialScheduleSignature = _currentScheduleSignature();
    } else {
      _quotaMinutes = 60; // 1:00 padrão
      _loadAntiCheatAndReminderConfig(null);
    }
    _loadTakenApps();
    _loadInstalledApps();
  }

  Future<void> _loadAntiCheatAndReminderConfig(String? entityId) async {
    try {
      final ac = await getAntiCheatState();
      if (mounted) {
        setState(() => _antiCheatActive = ac.isActive);
      }
    } catch (_) {}
    if (entityId == null || entityId.isEmpty) return;
    try {
      final ruleRem = await getRuleQuotaReminders(entityId: entityId);
      if (mounted) {
        setState(() {
          _reminderUseGlobal = ruleRem.useGlobal;
          _reminderConfig = ruleRem.config;
        });
      }
    } catch (_) {}
  }

  @override
  void dispose() {
    _groupSearchController.dispose();
    _reasonController.dispose();
    _groupNameController.dispose();
    _siteInputController.dispose();
    super.dispose();
  }

  String _appUniqueKey(InstalledAppDto app) =>
      '${app.id}___${app.name}___${app.exec}';

  File _getCustomTagsFile() {
    final home = Platform.environment['HOME'] ?? '/home/dwu';
    return File('$home/.config/chronos_custom_app_tags.json');
  }

  void _loadCustomTags() {
    if (_isAndroid) return;
    try {
      final f = _getCustomTagsFile();
      if (f.existsSync()) {
        final decoded = jsonDecode(f.readAsStringSync());
        if (decoded is Map) {
          _customAppTags = decoded.map(
            (k, v) => MapEntry(
              k.toString(),
              (v is List) ? v.map((e) => e.toString()).toList() : <String>[],
            ),
          );
        }
      }
    } catch (_) {}
  }

  void _saveCustomTags() {
    if (_isAndroid) return;
    try {
      final f = _getCustomTagsFile();
      f.writeAsStringSync(jsonEncode(_customAppTags));
    } catch (_) {}
  }

  /// Display label of a category tag in the current language (custom tags as typed).
  static String _tagLabel(String tag) => switch (tag) {
    'Todas' => tr.todas,
    'Jogos' => tr.jogos,
    'Navegadores' => tr.navegadores,
    'Comunicação' => tr.comunicacao,
    'Internet' => tr.internet,
    'Mídia' => tr.midia,
    'Desenvolvimento' => tr.desenvolvimento,
    'Escritório' => tr.escritorio,
    'Gráficos' => tr.graficos,
    'Educação' => tr.educacao,
    'Sistema' => tr.sistema,
    'Utilitários' => tr.utilitarios,
    'Outros' => tr.outros,
    _ => tag,
  };

  List<String> _getAppTags(InstalledAppDto app) {
    final tags = <String>{};
    final raw = app.iconName.trim();
    if (raw.isNotEmpty) {
      for (final t in raw.split(RegExp(r'[,;]'))) {
        final clean = t.trim();
        if (clean.isNotEmpty &&
            !clean.contains('/') &&
            !clean.contains(r'\') &&
            !clean.endsWith('.png') &&
            !clean.endsWith('.svg') &&
            !clean.endsWith('.ico')) {
          tags.add(clean);
        }
      }
    }

    final custom = _customAppTags[app.exec.toLowerCase()] ?? const [];
    tags.addAll(custom);
    return tags.toList();
  }

  List<String> _getAllAvailableTags() {
    final tagSet = <String>{};
    for (final app in _installedApps) {
      tagSet.addAll(_getAppTags(app));
    }
    for (final list in _customAppTags.values) {
      tagSet.addAll(list);
    }
    tagSet.removeWhere((t) => t.toLowerCase() == 'todas');
    final sorted = tagSet.toList()
      ..sort((a, b) {
        final la = _tagLabel(a).toLowerCase();
        final lb = _tagLabel(b).toLowerCase();
        final cmp = la.compareTo(lb);
        return cmp != 0 ? cmp : a.compareTo(b);
      });
    return ['Todas', ...sorted];
  }

  void _showAddCustomTagDialog(InstalledAppDto app) {
    final ctrl = TextEditingController();
    final tokens = context.tokens;
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
          tr.adicionarTagP0(app.name),
          style: context.text.titleSmall,
        ),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          decoration: InputDecoration(
            labelText: tr.nomeDaTagExRedesSociais,
            border: OutlineInputBorder(
              borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
            ),
          ),
          onSubmitted: (val) {
            final clean = val.trim();
            if (clean.isNotEmpty) {
              setState(() {
                final list = _customAppTags.putIfAbsent(
                  app.exec.toLowerCase(),
                  () => [],
                );
                if (!list.contains(clean)) list.add(clean);
                _saveCustomTags();
                _applyAppFilters();
              });
            }
            Navigator.pop(ctx);
          },
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(tr.cancelar),
          ),
          FilledButton(
            onPressed: () {
              final clean = ctrl.text.trim();
              if (clean.isNotEmpty) {
                setState(() {
                  final list = _customAppTags.putIfAbsent(
                    app.exec.toLowerCase(),
                    () => [],
                  );
                  if (!list.contains(clean)) list.add(clean);
                  _saveCustomTags();
                  _applyAppFilters();
                });
              }
              Navigator.pop(ctx);
            },
            child: Text(tr.adicionarTag),
          ),
        ],
      ),
    );
  }

  void _onGroupSearchChanged() {
    setState(() {
      _applyAppFilters();
    });
  }


  /// Normalized app keys referenced by a rule pattern / whitelist items.
  static Iterable<String> _appKeysFromRaw(
    String raw,
    String targetType, {
    String fallbackName = '',
  }) sync* {
    final text = raw.trim();
    if (text.isEmpty && targetType.toUpperCase() != 'APP') return;
    if (targetType.toUpperCase() == 'APP') {
      final key = AddBlockDialog.normalizeAppConflictKey(
        fallbackName,
        text.isEmpty ? fallbackName : text,
      );
      if (key.isNotEmpty) yield key;
      return;
    }
    Object? decoded;
    try {
      decoded = jsonDecode(text);
    } catch (_) {
      decoded = null;
    }
    Iterable<Object?> apps = const [];
    if (decoded is Map && decoded['apps'] is List) {
      apps = decoded['apps'] as List;
    } else if (decoded is List) {
      apps = decoded;
    } else if (decoded == null && targetType.toUpperCase() == 'WHITELIST') {
      apps = text.split(RegExp(r'[,\n]'));
    }
    for (final a in apps) {
      if (a is Map) {
        final name = (a['name'] ?? '').toString().trim();
        final exec = (a['exec'] ?? '').toString().trim();
        final key = AddBlockDialog.normalizeAppConflictKey(name, exec);
        if (key.isNotEmpty) yield key;
      } else {
        final s = (a ?? '').toString().trim();
        if (s.isNotEmpty) {
          final key = AddBlockDialog.normalizeAppConflictKey(s, s);
          if (key.isNotEmpty) yield key;
        }
      }
    }
  }

  Future<void> _loadTakenApps() async {
    final own = widget.initialRule?.entityId ?? widget.initialWhitelistGroup?.groupId;
    final hidden = <String>{};
    final usages = <String, List<_AppRuleUsage>>{};
    final otherNames = <String>{};
    try {
      for (final r in await getAllRules()) {
        if (r.entityId == own) continue;
        final normName = r.displayName.trim().toLowerCase();
        if (normName.isNotEmpty) otherNames.add(normName);
        final fallback = r.pattern.trim().isEmpty ? r.entityId : r.displayName;
        final keys = _appKeysFromRaw(
          r.pattern,
          r.targetType,
          fallbackName: fallback,
        );
        final days = AddBlockDialog.activeDaysFromScheduleJson(r.scheduleJson);
        if (widget.isWhitelist) {
          hidden.addAll(keys);
        } else {
          if (days.length >= 7) {
            hidden.addAll(keys);
          }
        }
        final usage = _AppRuleUsage(
          ruleId: r.entityId,
          ruleName: r.displayName,
          activeDays: days,
        );
        for (final k in keys) {
          usages.putIfAbsent(k, () => []).add(usage);
        }
      }
    } catch (_) {}
    try {
      for (final g in await getAllWhitelistGroups()) {
        if (g.groupId == own) continue;
        final keys = _appKeysFromRaw(g.items, 'WHITELIST');
        hidden.addAll(keys);
        final usage = _AppRuleUsage(
          ruleId: g.groupId,
          ruleName: g.displayName,
          activeDays: const {1, 2, 3, 4, 5, 6, 7},
          isWhitelist: true,
        );
        for (final k in keys) {
          usages.putIfAbsent(k, () => []).add(usage);
        }
      }
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _hiddenAppKeys = hidden;
      _partialAppUsages = usages;
      _otherRuleNamesLower = otherNames;
      _applyAppFilters();
    });
  }

  String _dayShortLabel(AppLocalizations loc, int day) => switch (day) {
    1 => loc.seg,
    2 => loc.ter,
    3 => loc.qua,
    4 => loc.qui,
    5 => loc.sex,
    6 => loc.sab,
    7 => loc.dom,
    _ => '',
  };

  String _formatConflictMessage(
    BuildContext context,
    String appName,
    String groupName,
    Set<int> days,
  ) {
    final loc = Localizations.of<AppLocalizations>(context, AppLocalizations) ?? tr;
    final sorted = days.toList()..sort();
    final daysStr = sorted.map((d) => _dayShortLabel(loc, d)).join(', ');
    return loc.appConflitoDias(appName, groupName, daysStr);
  }

  String? _findAppDayConflict(
    InstalledAppDto app,
    Set<int> targetDays, {
    bool ignoreInitialOverlap = false,
  }) {
    final appKey = AddBlockDialog.normalizeAppConflictKey(app.name, app.exec);
    final usages = _partialAppUsages[appKey];
    if (usages == null || usages.isEmpty) return null;
    for (final u in usages) {
      if (u.isWhitelist) {
        if (widget.isWhitelist) {
          return "${app.name} já está na lista branca (${u.ruleName}).";
        }
        return "${app.name} está na lista branca (${u.ruleName}).";
      }
      final overlap = targetDays.intersection(u.activeDays);
      if (overlap.isEmpty) continue;
      if (ignoreInitialOverlap &&
          widget.initialRule != null &&
          _initialRuleAppKeys.contains(appKey) &&
          overlap.difference(_initialRuleDays).isEmpty) {
        continue;
      }
      return _formatConflictMessage(context, app.name, u.ruleName, overlap);
    }
    return null;
  }

  String? _findFirstSelectedAppConflict(
    Set<int> targetDays, {
    bool ignoreInitialOverlap = false,
  }) {
    for (final app in _selectedAppObjects.values) {
      final conflict = _findAppDayConflict(
        app,
        targetDays,
        ignoreInitialOverlap: ignoreInitialOverlap,
      );
      if (conflict != null) return conflict;
    }
    return null;
  }

  void _applyAppFilters() {
    final query = _groupSearchController.text.toLowerCase().trim();
    _filteredGroupApps = _installedApps.where((a) {
      if (SelfGuard.isChronosApp(a.name, a.exec)) {
        return false;
      }
      final appKey = AddBlockDialog.normalizeAppConflictKey(a.name, a.exec);
      // Hidden when already in a whitelist or in a rule active every day of the week.
      if (_hiddenAppKeys.contains(appKey) && !_selectedAppKeys.contains(_appUniqueKey(a))) {
        return false;
      }
      final appTags = _getAppTags(a);
      if (_selectedTagFilter != 'Todas' &&
          !appTags.any((t) => t.toLowerCase() == _selectedTagFilter.toLowerCase())) {
        return false;
      }
      if (query.isEmpty) return true;
      final matchesNameOrExec =
          a.name.toLowerCase().contains(query) ||
          a.exec.toLowerCase().contains(query);
      final matchesTag = appTags.any((t) => t.toLowerCase().contains(query));
      return matchesNameOrExec || matchesTag;
    }).toList();
  }

  Future<void> _loadInstalledApps() async {
    _loadCustomTags();

    void finishLoad([List<InstalledAppDto>? loaded]) {
      if (!mounted) return;
      setState(() {
        if (loaded != null) {
          _installedApps = loaded
              .where((a) => !SelfGuard.isChronosApp(a.name, a.exec))
              .toList();
        }
        _matchPendingApps();
        _applyAppFilters();
        _loadingApps = false;
      });
    }

    if (_allowGlobalAppCache) {
      if (_installedApps.isNotEmpty) {
        finishLoad();
        return;
      }
      if (_globalInstalledAppsCache != null &&
          _globalInstalledAppsCache!.isNotEmpty) {
        if (_globalAndroidAppIconsCache.isNotEmpty) {
          _androidAppIcons.addAll(_globalAndroidAppIconsCache);
        }
        finishLoad(_globalInstalledAppsCache);
        return;
      }
    }

    if (mounted) {
      setState(() {
        _loadingApps = true;
        _appsLoadError = null;
      });
    }
    try {
      final List<InstalledAppDto> list;
      String? loadError;
      if (widget.installedAppsLoader != null) {
        list = await widget.installedAppsLoader!();
      } else if (_isAndroid) {
        final androidApps = await _androidPlatform.getInstalledApps().timeout(
              const Duration(seconds: 8),
              onTimeout: () {
                loadError = 'Timeout loading installed applications';
                return const <AndroidInstalledApp>[];
              },
            );
        _androidAppIcons.clear();
        list = androidApps.map((app) {
          final bytes = app.iconBytes;
          if (bytes != null && bytes.isNotEmpty) {
            _androidAppIcons[app.packageName] = bytes;
          }
          return InstalledAppDto(
            id: app.packageName,
            name: app.name,
            exec: app.packageName,
            iconName: '',
            iconPath: '',
          );
        }).toList();
      } else {
        final report = await getInstalledApplicationsReport().timeout(
          const Duration(seconds: 20),
          onTimeout: () => const InstalledAppsReportDto(
            apps: <InstalledAppDto>[],
            error: 'Timeout loading installed applications',
          ),
        );
        list = report.apps;
        loadError = report.error;
      }
      if (mounted) {
        _appsLoadError = loadError;
      }
      if (_allowGlobalAppCache && list.isNotEmpty) {
        _globalInstalledAppsCache = list;
        if (_androidAppIcons.isNotEmpty) {
          _globalAndroidAppIconsCache
            ..clear()
            ..addAll(_androidAppIcons);
        }
      }
      finishLoad(list);
    } catch (e) {
      if (mounted) {
        _appsLoadError = e.toString();
      }
      finishLoad();
    }
  }

  bool _isAppLocked(InstalledAppDto app) {
    if (widget.dialogMode != BlockDialogMode.appsOnly) return false;
    final id = _canonicalAppIdentity(app.name, app.exec);
    if (_lockedAppIdentities.contains(id)) return true;
    // Fallback para registros legados salvos apenas como string de exec
    return _lockedAppIdentities.contains(
      _canonicalAppIdentity(app.exec, app.exec),
    );
  }

  bool _isSiteLocked(String item) {
    if (widget.dialogMode != BlockDialogMode.appsOnly) return false;
    return _lockedSiteItems.contains(_normalizeSiteToken(item));
  }

  void _matchPendingApps() {
    if (_pendingAppEntries.isEmpty) return;
    final lockExisting = widget.dialogMode == BlockDialogMode.appsOnly;

    for (final entry in _pendingAppEntries) {
      final refIdentity = _canonicalAppIdentity(entry.name, entry.exec);
      final isLegacyExecOnly =
          entry.name.trim().toLowerCase() == entry.exec.trim().toLowerCase();

      InstalledAppDto? matched;
      for (final app in _installedApps) {
        if (app.exec.trim().toLowerCase() != entry.exec.trim().toLowerCase()) {
          continue;
        }
        if (app.name.trim().toLowerCase() == entry.name.trim().toLowerCase() ||
            isLegacyExecOnly) {
          matched = app;
          break;
        }
      }

      if (matched == null) {
        final synthetic = InstalledAppDto(
          id: 'saved___$refIdentity',
          name: entry.name,
          exec: entry.exec,
          iconName: '',
          iconPath: '',
        );
        final alreadyInList = _installedApps.any(
          (a) => _canonicalAppIdentity(a.name, a.exec) == refIdentity,
        );
        if (!alreadyInList) {
          _installedApps.insert(0, synthetic);
        }
        matched = synthetic;
      }

      final syntheticKey = _appUniqueKey(
        InstalledAppDto(
          id: 'saved___$refIdentity',
          name: entry.name,
          exec: entry.exec,
          iconName: '',
          iconPath: '',
        ),
      );
      if (matched.id != 'saved___$refIdentity') {
        _selectedAppKeys.remove(syntheticKey);
        _selectedAppObjects.remove(syntheticKey);
      }

      final matchedKey = _appUniqueKey(matched);
      _selectedAppKeys.add(matchedKey);
      _selectedAppObjects[matchedKey] = matched;
      if (lockExisting) {
        _lockedAppIdentities.add(
          _canonicalAppIdentity(matched.name, matched.exec),
        );
      }
    }
  }

  void _selectAllApps() {
    setState(() {
      String? firstConflict;
      for (final app in _filteredGroupApps) {
        final key = _appUniqueKey(app);
        if (_selectedAppKeys.contains(key)) continue;
        final conflict = _findAppDayConflict(app, _selectedDays);
        if (conflict != null) {
          firstConflict ??= conflict;
          continue;
        }
        _selectedAppKeys.add(key);
        _selectedAppObjects[key] = app;
      }
      _appConflictNotice = firstConflict;
    });
  }

  void _deselectAllApps() {
    setState(() {
      _appConflictNotice = null;
      final toRemove = <String>[];
      for (final key in _selectedAppKeys) {
        final obj = _selectedAppObjects[key];
        if (obj != null && _isAppLocked(obj)) continue;
        toRemove.add(key);
      }
      for (final key in toRemove) {
        _selectedAppKeys.remove(key);
        _selectedAppObjects.remove(key);
      }
    });
  }

  void _addSiteItem(String raw) {
    final rawParts = raw
        .split(RegExp(r'[\r\n,;]+'))
        .map((s) => s.trim())
        .where((s) => s.isNotEmpty)
        .toList();
    if (rawParts.isEmpty) return;

    final allowed = <String>[];
    var rejectedSelf = 0;
    for (final part in rawParts) {
      final norm = _normalizeSiteToken(part);
      if (norm.isEmpty) continue;
      if (SelfGuard.isChronosTargetSafe(part) || SelfGuard.isChronosTargetSafe(norm)) {
        rejectedSelf++;
        continue;
      }
      allowed.add(norm);
    }

    if (allowed.isEmpty && rejectedSelf > 0) {
      setState(() {
        _duplicateSiteNotice = tr.chronosNaoPodeBloquearASiMesmo;
      });
      return;
    }

    final tokens = allowed;
    if (tokens.isEmpty) return;

    if (tokens.length == 1 && rejectedSelf == 0) {
      final val = tokens.first;
      if (_siteGroupItems.contains(val)) {
        setState(() {
          _duplicateSiteNotice = tr.p0JaFoiAdicionadoAoGrupo(val);
        });
        return;
      }
      setState(() {
        _duplicateSiteNotice = null;
        _siteGroupItems.add(val);
        _siteInputController.clear();
      });
      return;
    }

    final existing = _siteGroupItems.toSet();
    final toAdd = <String>[];
    var duplicates = 0;
    for (final val in tokens) {
      if (existing.add(val)) {
        toAdd.add(val);
      } else {
        duplicates++;
      }
    }

    setState(() {
      _siteGroupItems.addAll(toAdd);
      if (toAdd.isNotEmpty) {
        _siteInputController.clear();
      }
      if (rejectedSelf > 0 && toAdd.isNotEmpty) {
        _duplicateSiteNotice =
            '${tr.sitesAdicionados(toAdd.length)} (${tr.chronosNaoPodeBloquearASiMesmo})';
      } else if (toAdd.isEmpty) {
        _duplicateSiteNotice = tr.nenhumSiteNovoRepetidosIgnorados(duplicates);
      } else if (duplicates > 0) {
        _duplicateSiteNotice = tr.sitesAdicionadosComRepetidos(
          toAdd.length,
          duplicates,
        );
      } else {
        _duplicateSiteNotice = tr.sitesAdicionados(toAdd.length);
      }
    });
  }

  List<Map<String, String>> _buildSerializedAppsPayload() {
    final seen = <String>{};
    final out = <Map<String, String>>[];
    for (final app in _selectedAppObjects.values) {
      final id = _canonicalAppIdentity(app.name, app.exec);
      if (seen.add(id)) {
        out.add({'name': app.name, 'exec': app.exec});
      }
    }
    return out;
  }

  String _buildGroupPatternJson() {
    final richApps = _buildSerializedAppsPayload();
    return jsonEncode({
      'apps': richApps,
      'sites': _siteGroupItems,
      if (_keywordGroupItems.isNotEmpty) 'keywords': _keywordGroupItems,
      if (widget.isWhitelist && _ytTypes.isNotEmpty)
        'yt_types': [
          for (final e in _ytTypes.entries)
            {
              'type': e.key,
              if (e.value != null && e.value! > 0) 'cap_minutes': e.value,
            },
        ],
    });
  }

  bool _itemsUnchangedFromInitial() {
    if (widget.initialRule == null) return false;
    final currentAppKeys = {
      for (final app in _selectedAppObjects.values)
        AddBlockDialog.normalizeAppConflictKey(app.name, app.exec),
    };
    return currentAppKeys.length == _initialRuleAppKeys.length &&
        currentAppKeys.containsAll(_initialRuleAppKeys) &&
        _siteGroupItems.length == _initialSiteItems.length &&
        _siteGroupItems.toSet().containsAll(_initialSiteItems) &&
        _keywordGroupItems.length == _initialKeywordItems.length &&
        _keywordGroupItems.toSet().containsAll(_initialKeywordItems);
  }

  String _autoBaseName(AppLocalizations loc) {
    if (_selectedAppObjects.length == 1 &&
        _siteGroupItems.isEmpty &&
        _keywordGroupItems.isEmpty) {
      final appName = _selectedAppObjects.values.first.name.trim();
      if (appName.isNotEmpty) return appName;
    }
    return loc.sessaoDeFoco;
  }

  String _uniqueAutoName(String base) {
    final trimmedBase = base.trim();
    if (!_otherRuleNamesLower.contains(trimmedBase.toLowerCase())) {
      return trimmedBase;
    }
    var n = 2;
    while (_otherRuleNamesLower.contains('$trimmedBase $n'.toLowerCase())) {
      n++;
    }
    return '$trimmedBase $n';
  }

  String? _validateGroupName(AppLocalizations loc) {
    final trimmed = _groupNameController.text.trim();
    if (trimmed.isEmpty) {
      return null;
    }
    if (_otherRuleNamesLower.contains(trimmed.toLowerCase())) {
      return loc.erroNomeRegraDuplicado;
    }
    return null;
  }

  String _resolveGroupName(AppLocalizations loc) {
    final trimmed = _groupNameController.text.trim();
    if (trimmed.isNotEmpty) return trimmed;
    return _uniqueAutoName(_autoBaseName(loc));
  }

  void _onUnifiedGroupContinue() {
    if (_selectedAppKeys.isEmpty &&
        _siteGroupItems.isEmpty &&
        _keywordGroupItems.isEmpty) {
      return;
    }

    final loc = Localizations.of<AppLocalizations>(context, AppLocalizations) ?? tr;
    final nameErr = _validateGroupName(loc);
    if (nameErr != null) {
      setState(() => _nameError = nameErr);
      return;
    }

    final name = _resolveGroupName(loc);
    final entityId =
        widget.initialRule?.entityId ??
        'group_${DateTime.now().millisecondsSinceEpoch}_${name.toLowerCase().replaceAll(RegExp(r'[^a-z0-9]'), '_')}';

    final preserveInitial = _itemsUnchangedFromInitial();
    final patternJson = preserveInitial
        ? widget.initialRule!.pattern
        : _buildGroupPatternJson();
    final targetType = preserveInitial ? widget.initialRule!.targetType : 'GROUP';

    setState(() {
      _selectedId = entityId;
      _selectedName = name;
      _selectedPattern = patternJson;
      _targetType = targetType;
      _saveConflictNotice = _findFirstSelectedAppConflict(
        _selectedDays,
        ignoreInitialOverlap: true,
      );
      _step = 1;
    });
  }

  void _saveWhitelistDirectly() async {
    if (_selectedAppKeys.isEmpty &&
        _siteGroupItems.isEmpty &&
        _keywordGroupItems.isEmpty &&
        _ytTypes.isEmpty) {
      return;
    }

    const name = kWhitelistMainDisplayName;

    // Load existing whitelist groups and merge
    final existingGroups = await getAllWhitelistGroups();
    final existingParsed = WhitelistService.parseAllGroups(existingGroups);

    final newApps = _buildSerializedAppsPayload();
    final newSites = _siteGroupItems;
    final newKeywords = _keywordGroupItems;
    final newYtTypes = [
      for (final e in _ytTypes.entries)
        WhitelistYtType(type: e.key, label: e.key, cap: e.value),
    ];

    final merged = WhitelistService.mergeParsedWhitelists([
      existingParsed,
      ParsedWhitelist(
        apps: newApps.map((a) => RuleAppItem(a, WhitelistService.cleanAppName(a))).toList(),
        sites: newSites,
        keywords: newKeywords,
        ytTypes: newYtTypes,
      ),
    ]);

    final itemsJson = merged.toJsonString();

    final res = await saveWhitelistGroup(
      groupId: kWhitelistMainGroupId,
      displayName: name,
      items: itemsJson,
    );

    // Clean up any remaining legacy groups
    for (final g in List<WhitelistGroupDto>.of(existingGroups)) {
      if (g.groupId != kWhitelistMainGroupId) {
        await deleteWhitelistGroup(groupId: g.groupId);
      }
    }

    if (mounted) {
      final tokens = context.tokens;
      Navigator.pop(
        context,
        BlockConfigResult(
          entityId: kWhitelistMainGroupId,
          displayName: name,
          dailyQuotaSeconds: 0,
          mode: 'WHITELIST',
          targetType: 'GROUP',
          pattern: itemsJson,
          isCompletelyBlocked: false,
        ),
      );
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(res.message),
          backgroundColor: res.success ? tokens.success : tokens.danger,
        ),
      );
    }
  }

  void _saveAppsDirectly() {
    if (_selectedAppKeys.isEmpty &&
        _siteGroupItems.isEmpty &&
        _keywordGroupItems.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(tr.selecionePeloMenosUmAplicativoOu)),
      );
      return;
    }

    final conflict = _findFirstSelectedAppConflict(
      _selectedDays,
      ignoreInitialOverlap: true,
    );
    if (conflict != null) {
      setState(() => _appConflictNotice = conflict);
      return;
    }

    final loc = Localizations.of<AppLocalizations>(context, AppLocalizations) ?? tr;
    final nameErr = _validateGroupName(loc);
    if (nameErr != null) {
      setState(() => _nameError = nameErr);
      return;
    }

    final name = _resolveGroupName(loc);

    final preserveInitial = _itemsUnchangedFromInitial();
    final patternJson = preserveInitial
        ? widget.initialRule!.pattern
        : _buildGroupPatternJson();
    final targetType = preserveInitial ? widget.initialRule!.targetType : _targetType;

    final quotaSec = widget.initialRule != null
        ? widget.initialRule!.dailyQuotaSeconds
        : (_isCompletelyBlocked ? 0 : _quotaMinutes * 60);

    final result = BlockConfigResult(
      entityId: _selectedId,
      displayName: name,
      dailyQuotaSeconds: quotaSec,
      mode: widget.initialRule?.mode ?? widget.defaultMode,
      targetType: targetType,
      pattern: patternJson,
      isCompletelyBlocked:
          widget.initialRule?.isBlockedCompletely ?? _isCompletelyBlocked,
      weekendQuotaSeconds: widget.initialRule?.weekendQuotaSeconds,
      scheduleJson: widget.initialRule?.scheduleJson,
      reason: _reasonController.text,
      icon: _selectedIcon,
    );

    Navigator.pop(context, result);
  }

  void _setPreset(String preset) {
    setState(() {
      _daysPreset = preset;
      switch (preset) {
        case 'ALL':
          _selectedDays.clear();
          _selectedDays.addAll({1, 2, 3, 4, 5, 6, 7});
          break;
        case 'WEEKDAYS':
          _selectedDays.clear();
          _selectedDays.addAll({1, 2, 3, 4, 5});
          break;
        case 'WEEKENDS':
          _selectedDays.clear();
          _selectedDays.addAll({6, 7});
          break;
        case 'CUSTOM':
          break;
      }
      _saveConflictNotice = _findFirstSelectedAppConflict(
        _selectedDays,
        ignoreInitialOverlap: true,
      );
    });
  }

  void _toggleDay(int day) {
    setState(() {
      if (_selectedDays.contains(day)) {
        if (_selectedDays.length > 1) {
          _selectedDays.remove(day);
          _daysPreset = _presetForDays(_selectedDays);
        }
      } else {
        _selectedDays.add(day);
        _daysPreset = _presetForDays(_selectedDays);
      }
      _saveConflictNotice = _findFirstSelectedAppConflict(
        _selectedDays,
        ignoreInitialOverlap: true,
      );
    });
  }

  String _formatDigitalTime(int totalMinutes) {
    final h = totalMinutes ~/ 60;
    final m = totalMinutes % 60;
    return '${h.toString().padLeft(2, '0')}:${m.toString().padLeft(2, '0')}';
  }

  String _formatReadableTime(int totalMinutes) =>
      formatReadableTime(totalMinutes);

  String _formatTimeOfDay(TimeOfDay t) {
    return '${t.hour.toString().padLeft(2, '0')}:${t.minute.toString().padLeft(2, '0')}';
  }

  Future<void> _pickTime({required bool isStart}) async {
    final initial = isStart ? _timeWindowStart : _timeWindowEnd;
    final picked = await showTimePicker(context: context, initialTime: initial);
    if (picked != null) {
      setState(() {
        if (isStart) {
          _timeWindowStart = picked;
        } else {
          _timeWindowEnd = picked;
        }
      });
    }
  }

  String? _todayHolidaySafe() {
    try {
      return getTodayHoliday();
    } catch (_) {
      return null;
    }
  }

  void _finish() {
    final conflict = _findFirstSelectedAppConflict(
      _selectedDays,
      ignoreInitialOverlap: true,
    );
    if (conflict != null) {
      setState(() => _saveConflictNotice = conflict);
      return;
    }

    final initial = widget.initialRule;
    final quotaUnchanged =
        initial != null &&
        _isCompletelyBlocked == initial.isBlockedCompletely &&
        _quotaMinutes == (initial.dailyQuotaSeconds ~/ 60).clamp(0, 1440);
    final quotaSec = quotaUnchanged
        ? initial.dailyQuotaSeconds
        : (_isCompletelyBlocked ? 0 : _quotaMinutes * 60);
    final weekendSec = _customWeekendQuota ? _weekendQuotaMinutes * 60 : null;
    final holidaySec = _customHolidayQuota ? _holidayQuotaMinutes * 60 : null;

    final scheduleMap = <String, dynamic>{
      'preset': _daysPreset,
      'days': _selectedDays.toList()..sort(),
      'weekend_quota_seconds': weekendSec,
      'time_window_enabled': _timeWindowEnabled,
      'time_window_start': _formatTimeOfDay(_timeWindowStart),
      'time_window_end': _formatTimeOfDay(_timeWindowEnd),
      'time_window_mode': _timeWindowMode,
      'notify_mode': _notifyEnabled ? _notifyMode : 'none',
      'notify_interval_mins': _notifyIntervalMins,
      'notify_remaining_mins': _notifyRemainingThresholds.toList()..sort(),
    };

    final scheduleUnchanged =
        initial != null && _currentScheduleSignature() == _initialScheduleSignature;

    final result = BlockConfigResult(
      entityId: _selectedId,
      displayName: _selectedName,
      dailyQuotaSeconds: quotaSec,
      mode: initial?.mode ?? widget.defaultMode,
      targetType: _targetType,
      pattern: _selectedPattern,
      isCompletelyBlocked: _isCompletelyBlocked,
      weekendQuotaSeconds: weekendSec,
      holidayQuotaSeconds: holidaySec,
      scheduleJson: scheduleUnchanged ? initial.scheduleJson : jsonEncode(scheduleMap),
      reason: _reasonController.text,
      icon: _selectedIcon,
      breathSeconds: _breathSeconds,
      quotaReminderConfig: RuleQuotaReminderConfigDto(
        useGlobal: _reminderUseGlobal,
        config: _reminderConfig,
      ),
    );

    Navigator.pop(context, result);
  }

  Widget _buildAppIcon(
    BuildContext context,
    InstalledAppDto app, {
    double size = 32,
  }) {
    final tokens = context.tokens;
    final fallback = _defaultAppIcon(context, size);
    if (_isAndroid && widget.installedAppsLoader == null && app.exec.isNotEmpty) {
      final cached = _androidAppIcons[app.exec] ??
          (_allowGlobalAppCache ? _globalAndroidAppIconsCache[app.exec] : null);
      if (cached != null && cached.isNotEmpty) {
        return ClipRRect(
          borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
          child: Image.memory(
            cached,
            width: size,
            height: size,
            fit: BoxFit.cover,
            errorBuilder: (_, _, _) => fallback,
          ),
        );
      }
      return _AndroidAppIconWidget(
        key: ValueKey('app_icon_${app.exec}_$size'),
        packageName: app.exec,
        size: size,
        platform: _androidPlatform,
        localCache: _androidAppIcons,
        allowGlobalCache: _allowGlobalAppCache,
        fallback: fallback,
      );
    }
    final cachedDesktopPath = app.iconPath.isNotEmpty
        ? app.iconPath
        : (_desktopAppIconPaths[app.exec] ??
            (_allowGlobalAppCache ? _globalDesktopAppIconPathsCache[app.exec] : null));
    if (cachedDesktopPath != null && cachedDesktopPath.isNotEmpty) {
      final f = File(cachedDesktopPath);
      if (f.existsSync()) {
        final pathLower = cachedDesktopPath.toLowerCase();
        if (pathLower.endsWith('.png') || pathLower.endsWith('.xpm')) {
          return ClipRRect(
            borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
            child: Image.file(
              f,
              width: size,
              height: size,
              fit: BoxFit.cover,
              errorBuilder: (_, _, _) => fallback,
            ),
          );
        }
      }
    }
    if (!_isAndroid &&
        Platform.isWindows &&
        widget.installedAppsLoader == null &&
        app.exec.isNotEmpty) {
      return _DesktopAppIconWidget(
        key: ValueKey('win_icon_${app.exec}_$size'),
        exec: app.exec,
        size: size,
        localCache: _desktopAppIconPaths,
        allowGlobalCache: _allowGlobalAppCache,
        fallback: fallback,
      );
    }
    return fallback;
  }

  Widget _defaultAppIcon(BuildContext context, double size) {
    final tokens = context.tokens;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
      ),
      child: Icon(Icons.apps, size: size * 0.6, color: tokens.primary),
    );
  }

  Widget _buildIconSelector(BuildContext context) {
    final tokens = context.tokens;
    final l10n = AppLocalizations.of(context);
    final currentIconData = resolveRuleIcon(
      _selectedIcon,
      targetType: _targetType,
      style: tokens.iconWeight,
    );
    final label = getRuleIconLabel(_selectedIcon, l10n);

    return Container(
      padding: EdgeInsets.all(context.space(2) + 2),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
        border: Border.all(color: tokens.border),
      ),
      child: Row(
        children: [
          CircleAvatar(
            backgroundColor: tokens.primary.withValues(alpha: 0.15),
            foregroundColor: tokens.primary,
            child: PhosphorIcon(currentIconData, size: 22, color: tokens.primary),
          ),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  tr.simboloDoGrupo,
                  style: context.text.labelMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
                Text(
                  label,
                  style: context.text.bodySmall?.copyWith(
                    color: tokens.mutedText,
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              ],
            ),
          ),
          if (_selectedIcon != null)
            A11ySafeTooltip(
              message: l10n.removerSimboloCustomizado,
              child: IconButton(
                key: const ValueKey('clear_rule_icon_button'),
                icon: ChronosIcon(ChronosGlyph.close, size: 18, color: tokens.mutedText),
                onPressed: () => setState(() => _selectedIcon = null),
              ),
            ),
          OutlinedButton.icon(
            key: const ValueKey('choose_rule_icon_button'),
            style: OutlinedButton.styleFrom(
              padding: EdgeInsets.symmetric(
                horizontal: context.space(3),
                vertical: context.space(2),
              ),
            ),
            icon: const ChronosIcon(ChronosGlyph.palette, size: 16),
            label: Text(tr.escolherSimbolo),
            onPressed: () => _showIconPickerDialog(context),
          ),
        ],
      ),
    );
  }

  void _showIconPickerDialog(BuildContext context) {
    showDialog(
      context: context,
      builder: (ctx) => _RuleIconPickerDialog(
        initialIcon: _selectedIcon,
        onSelected: (iconName) => setState(() => _selectedIcon = iconName),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final size = MediaQuery.sizeOf(context);
    final isCompact =
        ChronosBreakpoint.of(context) == ChronosBreakpoint.compact;
    final isFullscreen = isCompact || size.height < 500;
    final maxH = isFullscreen
        ? size.height
        : math.min(720.0, math.max(300.0, size.height - 32.0));

    final dialogContent = Padding(
      padding: EdgeInsets.all(
        isFullscreen ? context.space(3) : context.space(5),
      ),
      child: _step == 0
          ? _buildStepUnifiedGroupConfig()
          : _buildStepQuotaAndConfirm(),
    );

    return Dialog(
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.all(
          Radius.circular(isFullscreen ? 0 : tokens.radiusLg),
        ),
      ),
      backgroundColor: tokens.cardBg,
      insetPadding: isFullscreen
          ? EdgeInsets.zero
          : EdgeInsets.symmetric(
              horizontal: context.space(4),
              vertical: context.space(4),
            ),
      child: ConstrainedBox(
        constraints: isFullscreen
            ? const BoxConstraints.expand()
            : BoxConstraints(maxWidth: 560, maxHeight: maxH),
        child: dialogContent,
      ),
    );
  }

  // ETAPA 0: Configuração Unificada de Sessão de Foco (Apps + Sites)
  Widget _buildStepUnifiedGroupConfig() {
    final tokens = context.tokens;
    final totalSelected =
        _selectedAppKeys.length +
        _siteGroupItems.length +
        (widget.isWhitelist ? _ytTypes.length : 0);

    return Column(
      key: const ValueKey('step_unified_group_config'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: [
            Expanded(
              child: Row(
                children: [
                  Icon(
                    widget.isWhitelist ? Icons.verified_user : Icons.hub,
                    color: tokens.accent,
                    size: 24,
                  ),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Text(
                      widget.isWhitelist
                          ? tr.adicionarItensAListaBranca
                          : (widget.dialogMode == BlockDialogMode.appsOnly
                                ? tr.adicionarAplicativosSitesAoGrupo
                                : (widget.initialRule != null
                                      ? tr.editarSessaoDeFoco
                                      : tr.criarSessaoDeFoco)),
                      style: context.text.titleMedium?.copyWith(
                        fontWeight: FontWeight.bold,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ],
              ),
            ),
            IconButton(
              icon: Icon(Icons.close, color: tokens.mutedText),
              onPressed: () => Navigator.pop(context),
            ),
          ],
        ),
        SizedBox(height: context.space(2)),

        // Corpo rolável da etapa 0
        Expanded(
          child: LayoutBuilder(
            builder: (context, bodyConstraints) {
              return SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (widget.isWhitelist) ...[
                      Text(
                        tr.appsESitesNaListaBranca,
                        style: context.text.bodySmall?.copyWith(
                          color: tokens.mutedText,
                        ),
                      ),
                      SizedBox(height: context.space(2)),
                    ],
                    if (!widget.isWhitelist) ...[
                      TextField(
                        controller: _groupNameController,
                        onChanged: (_) {
                          if (_nameError != null) {
                            setState(() => _nameError = null);
                          }
                        },
                        decoration: InputDecoration(
                          hintText: tr.digiteONomeDaSessaoDe,
                          labelText: tr.nomeDaSessaoDeFoco,
                          errorText: _nameError,
                          prefixIcon: Icon(
                            Icons.label,
                            color: tokens.accent,
                          ),
                          filled: true,
                          fillColor: tokens.mutedBg,
                          border: OutlineInputBorder(
                            borderRadius: BorderRadius.all(
                              Radius.circular(tokens.radiusSm),
                            ),
                          ),
                          isDense: true,
                        ),
                      ),
                    ],
                    if (!widget.isWhitelist && widget.dialogMode != BlockDialogMode.appsOnly) ...[
                      SizedBox(height: context.space(3)),
                      TextField(
                        controller: _reasonController,
                        maxLength: 120,
                        decoration: InputDecoration(
                          labelText: tr.motivoBloqueioLabel,
                          hintText: tr.motivoBloqueioHint,
                          prefixIcon: Icon(Icons.edit_note, color: tokens.accent),
                        ),
                      ),
                    ],
                    if (!widget.isWhitelist && widget.dialogMode != BlockDialogMode.appsOnly) ...[
                      SizedBox(height: context.space(2)),
                      _buildIconSelector(context),
                    ],
                    SizedBox(height: context.space(3)),

                    // Seletor de Sub-Aba: Aplicativos vs Sites (sem emojis)
                    Row(
                      children: [
                        Expanded(
                          child: ElevatedButton(
                            style: ElevatedButton.styleFrom(
                              backgroundColor: _groupSubTab == 0
                                  ? tokens.primary
                                  : tokens.mutedBg,
                              foregroundColor: _groupSubTab == 0
                                  ? tokens.onPrimary
                                  : tokens.text,
                              padding: EdgeInsets.symmetric(
                                horizontal: context.space(2),
                                vertical: context.space(2),
                              ),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.all(
                                  Radius.circular(tokens.radiusSm),
                                ),
                              ),
                            ),
                            onPressed: () => setState(() => _groupSubTab = 0),
                            child: Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                const Icon(Icons.apps, size: 18),
                                SizedBox(width: context.space(1)),
                                Flexible(
                                  child: Text(
                                    tr.aplicativosP0(_selectedAppKeys.length),
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                        SizedBox(width: context.space(2)),
                        Expanded(
                          child: ElevatedButton(
                            style: ElevatedButton.styleFrom(
                              backgroundColor: _groupSubTab == 1
                                  ? tokens.primary
                                  : tokens.mutedBg,
                              foregroundColor: _groupSubTab == 1
                                  ? tokens.onPrimary
                                  : tokens.text,
                              padding: EdgeInsets.symmetric(
                                horizontal: context.space(2),
                                vertical: context.space(2),
                              ),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.all(
                                  Radius.circular(tokens.radiusSm),
                                ),
                              ),
                            ),
                            onPressed: () => setState(() => _groupSubTab = 1),
                            child: Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                const Icon(Icons.public, size: 18),
                                SizedBox(width: context.space(1)),
                                Flexible(
                                  child: Text(
                                    tr.sitesEPalavrasP0(_siteGroupItems.length),
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                        if (widget.isWhitelist) ...[
                          SizedBox(width: context.space(2)),
                          Expanded(
                            child: ElevatedButton(
                              style: ElevatedButton.styleFrom(
                                backgroundColor: _groupSubTab == 2
                                    ? tokens.primary
                                    : tokens.mutedBg,
                                foregroundColor: _groupSubTab == 2
                                    ? tokens.onPrimary
                                    : tokens.text,
                                padding: EdgeInsets.symmetric(
                                  horizontal: context.space(2),
                                  vertical: context.space(2),
                                ),
                                shape: RoundedRectangleBorder(
                                  borderRadius: BorderRadius.all(
                                    Radius.circular(tokens.radiusSm),
                                  ),
                                ),
                              ),
                              onPressed: () => setState(() => _groupSubTab = 2),
                              child: Row(
                                mainAxisAlignment: MainAxisAlignment.center,
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const Icon(Icons.smart_display, size: 18),
                                  SizedBox(width: context.space(1)),
                                  Flexible(
                                    child: Text(
                                      tr.youtubeP0(_ytTypes.length),
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                    SizedBox(height: context.space(2)),

                    // Conteúdo da Sub-Aba
                    _groupSubTab == 0
                        ? _buildAppsSection(
                            availableHeight: bodyConstraints.maxHeight,
                          )
                        : (_groupSubTab == 2 && widget.isWhitelist
                              ? _buildYoutubeTypesSection()
                              : _buildSitesSection()),
                  ],
                ),
              );
            },
          ),
        ),

        SizedBox(height: context.space(2)),

        // Barra inferior com resumo e botão de avançar
        Container(
          padding: EdgeInsets.symmetric(
            horizontal: context.space(3),
            vertical: context.space(2),
          ),
          decoration: BoxDecoration(
            color: tokens.mutedBg,
            borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
            border: Border.all(color: tokens.border),
          ),
          child: Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Icon(Icons.layers, size: 18, color: tokens.accent),
                  SizedBox(width: context.space(2)),
                  Text(
                    tr.p0AppsP1Sites(
                      _selectedAppKeys.length,
                      _siteGroupItems.length,
                    ),
                    style: context.text.bodyMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                      color: tokens.accent,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ],
              ),
              FilledButton.icon(
                style: FilledButton.styleFrom(
                  backgroundColor: totalSelected > 0
                      ? tokens.primary
                      : tokens.mutedBg,
                  foregroundColor: totalSelected > 0
                      ? tokens.onPrimary
                      : tokens.mutedText,
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(4),
                    vertical: context.space(3),
                  ),
                ),
                icon: Icon(
                  widget.isWhitelist
                      ? Icons.check
                      : (widget.dialogMode == BlockDialogMode.appsOnly
                            ? Icons.save
                            : Icons.arrow_forward),
                  size: 18,
                ),
                label: Text(
                  widget.isWhitelist
                      ? tr.salvarListaBranca
                      : (widget.dialogMode == BlockDialogMode.appsOnly
                            ? tr.salvarAppsNoGrupo
                            : tr.avancarTempoDeTelaRegras),
                ),
                onPressed: totalSelected == 0
                    ? null
                    : (widget.isWhitelist
                          ? _saveWhitelistDirectly
                          : (widget.dialogMode == BlockDialogMode.appsOnly
                                ? _saveAppsDirectly
                                : _onUnifiedGroupContinue)),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildAppsSection({required double availableHeight}) {
    final tokens = context.tokens;
    final isCompact =
        ChronosBreakpoint.of(context) == ChronosBreakpoint.compact;
    final availableTags = _getAllAvailableTags();
    final selectedTag = availableTags.firstWhere(
      (t) => t.toLowerCase() == _selectedTagFilter.toLowerCase(),
      orElse: () => 'Todas',
    );
    if (_selectedTagFilter != selectedTag) {
      _selectedTagFilter = selectedTag;
    }
    final listHeight = math.max(
      180.0,
      availableHeight - (isCompact ? 260.0 : 210.0),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (isCompact) ...[
          TextField(
            controller: _groupSearchController,
            decoration: InputDecoration(
              hintText: tr.buscarPorNomeExecutavelOuTag,
              prefixIcon: const Icon(Icons.search),
              filled: true,
              fillColor: tokens.mutedBg,
              border: OutlineInputBorder(
                borderRadius: BorderRadius.all(
                  Radius.circular(tokens.radiusSm),
                ),
                borderSide: BorderSide.none,
              ),
              contentPadding: EdgeInsets.symmetric(
                horizontal: context.space(3),
                vertical: context.space(2),
              ),
              isDense: true,
            ),
          ),
          SizedBox(height: context.space(1)),
          Row(
            children: [
              Expanded(
                child: OutlinedButton(
                  onPressed: _selectAllApps,
                  child: Text(
                    tr.selecionarTudo,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              SizedBox(width: context.space(1)),
              Expanded(
                child: OutlinedButton(
                  onPressed: _deselectAllApps,
                  child: Text(tr.limpar, overflow: TextOverflow.ellipsis),
                ),
              ),
            ],
          ),
        ] else ...[
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _groupSearchController,
                  decoration: InputDecoration(
                    hintText: tr.buscarPorNomeExecutavelOuTag,
                    prefixIcon: const Icon(Icons.search),
                    filled: true,
                    fillColor: tokens.mutedBg,
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.all(
                        Radius.circular(tokens.radiusSm),
                      ),
                      borderSide: BorderSide.none,
                    ),
                    contentPadding: EdgeInsets.symmetric(
                      horizontal: context.space(3),
                      vertical: context.space(2),
                    ),
                    isDense: true,
                  ),
                ),
              ),
              SizedBox(width: context.space(2)),
              OutlinedButton(
                onPressed: _selectAllApps,
                child: Text(tr.selecionarTudo),
              ),
              SizedBox(width: context.space(1)),
              OutlinedButton(
                onPressed: _deselectAllApps,
                child: Text(tr.limpar),
              ),
            ],
          ),
        ],
        SizedBox(height: context.space(2)),

        // Dropdown com todas as tags disponíveis
        KeyedSubtree(
          key: const ValueKey('app_tags_filter_dropdown'),
          child: ChronosDropdownFormField<String>(
            dropdownKey: ValueKey('app_tags_dropdown_$selectedTag'),
            initialValue: selectedTag,
            isDense: true,
            isExpanded: true,
            labelText: tr.filtrarPorTag,
            prefixIcon: PhosphorIcon(
              styledPhosphorIcon(PhosphorIcons.tag, tokens.iconWeight) as dynamic,
              size: 18,
              color: tokens.mutedText,
            ),
            items: availableTags.map((tag) {
              return DropdownMenuItem<String>(
                value: tag,
                child: Text(
                  _tagLabel(tag),
                  style: context.text.bodyMedium?.copyWith(
                    color: tokens.text,
                    fontFamily: tokens.fontBody,
                  ),
                  overflow: TextOverflow.ellipsis,
                ),
              );
            }).toList(),
            onChanged: (newTag) {
              if (newTag == null) return;
              setState(() {
                _selectedTagFilter = newTag;
                _applyAppFilters();
              });
            },
          ),
        ),
        SizedBox(height: context.space(2)),

        if (_appConflictNotice != null) ...[
          _buildConflictBanner(context, _appConflictNotice!),
          SizedBox(height: context.space(2)),
        ],

        SizedBox(
          height: listHeight,
          child: _loadingApps
              ? Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      const CircularProgressIndicator(),
                      SizedBox(height: context.space(3)),
                      Text(
                        tr.carregandoAplicativosInstalados,
                        textAlign: TextAlign.center,
                        style: context.text.bodyMedium?.copyWith(
                          color: tokens.mutedText,
                        ),
                      ),
                    ],
                  ),
                )
              : _filteredGroupApps.isEmpty
              ? Center(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      if (_appsLoadError != null) ...[
                        Icon(
                          Icons.error_outline,
                          size: 28,
                          color: tokens.danger,
                        ),
                        SizedBox(height: context.space(2)),
                        Padding(
                          padding: EdgeInsets.symmetric(
                            horizontal: context.space(3),
                          ),
                          child: Text(
                            tr.erroP0(_appsLoadError!),
                            key: const ValueKey('add_block_apps_load_error'),
                            textAlign: TextAlign.center,
                            style: context.text.bodyMedium?.copyWith(
                              color: tokens.danger,
                            ),
                          ),
                        ),
                        SizedBox(height: context.space(2)),
                        FilledButton.tonalIcon(
                          icon: const Icon(Icons.refresh, size: 16),
                          label: Text(tr.tentarNovamente),
                          onPressed: _loadInstalledApps,
                        ),
                      ] else if (widget.installedAppsLoader != null && _installedApps.isEmpty) ...[
                        Padding(
                          padding: EdgeInsets.symmetric(horizontal: context.space(3)),
                          child: Text(
                            tr.appsDoFilhoAindaNaoRecebidos,
                            textAlign: TextAlign.center,
                            style: context.text.bodyMedium?.copyWith(
                              color: tokens.mutedText,
                            ),
                          ),
                        ),
                        SizedBox(height: context.space(2)),
                        FilledButton.tonalIcon(
                          icon: const Icon(Icons.refresh, size: 16),
                          label: Text(tr.tentarNovamente),
                          onPressed: _loadInstalledApps,
                        ),
                      ] else ...[
                        Text(
                          tr.nenhumAplicativoEncontradoParaOFiltro,
                          textAlign: TextAlign.center,
                          style: context.text.bodyMedium?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        SizedBox(height: context.space(2)),
                        FilledButton.tonalIcon(
                          icon: const Icon(Icons.refresh, size: 16),
                          label: Text(tr.limparFiltroDeTag),
                          onPressed: () {
                            setState(() {
                              _selectedTagFilter = 'Todas';
                              _groupSearchController.clear();
                              _applyAppFilters();
                            });
                          },
                        ),
                      ],
                    ],
                  ),
                )
              : ListView.builder(
                  itemCount: _filteredGroupApps.length,
                  itemBuilder: (context, index) {
                    final app = _filteredGroupApps[index];
                    final key = _appUniqueKey(app);
                    final isLocked = _isAppLocked(app);
                    final isSelected =
                        isLocked || _selectedAppKeys.contains(key);
                    final appTags = _getAppTags(app);
                    return CheckboxListTile(
                      value: isSelected,
                      activeColor: isLocked ? tokens.accent : tokens.primary,
                      secondary: Opacity(
                        opacity: isLocked ? 0.6 : 1.0,
                        child: _buildAppIcon(context, app, size: 32),
                      ),
                      title: Row(
                        children: [
                          Expanded(
                            child: Text(
                              app.name,
                              style: context.text.bodyMedium?.copyWith(
                                fontWeight: FontWeight.bold,
                                color: isLocked
                                    ? tokens.mutedText
                                    : tokens.text,
                              ),
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          if (isLocked) ...[
                            SizedBox(width: context.space(1)),
                            Container(
                              padding: EdgeInsets.symmetric(
                                horizontal: context.space(1),
                                vertical: context.space(1) / 2,
                              ),
                              decoration: BoxDecoration(
                                color: tokens.accent.withValues(alpha: 0.14),
                                borderRadius: BorderRadius.all(
                                  Radius.circular(tokens.radiusSm),
                                ),
                                border: Border.all(
                                  color: tokens.accent.withValues(alpha: 0.4),
                                ),
                              ),
                              child: Text(
                                tr.jaNoGrupo,
                                style: context.text.labelSmall?.copyWith(
                                  fontWeight: FontWeight.w700,
                                  color: tokens.accent,
                                ),
                              ),
                            ),
                          ],
                          SizedBox(width: context.space(1)),
                          InkWell(
                            borderRadius: BorderRadius.all(
                              Radius.circular(tokens.radiusSm),
                            ),
                            onTap: () => _showAddCustomTagDialog(app),
                            child: Container(
                              padding: EdgeInsets.symmetric(
                                horizontal: context.space(1),
                                vertical: context.space(1) / 2,
                              ),
                              decoration: BoxDecoration(
                                color: tokens.mutedBg,
                                borderRadius: BorderRadius.all(
                                  Radius.circular(tokens.radiusSm),
                                ),
                                border: Border.all(color: tokens.border),
                              ),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Icon(
                                    Icons.local_offer_outlined,
                                    size: 11,
                                    color: tokens.accent,
                                  ),
                                  SizedBox(width: context.space(1) / 2),
                                  Text(
                                    tr.tag,
                                    style: context.text.labelSmall?.copyWith(
                                      color: tokens.accent,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                          ),
                        ],
                      ),
                      subtitle: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            app.exec,
                            style: context.text.labelSmall?.copyWith(
                              color: tokens.mutedText,
                            ),
                          ),
                          if (appTags.isNotEmpty) ...[
                            SizedBox(height: context.space(1)),
                            Wrap(
                              spacing: 4,
                              runSpacing: 4,
                              children: appTags.map((t) {
                                return Container(
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 6,
                                    vertical: 1,
                                  ),
                                  decoration: BoxDecoration(
                                    color: tokens.primary.withValues(
                                      alpha: 0.15,
                                    ),
                                    borderRadius: BorderRadius.all(
                                      Radius.circular(tokens.radiusSm),
                                    ),
                                    border: Border.all(
                                      color: tokens.primary.withValues(
                                        alpha: 0.4,
                                      ),
                                    ),
                                  ),
                                  child: Text(
                                    t,
                                    style: context.text.labelSmall?.copyWith(
                                      color: tokens.primary,
                                      fontWeight: FontWeight.w600,
                                    ),
                                  ),
                                );
                              }).toList(),
                            ),
                          ],
                        ],
                      ),
                      onChanged: isLocked
                          ? null
                          : (val) {
                              setState(() {
                                if (val == true) {
                                  final conflict = _findAppDayConflict(
                                    app,
                                    _selectedDays,
                                  );
                                  if (conflict != null) {
                                    _appConflictNotice = conflict;
                                    return;
                                  }
                                  _appConflictNotice = null;
                                  _selectedAppKeys.add(key);
                                  _selectedAppObjects[key] = app;
                                } else {
                                  _appConflictNotice = null;
                                  _selectedAppKeys.remove(key);
                                  _selectedAppObjects.remove(key);
                                }
                              });
                            },
                    );
                  },
                ),
        ),
      ],
    );
  }

  /// Lista Branca: tipos de vídeo do YouTube que não descontam tempo (com teto opcional).
  Widget _buildYoutubeTypesSection() {
    final tokens = context.tokens;
    final types = getYoutubeContentTypes();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.only(bottom: context.space(2)),
          child: Text(
            tr.videosDessesTiposNaoDescontamO,
            style: context.text.bodyMedium?.copyWith(
              color: tokens.mutedText,
              height: 1.4,
            ),
          ),
        ),
        for (final t in types)
          Container(
            margin: EdgeInsets.only(bottom: context.space(2)),
            padding: EdgeInsets.symmetric(
              horizontal: context.space(2),
              vertical: context.space(1),
            ),
            decoration: BoxDecoration(
              color: tokens.mutedBg,
              borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
              border: Border.all(
                color: _ytTypes.containsKey(t.id)
                    ? tokens.danger
                    : tokens.border,
              ),
            ),
            child: Row(
              children: [
                Checkbox(
                  value: _ytTypes.containsKey(t.id),
                  onChanged: (v) => setState(() {
                    if (v == true) {
                      _ytTypes[t.id] = null;
                    } else {
                      _ytTypes.remove(t.id);
                    }
                  }),
                ),
                Expanded(child: Text(t.label, style: context.text.bodyMedium)),
                if (_ytTypes.containsKey(t.id))
                  SizedBox(
                    width: 150,
                    child: TextFormField(
                      key: ValueKey('cap_${t.id}'),
                      initialValue: _ytTypes[t.id]?.toString() ?? '',
                      keyboardType: TextInputType.number,
                      decoration: InputDecoration(
                        isDense: true,
                        labelText: tr.tetoMinDia,
                        hintText: tr.semTeto,
                      ),
                      onChanged: (v) {
                        final n = int.tryParse(v.trim());
                        setState(
                          () =>
                              _ytTypes[t.id] = (n != null && n > 0) ? n : null,
                        );
                      },
                    ),
                  ),
              ],
            ),
          ),
      ],
    );
  }

  Widget _buildSitesSection() {
    final tokens = context.tokens;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(
              child: TextField(
                controller: _siteInputController,
                minLines: 1,
                maxLines: 4,
                keyboardType: TextInputType.text,
                textInputAction: TextInputAction.done,
                onChanged: (_) {
                  if (_duplicateSiteNotice != null) {
                    setState(() => _duplicateSiteNotice = null);
                  }
                },
                decoration: InputDecoration(
                  hintText: tr.digiteDominioOuPalavraChaveEx,
                  prefixIcon: Icon(Icons.add_link, color: tokens.accent),
                  filled: true,
                  fillColor: tokens.mutedBg,
                  border: OutlineInputBorder(
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusSm),
                    ),
                  ),
                  isDense: true,
                ),
                onSubmitted: _addSiteItem,
              ),
            ),
            SizedBox(width: context.space(2)),
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: tokens.primary,
                foregroundColor: tokens.onPrimary,
                padding: EdgeInsets.symmetric(
                  vertical: context.space(3),
                  horizontal: context.space(3),
                ),
              ),
              icon: const Icon(Icons.add),
              label: Text(tr.adicionar),
              onPressed: () => _addSiteItem(_siteInputController.text),
            ),
          ],
        ),
        if (_duplicateSiteNotice != null) ...[
          SizedBox(height: context.space(2)),
          Text(
            _duplicateSiteNotice!,
            style: context.text.bodySmall?.copyWith(
              color: tokens.warning,
              fontWeight: FontWeight.w600,
            ),
          ),
        ],
        SizedBox(height: context.space(3)),
        Container(
          padding: EdgeInsets.all(context.space(3)),
          decoration: BoxDecoration(
            color: tokens.mutedBg,
            borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
            border: Border.all(color: tokens.border),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  Expanded(
                    child: Text(
                      tr.sitesEPalavrasChaveAdicionadosP0(
                        _siteGroupItems.length,
                      ),
                      style: context.text.bodyMedium?.copyWith(
                        fontWeight: FontWeight.bold,
                        color: tokens.primary,
                      ),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (_siteGroupItems.any((item) => !_isSiteLocked(item)))
                    TextButton(
                      onPressed: () => setState(() {
                        _duplicateSiteNotice = null;
                        _siteGroupItems.removeWhere(
                          (item) => !_isSiteLocked(item),
                        );
                      }),
                      child: Text(
                        widget.dialogMode == BlockDialogMode.appsOnly &&
                                _lockedSiteItems.isNotEmpty
                            ? tr.limparNovos
                            : tr.limparTodos,
                        style: context.text.bodySmall?.copyWith(
                          color: tokens.danger,
                        ),
                      ),
                    ),
                ],
              ),
              SizedBox(height: context.space(1)),
              if (_siteGroupItems.isEmpty)
                Padding(
                  padding: EdgeInsets.symmetric(vertical: context.space(2)),
                  child: Text(
                    tr.nenhumSiteOuPalavraChaveAdicionado,
                    style: context.text.bodySmall?.copyWith(
                      color: tokens.mutedText,
                    ),
                  ),
                )
              else if (_siteGroupItems.length > 50)
                SizedBox(
                  height: 220,
                  child: ListView.builder(
                    itemCount: _siteGroupItems.length,
                    itemExtent: 36,
                    itemBuilder: (context, index) {
                      final item = _siteGroupItems[index];
                      final isLocked = _isSiteLocked(item);
                      return Row(
                        children: [
                          if (isLocked) ...[
                            Icon(
                              Icons.lock_outline,
                              size: 14,
                              color: tokens.accent,
                            ),
                            SizedBox(width: context.space(1)),
                          ],
                          Expanded(
                            child: Text(
                              isLocked ? tr.p0JaNoGrupo(item) : item,
                              style: context.text.bodySmall?.copyWith(
                                color: tokens.text,
                              ),
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          if (!isLocked)
                            IconButton(
                              icon: Icon(
                                Icons.close,
                                size: 16,
                                color: tokens.mutedText,
                              ),
                              padding: EdgeInsets.zero,
                              constraints: const BoxConstraints(
                                minWidth: 28,
                                minHeight: 28,
                              ),
                              onPressed: () =>
                                  setState(() => _siteGroupItems.remove(item)),
                            ),
                        ],
                      );
                    },
                  ),
                )
              else
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: _siteGroupItems.map((item) {
                    final isLocked = _isSiteLocked(item);
                    return Chip(
                      backgroundColor: isLocked
                          ? tokens.accent.withValues(alpha: 0.2)
                          : tokens.mutedBg,
                      side: isLocked
                          ? BorderSide(
                              color: tokens.accent.withValues(alpha: 0.45),
                            )
                          : BorderSide(color: tokens.border),
                      avatar: isLocked
                          ? Icon(
                              Icons.lock_outline,
                              size: 14,
                              color: tokens.accent,
                            )
                          : null,
                      label: Text(
                        isLocked ? tr.p0JaNoGrupo(item) : item,
                        style: context.text.bodySmall?.copyWith(
                          color: tokens.text,
                        ),
                      ),
                      deleteIcon: isLocked
                          ? null
                          : Icon(
                              Icons.close,
                              size: 16,
                              color: tokens.mutedText,
                            ),
                      onDeleted: isLocked
                          ? null
                          : () => setState(() => _siteGroupItems.remove(item)),
                    );
                  }).toList(),
                ),
            ],
          ),
        ),
      ],
    );
  }

  // ETAPA 1: Definir Tempo de Tela com Relógio Digital, Janela de Horário e Notificações
  Widget _buildStepQuotaAndConfirm() {
    final tokens = context.tokens;

    return Column(
      key: const ValueKey('step_quota_confirm'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            if (widget.dialogMode != BlockDialogMode.timeOnly) ...[
              IconButton(
                icon: const Icon(Icons.arrow_back),
                onPressed: () => setState(() => _step = 0),
              ),
              SizedBox(width: context.space(2)),
            ],
            Expanded(
              child: Text(
                widget.dialogMode == BlockDialogMode.timeOnly
                    ? tr.editarTempoDeBloqueioP0(_selectedName)
                    : tr.tempoDeTelaP0(_selectedName),
                style: context.text.titleMedium?.copyWith(
                  fontWeight: FontWeight.bold,
                ),
                overflow: TextOverflow.ellipsis,
              ),
            ),
            IconButton(
              icon: Icon(Icons.close, color: tokens.mutedText),
              onPressed: () => Navigator.pop(context),
            ),
          ],
        ),
        SizedBox(height: context.space(2)),
        Expanded(
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Container(
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.accent.withValues(alpha: 0.12),
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusSm),
                    ),
                    border: Border.all(
                      color: tokens.accent.withValues(alpha: 0.4),
                    ),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        mainAxisAlignment: MainAxisAlignment.spaceBetween,
                        children: [
                          Expanded(
                            child: Text(
                              tr.sessaoP0(_selectedName),
                              style: context.text.titleSmall?.copyWith(
                                fontWeight: FontWeight.bold,
                              ),
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          Container(
                            padding: EdgeInsets.symmetric(
                              horizontal: context.space(2),
                              vertical: context.space(1) / 2,
                            ),
                            decoration: BoxDecoration(
                              color: tokens.accent.withValues(alpha: 0.2),
                              borderRadius: BorderRadius.all(
                                Radius.circular(tokens.radiusSm),
                              ),
                            ),
                            child: Text(
                              tr.grupoDeFocoUnificado,
                              style: context.text.labelSmall?.copyWith(
                                color: tokens.accent,
                                fontWeight: FontWeight.bold,
                              ),
                            ),
                          ),
                        ],
                      ),
                      SizedBox(height: context.space(1)),
                      Text(
                        tr.p0AplicativosEP1SitesInclusos(
                          _selectedAppKeys.length,
                          _siteGroupItems.length,
                        ),
                        style: context.text.bodySmall?.copyWith(
                          color: tokens.accent,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                      SizedBox(height: context.space(1)),
                      Text(
                        tr.todosOsAplicativosESitesDesta,
                        style: context.text.labelSmall?.copyWith(
                          color: tokens.mutedText,
                        ),
                      ),
                    ],
                  ),
                ),

                SizedBox(height: context.space(4)),
                Row(
                  children: [
                    Icon(Icons.schedule, size: 18, color: tokens.accent),
                    SizedBox(width: context.space(2)),
                    Expanded(
                      child: Text(
                        tr.limiteDeTempoDeTelaRelogio,
                        style: context.text.titleSmall?.copyWith(
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                    ),
                  ],
                ),
                SizedBox(height: context.space(2)),

                // Painel de Relógio Digital Interativo
                Container(
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(4),
                    vertical: context.space(3),
                  ),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusMd),
                    ),
                    border: Border.all(
                      color: _isCompletelyBlocked
                          ? tokens.danger.withValues(alpha: 0.5)
                          : tokens.accent.withValues(alpha: 0.4),
                      width: 1.5,
                    ),
                  ),
                  child: Column(
                    children: [
                      Text(
                        _isCompletelyBlocked
                            ? tr.bloqueioTotal2
                            : _formatDigitalTime(_quotaMinutes),
                        style:
                            (_isCompletelyBlocked
                                    ? context.text.headlineSmall
                                    : context.text.displaySmall)
                                ?.copyWith(
                                  fontWeight: FontWeight.w900,
                                  fontFamily: tokens.fontMono,
                                  letterSpacing: _isCompletelyBlocked ? 2 : 4,
                                  color: _isCompletelyBlocked
                                      ? tokens.danger
                                      : tokens.accent,
                                ),
                      ),
                      Text(
                        _isCompletelyBlocked
                            ? tr.nenhumAcessoPermitidoDuranteODia
                            : tr.p0DeUsoPermitido(
                                _formatReadableTime(_quotaMinutes),
                              ),
                        style: context.text.bodySmall?.copyWith(
                          color: _isCompletelyBlocked
                              ? tokens.danger
                              : tokens.mutedText,
                        ),
                      ),
                      SizedBox(height: context.space(3)),

                      // Seletor de Tambor (Cupertino Wheel Picker)
                      if (!_isCompletelyBlocked) ...[
                        SizedBox(
                          height: 120,
                          child: CupertinoTheme(
                            data: CupertinoThemeData(
                              brightness: Theme.of(context).brightness,
                              textTheme: CupertinoTextThemeData(
                                pickerTextStyle:
                                    (context.text.titleLarge ??
                                            const TextStyle())
                                        .copyWith(
                                          color: tokens.text,
                                          fontFamily: tokens.fontMono,
                                        ),
                              ),
                            ),
                            child: Row(
                              mainAxisAlignment: MainAxisAlignment.center,
                              children: [
                                // Tambor de Horas (0 a 23 horas)
                                SizedBox(
                                  width: 90,
                                  child: ChronosWheelPicker(
                                    width: 90,
                                    itemCount: 24,
                                    initialIndex: (_quotaMinutes ~/ 60).clamp(0, 23),
                                    label: (i) => '$i h',
                                    onChanged: (h) {
                                      setState(() {
                                        final m = _quotaMinutes % 60;
                                        _quotaMinutes = (h * 60 + m).clamp(
                                          1,
                                          1439,
                                        );
                                      });
                                    },
                                  ),
                                ),
                                Text(
                                  ':',
                                  style: context.text.titleLarge?.copyWith(
                                    fontWeight: FontWeight.bold,
                                    color: tokens.accent,
                                  ),
                                ),
                                // Tambor de Minutos (0 a 55 min em passos de 5)
                                SizedBox(
                                  width: 90,
                                  child: ChronosWheelPicker(
                                    width: 90,
                                    itemCount: 12,
                                    initialIndex: (_quotaMinutes % 60) ~/ 5,
                                    label: (i) => '${i * 5} m',
                                    onChanged: (idx) {
                                      setState(() {
                                        final h = _quotaMinutes ~/ 60;
                                        final m = idx * 5;
                                        _quotaMinutes = (h * 60 + m).clamp(
                                          1,
                                          1439,
                                        );
                                      });
                                    },
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ],

                      SizedBox(height: context.space(2)),
                      CheckboxListTile(
                        title: Text(
                          tr.bloquearTotalmente0MinDeTempo,
                          style: context.text.bodyMedium,
                        ),
                        subtitle: Text(
                          tr.impedeQualquerInicializacaoDoGrupoImediatamente,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        value: _isCompletelyBlocked,
                        activeColor: tokens.danger,
                        contentPadding: EdgeInsets.zero,
                        onChanged: (val) => setState(() {
                          _isCompletelyBlocked = val ?? false;
                          if (!_isCompletelyBlocked && _quotaMinutes <= 0) {
                            _quotaMinutes = 60;
                          }
                        }),
                      ),
                    ],
                  ),
                ),

                SizedBox(height: context.space(4)),

                // Finais de Semana Personalizados
                SwitchListTile(
                  title: Text(
                    tr.tempoDeTelaDiferenciadoNoFinal,
                    style: context.text.bodyMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                  subtitle: Text(
                    tr.permiteConfigurarMaisTempoParaSabado,
                    style: context.text.bodySmall?.copyWith(
                      color: tokens.mutedText,
                    ),
                  ),
                  value: _customWeekendQuota,
                  activeThumbColor: tokens.accent,
                  contentPadding: EdgeInsets.zero,
                  onChanged: (val) => setState(() => _customWeekendQuota = val),
                ),
                if (_customWeekendQuota) ...[
                  Container(
                    padding: EdgeInsets.symmetric(
                      horizontal: context.space(3),
                      vertical: context.space(2),
                    ),
                    decoration: BoxDecoration(
                      color: tokens.mutedBg,
                      borderRadius: BorderRadius.all(
                        Radius.circular(tokens.radiusSm),
                      ),
                    ),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Expanded(
                          child: Text(
                            tr.tempoFimDeSemanaP0(
                              _formatReadableTime(_weekendQuotaMinutes),
                            ),
                            style: context.text.bodySmall,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        SizedBox(
                          width: 140,
                          child: Slider(
                            value: _weekendQuotaMinutes.toDouble(),
                            min: 15,
                            max: 480,
                            divisions: 31,
                            activeColor: tokens.accent,
                            onChanged: (v) => setState(
                              () => _weekendQuotaMinutes = v.toInt(),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],

                // Feriados (prioridade: feriado > fim de semana > dia útil)
                SwitchListTile(
                  title: Text(
                    tr.tempoDeTelaDiferenciadoEmFeriados,
                    style: context.text.bodyMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                    ),
                  ),
                  subtitle: Text(
                    tr.valeNosFeriadosNacionaisENas(
                      _todayHolidaySafe() != null
                          ? tr.hojeP0('${_todayHolidaySafe()}')
                          : '',
                    ),
                    style: context.text.bodySmall?.copyWith(
                      color: tokens.mutedText,
                    ),
                  ),
                  value: _customHolidayQuota,
                  activeThumbColor: tokens.warning,
                  contentPadding: EdgeInsets.zero,
                  onChanged: (val) => setState(() => _customHolidayQuota = val),
                ),
                if (_customHolidayQuota) ...[
                  Container(
                    padding: EdgeInsets.symmetric(
                      horizontal: context.space(3),
                      vertical: context.space(2),
                    ),
                    decoration: BoxDecoration(
                      color: tokens.mutedBg,
                      borderRadius: BorderRadius.all(
                        Radius.circular(tokens.radiusSm),
                      ),
                    ),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Expanded(
                          child: Text(
                            tr.tempoEmFeriadosP0(
                              _formatReadableTime(_holidayQuotaMinutes),
                            ),
                            style: context.text.bodySmall,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        SizedBox(
                          width: 140,
                          child: Slider(
                            value: _holidayQuotaMinutes.toDouble(),
                            min: 15,
                            max: 720,
                            divisions: 47,
                            activeColor: tokens.warning,
                            onChanged: (v) => setState(
                              () => _holidayQuotaMinutes = v.toInt(),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],

                SizedBox(height: context.space(4)),
                Wrap(
                  alignment: WrapAlignment.spaceBetween,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: context.space(2),
                  runSpacing: context.space(1),
                  children: [
                    Text(
                      tr.diasDaSemanaAtivos,
                      style: context.text.bodyMedium?.copyWith(
                        fontWeight: FontWeight.bold,
                      ),
                    ),
                    Wrap(
                      spacing: 4,
                      children: [
                        ChoiceChip(
                          label: Text(tr.todos, style: context.text.labelSmall),
                          selected: _daysPreset == 'ALL',
                          onSelected: (_) => _setPreset('ALL'),
                        ),
                        ChoiceChip(
                          label: Text(
                            tr.diasUteis,
                            style: context.text.labelSmall,
                          ),
                          selected: _daysPreset == 'WEEKDAYS',
                          onSelected: (_) => _setPreset('WEEKDAYS'),
                        ),
                        ChoiceChip(
                          label: Text(
                            tr.finsDeSemana,
                            style: context.text.labelSmall,
                          ),
                          selected: _daysPreset == 'WEEKENDS',
                          onSelected: (_) => _setPreset('WEEKENDS'),
                        ),
                      ],
                    ),
                  ],
                ),
                SizedBox(height: context.space(2)),

                // Botões de Dias Compactos e Retangulares
                Row(
                  children: [
                    _buildDayRectangle(1, tr.seg),
                    _buildDayRectangle(2, tr.ter),
                    _buildDayRectangle(3, tr.qua),
                    _buildDayRectangle(4, tr.qui),
                    _buildDayRectangle(5, tr.sex),
                    _buildDayRectangle(6, tr.sab),
                    _buildDayRectangle(7, tr.dom),
                  ],
                ),

                SizedBox(height: context.space(4)),

                // JANELA DE HORÁRIO (Time Window)
                Container(
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusSm),
                    ),
                    border: Border.all(
                      color: _timeWindowEnabled
                          ? tokens.warning.withValues(alpha: 0.4)
                          : tokens.border,
                    ),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SwitchListTile(
                        title: Text(
                          tr.bloqueioPorJanelaDeHorario,
                          style: context.text.bodyMedium?.copyWith(
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        subtitle: Text(
                          tr.bloqueiaOGrupoDentroDeUm,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        value: _timeWindowEnabled,
                        activeThumbColor: tokens.warning,
                        contentPadding: EdgeInsets.zero,
                        onChanged: (val) =>
                            setState(() => _timeWindowEnabled = val),
                      ),
                      if (_timeWindowEnabled) ...[
                        Divider(color: tokens.border),
                        SizedBox(height: context.space(1)),
                        Row(
                          mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                          children: [
                            OutlinedButton.icon(
                              icon: Icon(
                                Icons.access_time,
                                size: 16,
                                color: tokens.warning,
                              ),
                              label: Text(
                                tr.inicioP0(_formatTimeOfDay(_timeWindowStart)),
                              ),
                              onPressed: () => _pickTime(isStart: true),
                            ),
                            Icon(
                              Icons.arrow_forward,
                              size: 16,
                              color: tokens.mutedText,
                            ),
                            OutlinedButton.icon(
                              icon: Icon(
                                Icons.access_time_filled,
                                size: 16,
                                color: tokens.warning,
                              ),
                              label: Text(
                                tr.fimP0(_formatTimeOfDay(_timeWindowEnd)),
                              ),
                              onPressed: () => _pickTime(isStart: false),
                            ),
                          ],
                        ),
                        SizedBox(height: context.space(2)),
                        Wrap(
                          crossAxisAlignment: WrapCrossAlignment.center,
                          spacing: context.space(2),
                          runSpacing: context.space(1),
                          children: [
                            Text(
                              tr.modo,
                              style: context.text.bodySmall?.copyWith(
                                color: tokens.mutedText,
                              ),
                            ),
                            ChoiceChip(
                              label: Text(tr.bloquearDentro),
                              selected: _timeWindowMode == 'BLOCK_INSIDE',
                              onSelected: (_) => setState(
                                () => _timeWindowMode = 'BLOCK_INSIDE',
                              ),
                            ),
                            ChoiceChip(
                              label: Text(tr.permitirSomenteDentro),
                              selected: _timeWindowMode == 'ALLOW_INSIDE',
                              onSelected: (_) => setState(
                                () => _timeWindowMode = 'ALLOW_INSIDE',
                              ),
                            ),
                          ],
                        ),
                      ],
                    ],
                  ),
                ),

                SizedBox(height: context.space(4)),

                // RESPIRO ANTES DE ABRIR (0, 5, 10, 20, 30s)
                Container(
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusSm),
                    ),
                    border: Border.all(
                      color: _breathSeconds > 0
                          ? tokens.warning.withValues(alpha: 0.45)
                          : tokens.border,
                    ),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        tr.respiroAntesDeAbrir,
                        style: context.text.bodyMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                      SizedBox(height: context.space(1)),
                      Text(
                        tr.respiroAntesDeAbrirDesc,
                        style: context.text.bodySmall?.copyWith(
                          color: tokens.mutedText,
                        ),
                      ),
                      SizedBox(height: context.space(2)),
                      Wrap(
                        spacing: 8,
                        runSpacing: 6,
                        children: [0, 5, 10, 20, 30].map((secs) {
                          final lockedByAntiCheat = _antiCheatActive &&
                              widget.initialRule != null &&
                              secs < _initialBreathSeconds;
                          final label = secs == 0
                              ? tr.respiroDesligado
                              : tr.respiroSegundos(secs);
                          return ChoiceChip(
                            key: ValueKey('rule_breath_chip_$secs'),
                            label: Text(label),
                            selected: _breathSeconds == secs,
                            onSelected: lockedByAntiCheat
                                ? null
                                : (_) => setState(() => _breathSeconds = secs),
                          );
                        }).toList(),
                      ),
                      if (_antiCheatActive &&
                          widget.initialRule != null &&
                          _initialBreathSeconds > 0) ...[
                        SizedBox(height: context.space(1)),
                        Text(
                          tr.respiroAntiBurlaBloqueado,
                          style: context.text.labelSmall?.copyWith(
                            color: tokens.warning,
                          ),
                        ),
                      ],
                    ],
                  ),
                ),

                SizedBox(height: context.space(4)),

                // SISTEMA DE NOTIFICAÇÕES (Toggles Independentes)
                Container(
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.all(
                      Radius.circular(tokens.radiusSm),
                    ),
                    border: Border.all(
                      color: (_notifyRemaining || _notifyPeriodic)
                          ? tokens.accent.withValues(alpha: 0.4)
                          : tokens.border,
                    ),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SwitchListTile(
                        title: Text(
                          tr.notificacaoPorTempoRestante,
                          style: context.text.bodyMedium?.copyWith(
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        subtitle: Text(
                          tr.avisaAos155E1,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        value: _notifyRemaining,
                        activeThumbColor: tokens.accent,
                        contentPadding: EdgeInsets.zero,
                        onChanged: (val) => setState(() {
                          _notifyRemaining = val;
                          _notifyEnabled = _notifyRemaining || _notifyPeriodic;
                          _notifyMode = (_notifyRemaining && _notifyPeriodic)
                              ? 'both'
                              : (_notifyRemaining
                                    ? 'remaining'
                                    : (_notifyPeriodic ? 'periodic' : 'none'));
                        }),
                      ),
                      Divider(color: tokens.border),
                      SwitchListTile(
                        title: Text(
                          tr.notificacaoPeriodica,
                          style: context.text.bodyMedium?.copyWith(
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        subtitle: Text(
                          tr.emiteLembretesRegularesEnquantoASessao,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        value: _notifyPeriodic,
                        activeThumbColor: tokens.accent,
                        contentPadding: EdgeInsets.zero,
                        onChanged: (val) => setState(() {
                          _notifyPeriodic = val;
                          _notifyEnabled = _notifyRemaining || _notifyPeriodic;
                          _notifyMode = (_notifyRemaining && _notifyPeriodic)
                              ? 'both'
                              : (_notifyRemaining
                                    ? 'remaining'
                                    : (_notifyPeriodic ? 'periodic' : 'none'));
                        }),
                      ),
                      if (_notifyPeriodic) ...[
                        SizedBox(height: context.space(2)),
                        Text(
                          tr.intervaloDaNotificacaoPeriodica,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        SizedBox(height: context.space(1)),
                        Wrap(
                          spacing: 8,
                          runSpacing: 6,
                          children: [1, 5, 10, 15, 30, 60].map((mins) {
                            return ChoiceChip(
                              label: Text(tr.aCadaP0Min(mins)),
                              selected: _notifyIntervalMins == mins,
                              onSelected: (_) =>
                                  setState(() => _notifyIntervalMins = mins),
                            );
                          }).toList(),
                        ),
                      ],
                      Divider(color: tokens.border),
                      SwitchListTile(
                        key: const ValueKey('rule_quota_reminder_override_switch'),
                        contentPadding: EdgeInsets.zero,
                        title: Text(
                          tr.lembretesSobrescreverRegra,
                          style: context.text.bodyMedium?.copyWith(
                            fontWeight: FontWeight.bold,
                          ),
                        ),
                        subtitle: Text(
                          tr.lembretesUsarPadraoGlobal,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                        value: !_reminderUseGlobal,
                        onChanged: (custom) => setState(() {
                          _reminderUseGlobal = !custom;
                        }),
                      ),
                      if (!_reminderUseGlobal)
                        QuotaReminderEditor(
                          enabled: _reminderConfig.enabled,
                          percentThresholds: _reminderConfig.percentThresholds
                              .map((e) => e.toInt())
                              .toList(),
                          remainingMinutesEnabled:
                              _reminderConfig.remainingMinutesEnabled,
                          remainingMinutes: _reminderConfig.remainingMinutes
                              .map((e) => e.toInt())
                              .toList(),
                          onChanged: (cfg) =>
                              setState(() => _reminderConfig = cfg),
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        if (_saveConflictNotice != null) ...[
          SizedBox(height: context.space(2)),
          _buildConflictBanner(context, _saveConflictNotice!),
        ],
        if (_timeWindowInvalid) ...[
          SizedBox(height: context.space(2)),
          Text(
            tr.janelaInicioIgualFim,
            key: const ValueKey('rule_time_window_equal_warning'),
            style: context.text.bodySmall?.copyWith(color: tokens.danger),
          ),
        ],
        SizedBox(height: context.space(2)),
        FilledButton(
          key: const ValueKey('rule_save_button'),
          style: FilledButton.styleFrom(
            padding: EdgeInsets.symmetric(vertical: context.space(3)),
            backgroundColor: tokens.primary,
            foregroundColor: tokens.onPrimary,
          ),
          onPressed: _timeWindowInvalid ? null : _finish,
          child: Text(
            tr.salvarGrupoDeFoco,
            style: context.text.titleSmall?.copyWith(
              fontWeight: FontWeight.bold,
              color: tokens.onPrimary,
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildConflictBanner(BuildContext context, String message) {
    final tokens = context.tokens;
    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: context.space(3),
        vertical: context.space(2),
      ),
      decoration: BoxDecoration(
        color: tokens.danger.withValues(alpha: 0.12),
        borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
        border: Border.all(color: tokens.danger.withValues(alpha: 0.45)),
      ),
      child: Row(
        children: [
          Icon(Icons.warning_amber_rounded, color: tokens.danger, size: 18),
          SizedBox(width: context.space(2)),
          Expanded(
            child: Text(
              message,
              style: context.text.bodySmall?.copyWith(
                color: tokens.text,
                fontWeight: FontWeight.w600,
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildDayRectangle(int day, String label) {
    final tokens = context.tokens;
    final isSelected = _selectedDays.contains(day);
    return Expanded(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 2),
        child: InkWell(
          borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
          onTap: () => _toggleDay(day),
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 180),
            height: 38,
            decoration: BoxDecoration(
              color: isSelected ? tokens.accent : tokens.mutedBg,
              borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
              border: Border.all(
                color: isSelected ? tokens.accent : tokens.border,
                width: isSelected ? 1.5 : 1,
              ),
            ),
            alignment: Alignment.center,
            child: Text(
              label,
              style: context.text.bodySmall?.copyWith(
                fontWeight: FontWeight.bold,
                color: isSelected ? tokens.onPrimary : tokens.mutedText,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _RuleIconPickerDialog extends StatefulWidget {
  final String? initialIcon;
  final ValueChanged<String?> onSelected;

  const _RuleIconPickerDialog({
    required this.initialIcon,
    required this.onSelected,
  });

  @override
  State<_RuleIconPickerDialog> createState() => _RuleIconPickerDialogState();
}

class _RuleIconPickerDialogState extends State<_RuleIconPickerDialog> {
  final TextEditingController _searchCtrl = TextEditingController();
  String _selectedCategory = 'Todas';
  String _query = '';

  static const List<String> _categories = [
    'Todas',
    'Jogos',
    'Vídeo',
    'Social',
    'Mensagens',
    'Estudo',
    'Trabalho',
    'Áudio',
    'Compras',
    'Vida',
  ];

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final tr = AppLocalizations.of(context);
    final size = MediaQuery.sizeOf(context);
    final isCompact = size.width < 480;

    final filtered = kRuleIconChoices.where((choice) {
      if (_selectedCategory != 'Todas' && choice.category != _selectedCategory) {
        return false;
      }
      if (_query.isNotEmpty) {
        final q = _query.toLowerCase();
        final matchesLabel = choice.localizedLabel(tr).toLowerCase().contains(q);
        final matchesName = choice.name.toLowerCase().contains(q);
        final matchesCat = choice.category.toLowerCase().contains(q) ||
            getRuleIconCategoryLabel(choice.category, tr).toLowerCase().contains(q);
        return matchesLabel || matchesName || matchesCat;
      }
      return true;
    }).toList();

    return AlertDialog(
      title: Text(
        tr.escolherSimboloDoGrupo,
        style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
      ),
      content: SizedBox(
        width: 500,
        height: math.min(480.0, size.height * 0.70),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Search field
            TextField(
              controller: _searchCtrl,
              onChanged: (v) => setState(() => _query = v.trim()),
              decoration: InputDecoration(
                hintText: tr.buscarSimboloHint,
                prefixIcon: const ChronosIcon(ChronosGlyph.search, size: 16),
                isDense: true,
                filled: true,
                fillColor: tokens.mutedBg,
                border: OutlineInputBorder(
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  borderSide: BorderSide.none,
                ),
                contentPadding: EdgeInsets.symmetric(
                  horizontal: context.space(3),
                  vertical: context.space(2),
                ),
              ),
            ),
            SizedBox(height: context.space(2)),

            // Category filter chips
            SizedBox(
              height: 32,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: _categories.length,
                separatorBuilder: (_, _) => SizedBox(width: context.space(1)),
                itemBuilder: (ctx, idx) {
                  final cat = _categories[idx];
                  final isSelected = _selectedCategory == cat;
                  return ChoiceChip(
                    label: Text(
                      getRuleIconCategoryLabel(cat, tr),
                      style: context.text.labelSmall,
                    ),
                    selected: isSelected,
                    visualDensity: VisualDensity.compact,
                    selectedColor: tokens.primary,
                    onSelected: (_) => setState(() => _selectedCategory = cat),
                  );
                },
              ),
            ),
            SizedBox(height: context.space(2)),

            if (widget.initialIcon != null) ...[
              InkWell(
                onTap: () {
                  widget.onSelected(null);
                  Navigator.pop(context);
                },
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                child: Padding(
                  padding: EdgeInsets.symmetric(
                    horizontal: context.space(2),
                    vertical: context.space(1),
                  ),
                  child: Row(
                    children: [
                      ChronosIcon(ChronosGlyph.refresh, size: 16, color: tokens.mutedText),
                      SizedBox(width: context.space(2)),
                      Text(
                        tr.usarIconePadrao,
                        style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                      ),
                    ],
                  ),
                ),
              ),
              Divider(color: tokens.border, height: 12),
            ],

            // Icons grid
            Expanded(
              child: filtered.isEmpty
                  ? Center(
                      child: Text(
                        tr.nenhumSimboloEncontrado,
                        style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                      ),
                    )
                  : LayoutBuilder(
                      builder: (ctx, constraints) {
                        final cols = isCompact
                            ? 4
                            : (constraints.maxWidth < 420 ? 5 : 6);
                        return GridView.builder(
                          itemCount: filtered.length,
                          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                            crossAxisCount: cols,
                            mainAxisSpacing: 8,
                            crossAxisSpacing: 8,
                            childAspectRatio: 1.0,
                          ),
                          itemBuilder: (ctx, index) {
                            final item = filtered[index];
                            final isSelected = widget.initialIcon == item.name;
                            return InkWell(
                              key: ValueKey('icon_choice_${item.name}'),
                              borderRadius: BorderRadius.circular(tokens.radiusSm),
                              onTap: () {
                                widget.onSelected(item.name);
                                Navigator.pop(context);
                              },
                              child: Container(
                                decoration: BoxDecoration(
                                  color: isSelected
                                      ? tokens.primary.withValues(alpha: 0.20)
                                      : tokens.mutedBg,
                                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                                  border: Border.all(
                                    color: isSelected ? tokens.primary : tokens.border,
                                    width: isSelected ? 2 : 1,
                                  ),
                                ),
                                child: A11ySafeTooltip(
                                  message: item.localizedLabel(tr),
                                  child: Center(
                                    child: PhosphorIcon(
                                      item.iconForStyle(tokens.iconWeight),
                                      color: isSelected ? tokens.primary : tokens.text,
                                      size: 26,
                                    ),
                                  ),
                                ),
                              ),
                            );
                          },
                        );
                      },
                    ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(tr.fechar),
        ),
      ],
    );
  }
}

class _DesktopAppIconWidget extends StatefulWidget {
  final String exec;
  final double size;
  final Map<String, String> localCache;
  final bool allowGlobalCache;
  final Widget fallback;

  const _DesktopAppIconWidget({
    super.key,
    required this.exec,
    required this.size,
    required this.localCache,
    required this.allowGlobalCache,
    required this.fallback,
  });

  @override
  State<_DesktopAppIconWidget> createState() => _DesktopAppIconWidgetState();
}

class _DesktopAppIconWidgetState extends State<_DesktopAppIconWidget> {
  String? _path;
  bool _loading = false;

  @override
  void initState() {
    super.initState();
    _resolveOrLoad();
  }

  @override
  void didUpdateWidget(covariant _DesktopAppIconWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.exec != widget.exec) {
      _resolveOrLoad();
    }
  }

  void _resolveOrLoad() {
    final cached = widget.localCache[widget.exec] ??
        (widget.allowGlobalCache
            ? _AddBlockDialogState._globalDesktopAppIconPathsCache[widget.exec]
            : null);
    if (cached != null) {
      _path = cached;
      return;
    }
    _path = null;
    if (_loading) return;
    _loading = true;
    getInstalledAppIcon(exec: widget.exec).then((resolved) {
      if (!mounted) return;
      widget.localCache[widget.exec] = resolved;
      if (widget.allowGlobalCache) {
        _AddBlockDialogState._globalDesktopAppIconPathsCache[widget.exec] = resolved;
      }
      setState(() {
        _path = resolved;
        _loading = false;
      });
    }).catchError((_) {
      if (mounted) {
        setState(() => _loading = false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final p = _path;
    if (p != null && p.isNotEmpty) {
      final f = File(p);
      if (f.existsSync()) {
        final tokens = context.tokens;
        return ClipRRect(
          borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
          child: Image.file(
            f,
            width: widget.size,
            height: widget.size,
            fit: BoxFit.cover,
            errorBuilder: (_, _, _) => widget.fallback,
          ),
        );
      }
    }
    return widget.fallback;
  }
}

class _AndroidAppIconWidget extends StatefulWidget {
  final String packageName;
  final double size;
  final AndroidPlatformServices platform;
  final Map<String, Uint8List> localCache;
  final bool allowGlobalCache;
  final Widget fallback;

  const _AndroidAppIconWidget({
    super.key,
    required this.packageName,
    required this.size,
    required this.platform,
    required this.localCache,
    required this.allowGlobalCache,
    required this.fallback,
  });

  @override
  State<_AndroidAppIconWidget> createState() => _AndroidAppIconWidgetState();
}

class _AndroidAppIconWidgetState extends State<_AndroidAppIconWidget> {
  Uint8List? _bytes;
  bool _loading = false;

  @override
  void initState() {
    super.initState();
    _bytes = widget.localCache[widget.packageName] ??
        (widget.allowGlobalCache
            ? _AddBlockDialogState._globalAndroidAppIconsCache[widget.packageName]
            : null);
    if (_bytes == null) {
      _load();
    }
  }

  @override
  void didUpdateWidget(covariant _AndroidAppIconWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.packageName != widget.packageName) {
      _bytes = widget.localCache[widget.packageName] ??
          (widget.allowGlobalCache
              ? _AddBlockDialogState._globalAndroidAppIconsCache[widget.packageName]
              : null);
      if (_bytes == null) {
        _load();
      }
    }
  }

  void _load() {
    if (_loading) return;
    _loading = true;
    widget.platform
        .getAppIcon(widget.packageName, sizePx: (widget.size * 2).round())
        .then((bytes) {
      if (!mounted) return;
      if (bytes != null && bytes.isNotEmpty) {
        widget.localCache[widget.packageName] = bytes;
        if (widget.allowGlobalCache) {
          _AddBlockDialogState._globalAndroidAppIconsCache[widget.packageName] = bytes;
        }
        setState(() {
          _bytes = bytes;
          _loading = false;
        });
      } else {
        setState(() => _loading = false);
      }
    }).catchError((_) {
      if (mounted) {
        setState(() => _loading = false);
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final bytes = _bytes;
    if (bytes != null && bytes.isNotEmpty) {
      final tokens = context.tokens;
      return ClipRRect(
        borderRadius: BorderRadius.all(Radius.circular(tokens.radiusSm)),
        child: Image.memory(
          bytes,
          width: widget.size,
          height: widget.size,
          fit: BoxFit.cover,
          errorBuilder: (_, _, _) => widget.fallback,
        ),
      );
    }
    return widget.fallback;
  }
}

/// Formats a duration in minutes into a human-readable localized string.
String formatReadableTime(int totalMinutes) {
  final h = totalMinutes ~/ 60;
  final m = totalMinutes % 60;
  if (h == 0) return tr.duracaoMinutos(m);
  if (m == 0) return tr.duracaoHoras(h);
  return tr.p0HP1Min(h, m);
}
