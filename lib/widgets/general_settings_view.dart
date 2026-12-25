import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/cupertino.dart' show CupertinoTheme, CupertinoThemeData, CupertinoTextThemeData;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';

import '../main.dart' show homeTabNotifier, themeModeNotifier;
import '../platform/android_platform_services.dart';
import '../platform/platform_services.dart';
import '../services/android_enforcement_service.dart';
import '../services/browser_extension_guard.dart';
import '../services/focused_browser_policy.dart';
import '../services/self_guard.dart';
import 'appearance_section.dart';
import 'focused_browser_screen.dart';
import 'quota_reminder_editor.dart';
import '../theme/chronos_icons.dart';
import '../services/browser_extension_installer.dart';
import '../services/chronos_guard_service.dart';
import 'challenge_texts_dialog.dart';
import '../services/app_profile.dart';
import '../services/chronos_daemon_service.dart';
import '../services/notification_service.dart';
import '../services/web_block_server.dart';
import '../src/rust/api/android.dart';
import '../src/rust/api/grayscale.dart';
import '../src/rust/api/simple.dart';
import '../src/rust/api/sync.dart';
import '../src/rust/api/youtube.dart';
import '../src/rust/api/updater.dart';
import 'youtube_custom_types_dialog.dart';
import 'backup_card.dart';
import 'cloud_sync_card.dart';
import 'holidays_card.dart';
import 'adult_filter_card.dart';
import 'tamper_log_card.dart';
import 'uninstall_dialog.dart';
import 'package:path_provider/path_provider.dart' show getApplicationSupportDirectory;
import '../services/changelog.dart' show ChangelogSeenStore, loadChangelog;
import '../screens/changelog_screen.dart';
import 'anti_cheat_dialog.dart';
import 'browser_protection_panel.dart';
import 'update_dialog.dart';
import '../services/app_version.dart';
import '../theme/chronos_styles.dart';
import 'collapsible_section.dart';
import 'chronos_wheel_picker.dart';

class _LauncherSuggestionOption {
  final String value;
  final String label;
  final String? secondaryLabel;
  final String? imageUrl;

  const _LauncherSuggestionOption({required this.value, required this.label, this.secondaryLabel, this.imageUrl});
}

class GeneralSettingsView extends StatefulWidget {
  final FutureOr<void> Function() onResetOnboarding;
  final VoidCallback onSettingsChanged;

  @visibleForTesting
  final bool? isAndroidOverride;

  @visibleForTesting
  final bool? isWindowsOverride;

  @visibleForTesting
  final AndroidPlatformServices? androidPlatformOverride;

  @visibleForTesting
  final Future<ActionFeedback> Function(String pin)? verifyParentalPinOverride;

  @visibleForTesting
  final Future<Map<String, dynamic>?> Function()? loadPillSettingsOverride;

  @visibleForTesting
  final Future<void> Function(Map<String, Object?> payload)? savePillSettingsOverride;

  const GeneralSettingsView({
    super.key,
    required this.onResetOnboarding,
    required this.onSettingsChanged,
    this.isAndroidOverride,
    this.isWindowsOverride,
    this.androidPlatformOverride,
    this.verifyParentalPinOverride,
    this.loadPillSettingsOverride,
    this.savePillSettingsOverride,
  });

  @override
  State<GeneralSettingsView> createState() => _GeneralSettingsViewState();
}

/// Verifies Anti-Burla is inactive and (when in parental child mode) validates
/// the guardian PIN before allowing an onboarding/mode reset.
Future<({bool authorized, bool guardianAuthorized})> authorizeOnboardingReset(
  BuildContext context, {
  OnboardingStateDto? cachedOnboarding,
  Future<ActionFeedback> Function(String pin)? verifyPinOverride,
  VoidCallback? onAntiCheatChanged,
}) async {
  void showError(String msg) {
    if (!context.mounted) return;
    final tokens = context.tokens;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(msg, style: TextStyle(color: tokens.onDanger)),
        backgroundColor: tokens.danger,
      ),
    );
  }

  AntiCheatStateDto? antiCheat;
  try {
    antiCheat = await getAntiCheatState();
  } catch (_) {}
  if (!context.mounted) return (authorized: false, guardianAuthorized: false);

  if (antiCheat != null && antiCheat.isActive) {
    if (antiCheat.mode == 'NUKE') {
      showError(tr.resetBloqueadoNukeAtivo);
      return (authorized: false, guardianAuthorized: false);
    }
    final unlocked = await AntiCheatDialog.showUnlockChallenge(
      context,
      onStateChanged: onAntiCheatChanged ?? () {},
    );
    if (!context.mounted) return (authorized: false, guardianAuthorized: false);
    AntiCheatStateDto? postState;
    try {
      postState = await getAntiCheatState();
    } catch (_) {}
    if (!unlocked || (postState?.isActive ?? true)) {
      showError(tr.resetBloqueadoAntiBurlaAtivo);
      return (authorized: false, guardianAuthorized: false);
    }
  }

  OnboardingStateDto? onboarding = cachedOnboarding;
  try {
    onboarding = await getOnboardingState();
  } catch (_) {}
  if (!context.mounted) return (authorized: false, guardianAuthorized: false);

  final requiresGuardianPin = onboarding != null &&
      onboarding.appMode.toUpperCase() == 'PARENTAL' &&
      onboarding.deviceRole.toUpperCase() != 'PARENT';

  if (requiresGuardianPin) {
    final verified = await _showGuardianPinDialog(
      context,
      verifyPinOverride: verifyPinOverride,
    );
    if (!verified || !context.mounted) {
      return (authorized: false, guardianAuthorized: false);
    }
    try {
      final latestAc = await getAntiCheatState();
      if (latestAc.isActive) {
        showError(tr.resetBloqueadoAntiBurlaAtivo);
        return (authorized: false, guardianAuthorized: false);
      }
    } catch (_) {}
  }

  return (authorized: true, guardianAuthorized: requiresGuardianPin);
}

Future<bool> _showGuardianPinDialog(
  BuildContext context, {
  Future<ActionFeedback> Function(String pin)? verifyPinOverride,
}) async {
  final result = await showDialog<bool>(
    context: context,
    barrierDismissible: false,
    builder: (_) => _GuardianPinDialog(verifyPinOverride: verifyPinOverride),
  );
  return result == true;
}

class _GuardianPinDialog extends StatefulWidget {
  final Future<ActionFeedback> Function(String pin)? verifyPinOverride;

  const _GuardianPinDialog({this.verifyPinOverride});

  @override
  State<_GuardianPinDialog> createState() => _GuardianPinDialogState();
}

class _GuardianPinDialogState extends State<_GuardianPinDialog> {
  final TextEditingController _pinCtrl = TextEditingController();
  String? _errorText;
  bool _verifying = false;

  @override
  void dispose() {
    _pinCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (_verifying) return;
    final pin = _pinCtrl.text.trim();
    if (pin.isEmpty) {
      setState(() => _errorText = tr.parentalPinObrigatorio);
      return;
    }
    setState(() {
      _verifying = true;
      _errorText = null;
    });
    try {
      final res = await (widget.verifyPinOverride ??
          ((String p) => verifyGuardianPassword(password: p)))(pin);
      if (!mounted) return;
      if (res.success) {
        Navigator.of(context).pop(true);
        return;
      }
      setState(() {
        _verifying = false;
        _errorText = res.message.contains('Aguarde')
            ? res.message
            : tr.parentalPinIncorreto;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() {
        _verifying = false;
        _errorText = tr.parentalPinIncorreto;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return AlertDialog(
      key: const Key('guardian_pin_dialog'),
      title: Text(tr.parentalPinDialogTitulo),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 420),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              tr.parentalPinDialogDesc,
              style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
            ),
            SizedBox(height: context.space(3)),
            TextField(
              key: const Key('guardian_pin_field'),
              controller: _pinCtrl,
              obscureText: true,
              autofocus: true,
              enabled: !_verifying,
              onSubmitted: (_) => _submit(),
              decoration: InputDecoration(
                labelText: tr.parentalPinDialogLabel,
                errorText: _errorText,
                errorMaxLines: 3,
              ),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          key: const Key('guardian_pin_cancel_btn'),
          onPressed: _verifying ? null : () => Navigator.of(context).pop(false),
          child: Text(tr.cancelar),
        ),
        FilledButton(
          key: const Key('guardian_pin_confirm_btn'),
          onPressed: _verifying ? null : _submit,
          child: Text(tr.parentalPinConfirmar),
        ),
      ],
    );
  }
}

const _searchAccents = {
  'á': 'a', 'à': 'a', 'â': 'a', 'ã': 'a', 'ä': 'a', 'é': 'e', 'ê': 'e', 'è': 'e', 'ë': 'e',
  'í': 'i', 'î': 'i', 'ì': 'i', 'ï': 'i', 'ó': 'o', 'ô': 'o', 'õ': 'o', 'ò': 'o', 'ö': 'o',
  'ú': 'u', 'û': 'u', 'ù': 'u', 'ü': 'u', 'ç': 'c', 'ñ': 'n',
};

/// Lowercase without accents, so "notificacao" finds "Notificações".
String normalizeForSearch(String s) => s.toLowerCase().split('').map((c) => _searchAccents[c] ?? c).join();

/// Whether a settings section with these keywords matches [query] (every word must match).
bool settingsSectionMatches(String query, List<String> keywords) {
  final words = normalizeForSearch(query).split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
  if (words.isEmpty) return true;
  final haystack = normalizeForSearch(keywords.join(' '));
  final hayWords = haystack.split(RegExp(r'[^a-z0-9+\u4e00-\u9fff]+')).where((w) => w.isNotEmpty).toList();
  // A word matches as a substring, or by a long shared prefix (singular/plural: notificacao ~ notificacoes).
  bool wordMatches(String w) {
    if (haystack.contains(w)) return true;
    final need = w.length - 2 < 4 ? 4 : w.length - 2;
    return hayWords.any((h) {
      var i = 0;
      while (i < h.length && i < w.length && h[i] == w[i]) {
        i++;
      }
      return i >= need;
    });
  }

  return words.every(wordMatches);
}

class _GeneralSettingsViewState extends State<GeneralSettingsView>
    with WidgetsBindingObserver {
  // ---- Busca nas Configurações ----
  final TextEditingController _searchCtrl = TextEditingController();
  String _query = '';
  int _visibleSections = 0;

  Widget _section(List<String> keywords, Widget child) {
    if (!settingsSectionMatches(_query, keywords)) return const SizedBox.shrink();
    _visibleSections++;
    return Padding(padding: EdgeInsets.only(bottom: context.space(4)), child: child);
  }

  Widget _buildSearchField() {
    return TextField(
      controller: _searchCtrl,
      onChanged: (v) => setState(() => _query = v),
      decoration: InputDecoration(
        hintText: tr.configBuscarHint,
        prefixIcon: const ChronosIcon(ChronosGlyph.search, size: 18),
        suffixIcon: _query.isEmpty
            ? null
            : A11ySafeTooltip(
                message: tr.configBuscarLimpar,
                child: IconButton(
                  icon: const ChronosIcon(ChronosGlyph.close, size: 18),
                  onPressed: () => setState(() {
                    _searchCtrl.clear();
                    _query = '';
                  }),
                ),
              ),
      ),
    );
  }

  final NotificationService _notifications = NotificationService();
  List<DetectedBrowser> _browsers = [];
  Future<bool>? _dndFuture;
  Future<AndroidGrayscaleStatus?>? _androidGrayscaleStatusFuture;
  bool _verifyingAndroidGrayscale = false;

  Future<void> _verifyAndroidGrayscalePermission() async {
    if (_verifyingAndroidGrayscale) return;
    setState(() => _verifyingAndroidGrayscale = true);
    try {
      final fut = _androidPlatform.getGrayscaleStatus();
      setState(() {
        _androidGrayscaleStatusFuture = fut;
      });
      final st = await fut;
      if (!mounted) return;
      final granted = st != null &&
          (st.mode == 'daltonizer' || st.hasWriteSecureSettings || st.isDeviceOwner);
      if (granted &&
          Platform.isAndroid &&
          !Platform.environment.containsKey('FLUTTER_TEST')) {
        unawaited(AndroidEnforcementService.instance.syncGrayscaleNow());
      }
      _showSnack(
        granted
            ? tr.tonsDeCinzaAndroidPermissaoAtiva
            : tr.tonsDeCinzaAndroidPermissaoPendente,
        granted,
      );
    } finally {
      if (mounted) {
        setState(() => _verifyingAndroidGrayscale = false);
      }
    }
  }
  AntiCheatStateDto? _antiCheatState;
  OnboardingStateDto? _onboardingState;
  ChronosGuardStatus? _guardStatus;
  FocusFiltersDto? _focusFilters;
  GrayscaleConfigDto? _grayscaleConfig;
  static bool _rememberedWindDownOn = false;
  // Desktop pill sliders while being dragged (saved on release).
  double? _pillAlphaDrag;
  double? _pillScaleDrag;
  bool _pillAutoHideFullscreen = true;
  bool _pillHideWhenAppOpen = false;
  bool _loading = true;
  // After the first load, reloads keep the content (and its scroll position) on screen.
  bool _loadedOnce = false;
  bool _installingExtensions = false;
  bool _removingExtensions = false;
  bool _extensionsRemovedByUser = false;

  final TextEditingController _launcherTagCtrl = TextEditingController();
  final TextEditingController _launcherNameCtrl = TextEditingController();
  String _primaryLanguage = 'pt-BR';
  Map<String, String> _tagDisplayMap = const {};
  List<SteamTagSuggestionDto> _popularTagItems = const [];
  List<SteamTagSuggestionDto> _tagAutocomplete = const [];
  List<SteamGameSuggestionDto> _gameAutocomplete = const [];
  bool _loadingTagAutocomplete = false;
  bool _loadingGameAutocomplete = false;
  Timer? _tagDebounce;
  Timer? _gameDebounce;
  Timer? _nukeExpiryTimer;
  bool _disposed = false;
  List<LauncherGameDto> _installedGames = const [];
  bool _loadingGames = false;
  bool _gamesExpanded = false;
  bool _configuringLauncherProxy = false;
  String? _androidApiToken;
  bool _showAndroidToken = false;
  bool _loadingAndroidToken = false;
  int _globalBreathSeconds = 0;
  QuotaReminderConfigDto? _globalQuotaReminders;
  FocusDndStatusDto? _focusDndStatus;
  TzStatusDto? _tzStatus;
  bool _savingTz = false;

  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;
  bool get _isWindows => widget.isWindowsOverride ?? Platform.isWindows;
  bool get _isLinux => !_isAndroid && !_isWindows && Platform.isLinux;
  AndroidPlatformServices get _androidPlatform =>
      widget.androidPlatformOverride ?? AndroidPlatformServices();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    homeTabNotifier.addListener(_onHomeTabChanged);
    antiCheatStateRevision.addListener(_onExternalAntiCheatChanged);
    ChronosDaemonEvents.instance.revision.addListener(_onExternalDaemonChanged);
    _loadAll();
    getAntiCheatState().then(_scheduleNukeRefresh).catchError((_) {});
    _checkChangelogUnseen();
  }

  // CHANGELOG-TAB: ponto de aviso no item "Novidades" depois de uma atualização (some ao abrir).
  bool _changelogUnseen = false;

  Future<ChangelogSeenStore> _changelogStore() async => ChangelogSeenStore(await getApplicationSupportDirectory());

  Future<void> _checkChangelogUnseen() async {
    try {
      final unseen = await (await _changelogStore()).shouldNotify(appVersion);
      if (mounted && unseen != _changelogUnseen) setState(() => _changelogUnseen = unseen);
    } catch (_) {}
  }

  Future<void> _openChangelog() async {
    final entries = await loadChangelog();
    if (!mounted) return;
    try {
      await (await _changelogStore()).markSeen(appVersion);
    } catch (_) {}
    if (mounted) setState(() => _changelogUnseen = false);
    if (!mounted) return;
    await Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (_) => ChangelogScreen(entries: entries, currentVersion: appVersion),
    ));
  }

  @override
  void dispose() {
    _searchCtrl.dispose();
    _disposed = true;
    WidgetsBinding.instance.removeObserver(this);
    homeTabNotifier.removeListener(_onHomeTabChanged);
    ChronosDaemonEvents.instance.revision.removeListener(_onExternalDaemonChanged);
    antiCheatStateRevision.removeListener(_onExternalAntiCheatChanged);
    _nukeExpiryTimer?.cancel();
    _tagDebounce?.cancel();
    _gameDebounce?.cancel();
    _launcherTagCtrl.dispose();
    _launcherNameCtrl.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed && mounted && !_disposed) {
      unawaited(_refreshTzStatus());
    }
  }

  void _onHomeTabChanged() {
    if (!mounted || _disposed) return;
    if (homeTabNotifier.value == 3) {
      unawaited(_refreshTzStatus());
    }
  }

  Future<void> _syncAndroidTimezoneIfNeeded() async {
    if (!_isAndroid) return;
    if (widget.androidPlatformOverride == null &&
        Platform.environment.containsKey('FLUTTER_TEST')) {
      return;
    }
    try {
      final info = await _androidPlatform.getMonotonicClockInfo();
      final tzId = info?.timeZoneId;
      if (tzId != null && tzId.isNotEmpty) {
        setAndroidSystemTimezone(iana: tzId);
      }
    } catch (_) {}
  }

  Future<void> _refreshTzStatus() async {
    if (_disposed) return;
    await _syncAndroidTimezoneIfNeeded();
    try {
      final status = await getTzStatus();
      if (mounted && !_disposed) {
        setState(() => _tzStatus = status);
      }
    } catch (_) {}
  }

  void _onExternalDaemonChanged() {
    if (!mounted || _disposed) return;
    _refreshAntiCheatAndFilters();
  }

  void _scheduleNukeRefresh(AntiCheatStateDto? ac) {
    _nukeExpiryTimer?.cancel();
    _nukeExpiryTimer = null;
    if (!mounted || ac == null || !ac.isActive || ac.mode != 'NUKE') return;
    final delaySecs = ac.nukeRemainingSeconds > 0 ? ac.nukeRemainingSeconds + 1 : 1;
    _nukeExpiryTimer = Timer(Duration(seconds: delaySecs), () {
      notifyAntiCheatStateChanged();
    });
  }

  void _onExternalAntiCheatChanged() {
    if (!mounted) return;
    _refreshAntiCheatAndFilters();
  }

  Future<void> _refreshAntiCheatAndFilters() async {
    unawaited(_refreshTzStatus());
    try {
      final results = await Future.wait<dynamic>([
        getAntiCheatState(),
        getFocusFilters(),
        getPrimaryLanguage().catchError((_) => _primaryLanguage),
        getGrayscaleConfig().catchError((_) => _grayscaleConfig ?? _defaultGrayscaleConfig),
      ]);
      final ac = results[0] as AntiCheatStateDto;
      final ff = results[1] as FocusFiltersDto;
      final lang = results[2] as String;
      final gs = results[3] as GrayscaleConfigDto;
      if (!mounted) return;
      if (gs.mode == 'scheduled') {
        _rememberedWindDownOn = true;
      } else if (gs.mode == 'off') {
        _rememberedWindDownOn = false;
      }
      setState(() {
        _antiCheatState = ac;
        _focusFilters = ff;
        _primaryLanguage = lang;
        _grayscaleConfig = gs;
      });
      _scheduleNukeRefresh(ac);
      await _refreshTagDisplayMap(ff.launcherBlockedTags);
      unawaited(_loadPillSettings());
    } catch (_) {}
  }

  Future<void> _loadPillSettings() async {
    if (_disposed) return;
    final override = widget.loadPillSettingsOverride;
    if (override != null) {
      try {
        final decoded = await override();
        if (decoded != null && mounted && !_disposed) {
          setState(() {
            if (decoded['autoHideFullscreen'] is bool) {
              _pillAutoHideFullscreen = decoded['autoHideFullscreen'] as bool;
            }
            if (decoded['hideWhenAppOpen'] is bool) {
              _pillHideWhenAppOpen = decoded['hideWhenAppOpen'] as bool;
            }
          });
        }
      } catch (_) {}
      return;
    }
    if (_isAndroid) {
      try {
        final hide = await _androidPlatform.getPillHideWhenAppOpen();
        if (mounted && !_disposed) {
          setState(() => _pillHideWhenAppOpen = hide);
        }
      } catch (_) {}
      return;
    }
    if (Platform.environment.containsKey('FLUTTER_TEST')) return;
    final client = HttpClient()..connectionTimeout = const Duration(milliseconds: 500);
    try {
      final req = await client
          .getUrl(Uri.parse('${ChronosProfile.apiBase}/api/pill/settings'))
          .timeout(const Duration(milliseconds: 800));
      final res = await req.close().timeout(const Duration(milliseconds: 800));
      final body = await res.transform(utf8.decoder).join().timeout(const Duration(milliseconds: 800));
      final decoded = jsonDecode(body);
      if (decoded is Map && mounted && !_disposed) {
        setState(() {
          if (decoded['autoHideFullscreen'] is bool) {
            _pillAutoHideFullscreen = decoded['autoHideFullscreen'] as bool;
          }
          if (decoded['hideWhenAppOpen'] is bool) {
            _pillHideWhenAppOpen = decoded['hideWhenAppOpen'] as bool;
          }
        });
      }
    } catch (_) {
    } finally {
      client.close(force: true);
    }
  }

  Future<void> _savePillSettings(Map<String, Object?> payload) async {
    if (_disposed) return;
    final override = widget.savePillSettingsOverride;
    if (override != null) {
      try {
        await override(payload);
      } catch (_) {}
      return;
    }
    if (_isAndroid) {
      if (payload['hideWhenAppOpen'] is bool) {
        await _androidPlatform.setPillHideWhenAppOpen(payload['hideWhenAppOpen'] as bool);
      }
      return;
    }
    if (Platform.environment.containsKey('FLUTTER_TEST')) return;
    final client = HttpClient()..connectionTimeout = const Duration(milliseconds: 500);
    try {
      final req = await client
          .postUrl(Uri.parse('${ChronosProfile.apiBase}/api/pill/settings'))
          .timeout(const Duration(milliseconds: 800));
      req.headers.contentType = ContentType.json;
      req.write(jsonEncode(payload));
      final res = await req.close().timeout(const Duration(milliseconds: 800));
      await res.drain<void>().timeout(const Duration(milliseconds: 800));
    } catch (_) {
    } finally {
      client.close(force: true);
    }
  }

  Future<void> _refreshTagDisplayMap(List<String> tags) async {
    if (tags.isEmpty) {
      if (mounted) setState(() => _tagDisplayMap = const {});
      return;
    }
    try {
      final entries = await getTagDisplayMap(tags: tags, lang: _primaryLanguage);
      if (mounted) {
        setState(() {
          _tagDisplayMap = {for (final e in entries) e.canonicalEn: e.displayName};
        });
      }
    } catch (_) {}
  }

  Future<void> _loadLauncherSuggestions() async {
    try {
      final items = await getPopularSteamTagsLocalized(lang: _primaryLanguage);
      if (mounted && items.isNotEmpty) {
        setState(() => _popularTagItems = items);
      }
    } catch (_) {}
  }

  void _onLauncherTagQueryChanged(String query) {
    _tagDebounce?.cancel();
    final trimmed = query.trim();
    if (trimmed.isEmpty) {
      setState(() {
        _tagAutocomplete = const [];
        _loadingTagAutocomplete = false;
      });
      return;
    }
    setState(() => _loadingTagAutocomplete = true);
    _tagDebounce = Timer(const Duration(milliseconds: 220), () async {
      try {
        final results = await searchSteamTagsAutocomplete(query: trimmed, lang: _primaryLanguage);
        if (!mounted || _launcherTagCtrl.text.trim() != trimmed) return;
        setState(() {
          _tagAutocomplete = results;
          _loadingTagAutocomplete = false;
        });
      } catch (_) {
        if (mounted) setState(() => _loadingTagAutocomplete = false);
      }
    });
  }

  void _onLauncherGameQueryChanged(String query) {
    _gameDebounce?.cancel();
    final trimmed = query.trim();
    if (trimmed.length < 2) {
      setState(() {
        _gameAutocomplete = const [];
        _loadingGameAutocomplete = false;
      });
      return;
    }
    setState(() => _loadingGameAutocomplete = true);
    _gameDebounce = Timer(const Duration(milliseconds: 250), () async {
      try {
        final results = await searchSteamGamesAutocomplete(query: trimmed, lang: _primaryLanguage);
        if (!mounted || _launcherNameCtrl.text.trim() != trimmed) return;
        setState(() {
          _gameAutocomplete = results;
          _loadingGameAutocomplete = false;
        });
      } catch (_) {
        if (mounted) setState(() => _loadingGameAutocomplete = false);
      }
    });
  }

  /// Language of the app, the extensions and the Steam tags. Changing it rebuilds the
  /// whole app (MaterialApp keyed by locale), so this screen reloads in the new language.
  Future<void> _changePrimaryLanguage(String lang) async {
    if (_primaryLanguage == lang) return;
    setState(() => _primaryLanguage = lang);
    final res = await setPrimaryLanguage(lang: lang);
    if (!res.success) {
      _showSnack(res.message, false);
      return;
    }
    WebBlockServer.nudgeObservers();
    setAppLanguageCode(res.message.isNotEmpty ? res.message : lang);
  }

  Future<void> _loadAll() async {
    setState(() => _loading = true);
    try {
      final browsers = _isAndroid
          ? const <DetectedBrowser>[]
          : await BrowserExtensionInstaller.detectBrowsers();
      final antiCheat = await getAntiCheatState();
      final onboarding = await getOnboardingState();
      final guardStatus = _isAndroid ? null : await ChronosGuardService.checkStatus();
      String? androidToken;
      if (_isAndroid) {
        androidToken = await _androidPlatform.getOrCreateLocalApiToken();
      }
      String primaryLanguage = 'pt-BR';
      try {
        primaryLanguage = await getPrimaryLanguage();
      } catch (_) {}
      FocusFiltersDto? focusFilters;
      try {
        focusFilters = await getFocusFilters();
      } catch (_) {}
      GrayscaleConfigDto? grayscaleConfig;
      try {
        grayscaleConfig = await getGrayscaleConfig();
        if (grayscaleConfig.scope == 'both' ||
            (_isAndroid && grayscaleConfig.scope == 'browser')) {
          grayscaleConfig = GrayscaleConfigDto(
            mode: grayscaleConfig.mode,
            scope: 'system',
            scheduleHour: grayscaleConfig.scheduleHour,
            scheduleMinute: grayscaleConfig.scheduleMinute,
            transitionMinutes: grayscaleConfig.transitionMinutes,
            endHour: grayscaleConfig.endHour,
            endMinute: grayscaleConfig.endMinute,
            systemSupported: grayscaleConfig.systemSupported,
            currentIntensity: grayscaleConfig.currentIntensity,
          );
          if (_isAndroid && grayscaleConfig.mode != 'off') {
            unawaited(setGrayscaleConfig(config: grayscaleConfig));
          }
        }
        if (grayscaleConfig.mode == 'scheduled') {
          _rememberedWindDownOn = true;
        } else if (grayscaleConfig.mode == 'off') {
          _rememberedWindDownOn = false;
        }
      } catch (_) {}
      int globalBreath = 0;
      try {
        globalBreath = getGlobalBreathSeconds().toInt();
      } catch (_) {}
      QuotaReminderConfigDto? globalReminders;
      try {
        globalReminders = await getGlobalQuotaReminders();
      } catch (_) {}
      FocusDndStatusDto? focusDnd;
      if (!_isAndroid) {
        try {
          focusDnd = await getFocusDndStatus();
        } catch (_) {}
      }
      TzStatusDto? tzStatus;
      await _syncAndroidTimezoneIfNeeded();
      try {
        tzStatus = await getTzStatus();
      } catch (_) {}

      if (mounted) {
        setState(() {
          _browsers = browsers;
          _antiCheatState = antiCheat;
          _onboardingState = onboarding;
          _guardStatus = guardStatus;
          if (androidToken != null && androidToken.isNotEmpty) {
            _androidApiToken = androidToken;
          }
          _primaryLanguage = primaryLanguage;
          _focusFilters = focusFilters;
          _grayscaleConfig = grayscaleConfig;
          _globalBreathSeconds = globalBreath;
          _globalQuotaReminders = globalReminders;
          _focusDndStatus = focusDnd;
          _tzStatus = tzStatus;
          _extensionsRemovedByUser = BrowserExtensionInstaller.hasUserRemovedExtensionFlag();
          _loading = false;
          _loadedOnce = true;
        });
        _loadLauncherSuggestions();
        _loadPillSettings();
        if (focusFilters != null && focusFilters.launcherBlockedTags.isNotEmpty) {
          _refreshTagDisplayMap(focusFilters.launcherBlockedTags);
        }
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _changeTheme(String mode) async {
    final res = await setThemeMode(mode: mode);
    _showSnack(res.message, res.success);
    if (mode == 'light') {
      themeModeNotifier.value = ThemeMode.light;
    } else if (mode == 'dark') {
      themeModeNotifier.value = ThemeMode.dark;
    } else {
      themeModeNotifier.value = ThemeMode.system;
    }
    widget.onSettingsChanged();
    if (_isAndroid && Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
      unawaited(AndroidEnforcementService.instance.syncPillNow());
    }
  }

  Future<void> _onBackupImported() async {
    try {
      final mode = await getThemeMode();
      if (mode == 'light') {
        themeModeNotifier.value = ThemeMode.light;
      } else if (mode == 'dark') {
        themeModeNotifier.value = ThemeMode.dark;
      } else {
        themeModeNotifier.value = ThemeMode.system;
      }
    } catch (_) {}
    try {
      activeStyle.value = parseStyleId(await getUiStyle());
    } catch (_) {}
    try {
      final lang = await getPrimaryLanguage();
      setAppLanguageCode(lang);
    } catch (_) {}
    WebBlockServer.nudgeObservers();
    await _loadAll();
    widget.onSettingsChanged();
    if (_isAndroid && Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
      unawaited(AndroidEnforcementService.instance.syncPillNow());
    }
  }

  Future<void> _handleRemoveExtensionsWithAntiCheat() async {
    if (_removingExtensions) return;
    final state = await getAntiCheatState();
    if (!mounted) return;

    if (state.isActive && state.mode == 'NUKE') {
      _showSnack(tr.modoNukeAtivoRemocaoDaExtensao, false);
      return;
    }

    if (state.isActive) {
      final unlocked = await AntiCheatDialog.showUnlockChallenge(
        context,
        onStateChanged: () {
          widget.onSettingsChanged();
          _loadAll();
        },
      );
      if (!unlocked || !mounted) {
        _showSnack(tr.remocaoCanceladaConcluaAVerificacaoAnti, false);
        return;
      }
    }

    final postState = await getAntiCheatState();
    if (postState.isActive) {
      _showSnack(tr.antiCheatAindaAtivoRemocaoBloqueada, false);
      return;
    }
    if (!mounted) return;

    final tokens = context.tokens;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.removerExtensaoPoliticas),
        content: Text(
          tr.verificacaoAntiCheatConcluidaIssoRemovera,
          style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: tokens.danger,
              foregroundColor: tokens.onDanger,
            ),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.removerDeTodosOsNavegadores),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;

    setState(() => _removingExtensions = true);
    final res = await ChronosGuardService.verifyAntiCheatAndUninstall();
    await _loadAll();
    if (!mounted) return;
    setState(() => _removingExtensions = false);
    _showSnack(res.message, res.success);
  }

  Future<void> _handleResetOnboardingPressed() async {
    final isAndroid = _isAndroid;
    final platform = _androidPlatform;
    final auth = await authorizeOnboardingReset(
      context,
      cachedOnboarding: _onboardingState,
      verifyPinOverride: widget.verifyParentalPinOverride,
      onAntiCheatChanged: () {
        widget.onSettingsChanged();
        _loadAll();
      },
    );
    if (!auth.authorized || !mounted) return;
    await Future.sync(widget.onResetOnboarding);
    if (isAndroid) {
      await platform.syncParentalDeviceOwnerPolicies(
        false,
        guardianAuthorized: auth.guardianAuthorized,
      );
    }
  }

  static Color _contrastTextOn(Color bg, ChronosStyleTokens tokens) {
    return contrastRatio(tokens.text, bg) >= contrastRatio(tokens.background, bg)
        ? tokens.text
        : tokens.background;
  }

  void _showSnack(String msg, bool success) {
    if (!mounted) return;
    final tokens = context.tokens;
    final bg = success ? tokens.success : tokens.danger;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(msg, style: TextStyle(color: _contrastTextOn(bg, tokens))),
        backgroundColor: bg,
      ),
    );
  }

  static const FocusFiltersDto _defaultFocusFilters = FocusFiltersDto(
    blockShorts: false,
    grayscaleMode: false,
    educationalOnly: false,
    blockFeed: false,
    blockComments: false,
    blockNotifications: false,
    ytBlockShorts: true,
    ytBlockPlayables: true,
    ytEducationalMode: false,
    ytBlockSidebar: false,
    ytBlockComments: false,
    ytShowOnlyEnabled: false,
    ytShowOnlyTypes: [],
    igBlockReels: true,
    igBlockFeed: false,
    igBlockComments: false,
    ttBlockFeed: true,
    rdBlockFeed: false,
    rdBlockComments: false,
    twBlockFeed: false,
    twBlockTrends: false,
    twBlockSensitive: false,
    rdBlockNsfw: false,
    liBlockFeed: false,
    globalGrayscale: false,
    globalBlockNotifications: false,
    hudAlpha: 0.94,
    hudHideToEye: true,
    hudScale: 1.0,
    launcherFilterEnabled: true,
    launcherBlockedTags: <String>[],
    launcherBlockedNames: <String>[],
  );

  FocusFiltersDto _buildUpdatedFilters({
    bool? ytBlockShorts,
    bool? ytBlockPlayables,
    bool? ytEducationalMode,
    bool? ytBlockSidebar,
    bool? ytBlockComments,
    bool? ytShowOnlyEnabled,
    List<String>? ytShowOnlyTypes,
    bool? igBlockReels,
    bool? igBlockFeed,
    bool? igBlockComments,
    bool? ttBlockFeed,
    bool? rdBlockFeed,
    bool? rdBlockComments,
    bool? twBlockFeed,
    bool? twBlockTrends,
    bool? twBlockSensitive,
    bool? rdBlockNsfw,
    bool? liBlockFeed,
    bool? globalGrayscale,
    bool? globalBlockNotifications,
    double? hudAlpha,
    bool? hudHideToEye,
    double? hudScale,
    bool? launcherFilterEnabled,
    List<String>? launcherBlockedTags,
    List<String>? launcherBlockedNames,
  }) {
    final current = _focusFilters ?? _defaultFocusFilters;
    final nextGlobalGrayscale = globalGrayscale ?? current.globalGrayscale;
    final nextGlobalNotifications = globalBlockNotifications ?? current.globalBlockNotifications;
    final rawAlpha = hudAlpha ?? current.hudAlpha;
    final nextHudAlpha = rawAlpha.isFinite ? rawAlpha.clamp(0.15, 1.0) : 0.94;
    final rawScale = hudScale ?? current.hudScale;
    final nextHudScale = rawScale.isFinite ? rawScale.clamp(0.70, 1.60) : 1.0;

    // Legacy coarse flags stay false so per-platform toggles remain isolated.
    return FocusFiltersDto(
      blockShorts: false,
      grayscaleMode: nextGlobalGrayscale,
      educationalOnly: false,
      blockFeed: false,
      blockComments: false,
      blockNotifications: nextGlobalNotifications,

      ytBlockShorts: ytBlockShorts ?? current.ytBlockShorts,
      ytBlockPlayables: ytBlockPlayables ?? current.ytBlockPlayables,
      ytEducationalMode: ytEducationalMode ?? current.ytEducationalMode,
      ytBlockSidebar: ytBlockSidebar ?? current.ytBlockSidebar,
      ytBlockComments: ytBlockComments ?? current.ytBlockComments,
      ytShowOnlyEnabled: ytShowOnlyEnabled ?? current.ytShowOnlyEnabled,
      ytShowOnlyTypes: ytShowOnlyTypes ?? current.ytShowOnlyTypes,

      igBlockReels: igBlockReels ?? current.igBlockReels,
      igBlockFeed: igBlockFeed ?? current.igBlockFeed,
      igBlockComments: igBlockComments ?? current.igBlockComments,

      ttBlockFeed: ttBlockFeed ?? current.ttBlockFeed,

      rdBlockFeed: rdBlockFeed ?? current.rdBlockFeed,
      rdBlockComments: rdBlockComments ?? current.rdBlockComments,

      twBlockFeed: twBlockFeed ?? current.twBlockFeed,
      twBlockTrends: twBlockTrends ?? current.twBlockTrends,
      twBlockSensitive: twBlockSensitive ?? current.twBlockSensitive,
      rdBlockNsfw: rdBlockNsfw ?? current.rdBlockNsfw,

      liBlockFeed: liBlockFeed ?? current.liBlockFeed,

      globalGrayscale: nextGlobalGrayscale,
      globalBlockNotifications: nextGlobalNotifications,

      hudAlpha: nextHudAlpha,
      hudHideToEye: hudHideToEye ?? current.hudHideToEye,
      hudScale: nextHudScale,
      launcherFilterEnabled: launcherFilterEnabled ?? current.launcherFilterEnabled,
      launcherBlockedTags: launcherBlockedTags ?? current.launcherBlockedTags,
      launcherBlockedNames: launcherBlockedNames ?? current.launcherBlockedNames,
    );
  }

  Future<void> _toggleFocusFilter({
    bool? ytBlockShorts,
    bool? ytBlockPlayables,
    bool? ytEducationalMode,
    bool? ytBlockSidebar,
    bool? ytBlockComments,
    bool? ytShowOnlyEnabled,
    List<String>? ytShowOnlyTypes,
    bool? igBlockReels,
    bool? igBlockFeed,
    bool? igBlockComments,
    bool? ttBlockFeed,
    bool? rdBlockFeed,
    bool? rdBlockComments,
    bool? twBlockFeed,
    bool? twBlockTrends,
    bool? twBlockSensitive,
    bool? rdBlockNsfw,
    bool? liBlockFeed,
    bool? globalGrayscale,
    bool? globalBlockNotifications,
    double? hudAlpha,
    bool? hudHideToEye,
    double? hudScale,
    bool? launcherFilterEnabled,
    List<String>? launcherBlockedTags,
    List<String>? launcherBlockedNames,
    bool silentSuccess = false,
  }) async {
    final current = _focusFilters ?? _defaultFocusFilters;
    final updated = _buildUpdatedFilters(
      ytBlockShorts: ytBlockShorts,
      ytBlockPlayables: ytBlockPlayables,
      ytEducationalMode: ytEducationalMode,
      ytBlockSidebar: ytBlockSidebar,
      ytBlockComments: ytBlockComments,
      ytShowOnlyEnabled: ytShowOnlyEnabled,
      ytShowOnlyTypes: ytShowOnlyTypes,
      igBlockReels: igBlockReels,
      igBlockFeed: igBlockFeed,
      igBlockComments: igBlockComments,
      ttBlockFeed: ttBlockFeed,
      rdBlockFeed: rdBlockFeed,
      rdBlockComments: rdBlockComments,
      twBlockFeed: twBlockFeed,
      twBlockTrends: twBlockTrends,
      twBlockSensitive: twBlockSensitive,
      rdBlockNsfw: rdBlockNsfw,
      liBlockFeed: liBlockFeed,
      globalGrayscale: globalGrayscale,
      globalBlockNotifications: globalBlockNotifications,
      hudAlpha: hudAlpha,
      hudHideToEye: hudHideToEye,
      hudScale: hudScale,
      launcherFilterEnabled: launcherFilterEnabled,
      launcherBlockedTags: launcherBlockedTags,
      launcherBlockedNames: launcherBlockedNames,
    );

    // The screen may already be gone (chained saves): still persist the choice.
    if (mounted) setState(() => _focusFilters = updated);
    final res = await setFocusFilters(filters: updated);
    if (!res.success) {
      if (!mounted) return;
      setState(() => _focusFilters = current);
      _showSnack(res.message, false);
      _loadAll();
    } else {
      WebBlockServer.nudgeObservers();
      if (_isAndroid && Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
        unawaited(AndroidEnforcementService.instance.syncPillNow());
        unawaited(AndroidEnforcementService.instance.syncFilterGuardNow());
      }
      try {
        final persisted = await getFocusFilters();
        final persistedGray = await getGrayscaleConfig();
        if (mounted) {
          setState(() {
            _focusFilters = persisted;
            _grayscaleConfig = persistedGray;
          });
          _refreshTagDisplayMap(persisted.launcherBlockedTags);
        }
      } catch (_) {}
      if (!silentSuccess) {
        _showSnack(tr.filtrosAntiDistracaoSalvosComSucesso, true);
      }
    }
  }

  static const GrayscaleConfigDto _defaultGrayscaleConfig = GrayscaleConfigDto(
    mode: 'off',
    scope: 'browser',
    scheduleHour: 22,
    scheduleMinute: 0,
    transitionMinutes: 60,
    endHour: 6,
    endMinute: 0,
    systemSupported: false,
    currentIntensity: 0.0,
  );

  double _computeLocalScheduledIntensity(GrayscaleConfigDto cfg) {
    final now = DateTime.now();
    final nowM = now.hour * 60 + now.minute;
    final target = cfg.scheduleHour.clamp(0, 23) * 60 + cfg.scheduleMinute.clamp(0, 59);
    final end = cfg.endHour.clamp(0, 23) * 60 + cfg.endMinute.clamp(0, 59);
    const dayMinutes = 24 * 60;
    final plateauLen = (end + dayMinutes - target) % dayMinutes;
    if (plateauLen > 0 && ((nowM + dayMinutes - target) % dayMinutes) < plateauLen) {
      return 1.0;
    }
    if (cfg.transitionMinutes > 0) {
      final untilTarget = (target + dayMinutes - nowM) % dayMinutes;
      if (untilTarget > 0 && untilTarget <= cfg.transitionMinutes) {
        return (cfg.transitionMinutes - untilTarget) / cfg.transitionMinutes;
      }
    }
    return 0.0;
  }

  GrayscaleConfigDto _grayscaleWith(
    GrayscaleConfigDto base, {
    String? mode,
    String? scope,
    int? scheduleHour,
    int? scheduleMinute,
  }) {
    final rawScope = scope ?? base.scope;
    final effectiveScope = _isAndroid
        ? 'system'
        : (rawScope == 'both' ? 'system' : rawScope);
    final nextMode = mode ?? base.mode;
    final nextHour = scheduleHour ?? base.scheduleHour;
    final nextMinute = scheduleMinute ?? base.scheduleMinute;
    final draft = GrayscaleConfigDto(
      mode: nextMode,
      scope: effectiveScope,
      scheduleHour: nextHour,
      scheduleMinute: nextMinute,
      transitionMinutes: base.transitionMinutes,
      endHour: base.endHour,
      endMinute: base.endMinute,
      systemSupported: base.systemSupported,
      currentIntensity: 0.0,
    );
    final nextIntensity = switch (nextMode) {
      'manual' => 1.0,
      'scheduled' => _computeLocalScheduledIntensity(draft),
      _ => 0.0,
    };
    return GrayscaleConfigDto(
      mode: draft.mode,
      scope: draft.scope,
      scheduleHour: draft.scheduleHour,
      scheduleMinute: draft.scheduleMinute,
      transitionMinutes: draft.transitionMinutes,
      endHour: draft.endHour,
      endMinute: draft.endMinute,
      systemSupported: draft.systemSupported,
      currentIntensity: nextIntensity,
    );
  }

  Future<bool> _saveGrayscaleConfig(
    GrayscaleConfigDto next, {
    bool showSuccessSnack = true,
    bool? nextWindDownRemembered,
  }) async {
    final prev = _grayscaleConfig ?? _defaultGrayscaleConfig;
    final prevWindDown = _rememberedWindDownOn;
    if (nextWindDownRemembered != null) {
      _rememberedWindDownOn = nextWindDownRemembered;
    }
    setState(() => _grayscaleConfig = next);
    final res = await setGrayscaleConfig(config: next);
    if (!res.success) {
      _rememberedWindDownOn = prevWindDown;
      if (mounted) setState(() => _grayscaleConfig = prev);
      _showSnack(res.message, false);
      return false;
    }
    WebBlockServer.nudgeObservers();
    if (_isAndroid && Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
      unawaited(AndroidEnforcementService.instance.syncGrayscaleNow());
    }
    try {
      var persisted = await getGrayscaleConfig();
      if (_isAndroid && persisted.scope == 'browser') {
        persisted = _grayscaleWith(persisted, scope: 'system');
      }
      if (persisted.mode == 'scheduled') {
        _rememberedWindDownOn = true;
      } else if (persisted.mode == 'off') {
        _rememberedWindDownOn = false;
      }
      final filters = await getFocusFilters();
      if (mounted) {
        setState(() {
          _grayscaleConfig = persisted;
          _focusFilters = filters;
        });
      }
    } catch (_) {}
    if (showSuccessSnack) {
      _showSnack(res.message, true);
    }
    return true;
  }

  Future<void> _toggleManualGrayscale(
    GrayscaleConfigDto cfg,
    FocusFiltersDto filters,
    bool enable,
  ) async {
    if (enable) {
      final keepWindDown = cfg.mode == 'scheduled' || _rememberedWindDownOn;
      await _saveGrayscaleConfig(
        _grayscaleWith(cfg, mode: 'manual'),
        nextWindDownRemembered: keepWindDown,
      );
      return;
    }

    final targetMode = _rememberedWindDownOn ? 'scheduled' : 'off';
    final hadGlobalGrayscale = filters.globalGrayscale;
    final grayOk = await _saveGrayscaleConfig(
      _grayscaleWith(cfg, mode: targetMode),
      showSuccessSnack: !hadGlobalGrayscale,
    );
    if (!grayOk || !mounted) return;
    if (hadGlobalGrayscale) {
      await _toggleFocusFilter(
        globalGrayscale: false,
        silentSuccess: false,
      );
    }
  }

  Future<void> _toggleGlobalDetoxAll(bool enable) async {
    final cfg = _grayscaleConfig ?? _defaultGrayscaleConfig;
    bool grayOk = true;
    if (enable) {
      if (cfg.mode == 'off') {
        grayOk = await _saveGrayscaleConfig(
          _grayscaleWith(cfg, mode: 'manual'),
          showSuccessSnack: false,
        );
      }
      await _toggleFocusFilter(
        globalBlockNotifications: true,
        globalGrayscale: (_isAndroid || cfg.scope == 'system') ? null : true,
        silentSuccess: !grayOk,
      );
    } else {
      if (cfg.mode != 'off') {
        grayOk = await _saveGrayscaleConfig(
          _grayscaleWith(cfg, mode: 'off'),
          showSuccessSnack: false,
          nextWindDownRemembered: false,
        );
      }
      await _toggleFocusFilter(
        globalBlockNotifications: false,
        globalGrayscale: grayOk ? false : null,
        silentSuccess: !grayOk,
      );
    }
  }

  String _formatHhMm(int hour, int minute) {
    final h = hour.toString().padLeft(2, '0');
    final m = minute.toString().padLeft(2, '0');
    return '$h:$m';
  }

  bool get _isAntiCheatActive => _antiCheatState?.isActive == true;

  /// Wheel dialog (hours 00-23 + minutes in steps of 5), same picker as groups/Nuke.
  Future<TimeOfDay?> _pickWindDownTime(int hour, int minute) {
    var h = hour.clamp(0, 23);
    var m = (minute.clamp(0, 59) ~/ 5) * 5;
    return showDialog<TimeOfDay>(
      context: context,
      builder: (ctx) {
        final tokens = ctx.tokens;
        return AlertDialog(
          key: const Key('grayscale_time_dialog'),
          title: Text(tr.tonsDeCinzaHoraDeDesacelerar),
          content: SizedBox(
            height: 150,
            child: CupertinoTheme(
              data: CupertinoThemeData(
                brightness: Theme.of(ctx).brightness,
                textTheme: CupertinoTextThemeData(
                  pickerTextStyle: (ctx.text.titleLarge ?? const TextStyle()).copyWith(
                    color: tokens.text,
                    fontFamily: tokens.fontMono,
                  ),
                ),
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  ChronosWheelPicker(
                    key: const Key('grayscale_hour_wheel'),
                    width: 80,
                    itemCount: 24,
                    initialIndex: h,
                    label: (i) => i.toString().padLeft(2, '0'),
                    onChanged: (i) => h = i,
                  ),
                  Text(
                    ':',
                    style: ctx.text.titleLarge?.copyWith(fontWeight: FontWeight.bold, color: tokens.accent),
                  ),
                  ChronosWheelPicker(
                    key: const Key('grayscale_minute_wheel'),
                    width: 80,
                    itemCount: 12,
                    initialIndex: m ~/ 5,
                    label: (i) => (i * 5).toString().padLeft(2, '0'),
                    onChanged: (i) => m = i * 5,
                  ),
                ],
              ),
            ),
          ),
          actions: [
            TextButton(
              key: const Key('grayscale_time_cancel'),
              onPressed: () => Navigator.of(ctx).pop(),
              child: Text(tr.cancelar),
            ),
            FilledButton(
              key: const Key('grayscale_time_ok'),
              onPressed: () => Navigator.of(ctx).pop(TimeOfDay(hour: h, minute: m)),
              child: Text(tr.ok),
            ),
          ],
        );
      },
    );
  }

  void _addLauncherTerm({required bool isTag, required String rawTerm}) {
    final clean = rawTerm.trim();
    if (clean.isEmpty) return;
    if (SelfGuard.isChronosTargetSafe(clean)) {
      _showSnack(tr.chronosNaoPodeBloquearASiMesmo, false);
      return;
    }
    final current = _focusFilters ?? _defaultFocusFilters;
    final list = List<String>.from(isTag ? current.launcherBlockedTags : current.launcherBlockedNames);
    final exists = list.any((t) => t.trim().toLowerCase() == clean.toLowerCase());
    if (exists) {
      _showSnack(tr.p0JaEstaNaLista(clean), false);
      return;
    }
    list.add(clean);
    if (isTag) {
      _launcherTagCtrl.clear();
      setState(() {
        _tagAutocomplete = const [];
        _loadingTagAutocomplete = false;
      });
      _toggleFocusFilter(launcherBlockedTags: list);
    } else {
      _launcherNameCtrl.clear();
      setState(() {
        _gameAutocomplete = const [];
        _loadingGameAutocomplete = false;
      });
      _toggleFocusFilter(launcherBlockedNames: list);
    }
  }

  void _removeLauncherTerm({required bool isTag, required String term}) {
    if (_isAntiCheatActive) {
      _showSnack(tr.antiCheatAtivoDesativeOAnti, false);
      return;
    }
    final current = _focusFilters ?? _defaultFocusFilters;
    final list = List<String>.from(isTag ? current.launcherBlockedTags : current.launcherBlockedNames)
      ..removeWhere((t) => t == term);
    if (isTag) {
      _toggleFocusFilter(launcherBlockedTags: list);
    } else {
      _toggleFocusFilter(launcherBlockedNames: list);
    }
  }

  Future<void> _refreshInstalledGames() async {
    if (_loadingGames) return;
    setState(() {
      _loadingGames = true;
      _gamesExpanded = true;
    });
    try {
      final games = await getInstalledLauncherGames(enrichViaSteam: true);
      if (mounted) {
        setState(() {
          _installedGames = games;
          _loadingGames = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loadingGames = false);
    }
  }

  Future<void> _activateLauncherProxy(bool enable) async {
    if (_configuringLauncherProxy) return;
    if (!enable && _isAntiCheatActive) {
      _showSnack(tr.antiCheatAtivoDesativeOAnti2, false);
      return;
    }
    setState(() => _configuringLauncherProxy = true);
    try {
      final res = await configureLauncherStoreProxy(enable: enable);
      _showSnack(res.message, res.success);
    } finally {
      if (mounted) setState(() => _configuringLauncherProxy = false);
    }
  }

  List<String> _appearanceKeywords() => [
    tr.aparencia,
    tr.modoEscuro,
    tr.modoClaro,
    tr.sistema,
    tr.personalizeOTemaVisualDoChronos,
    'Minimal Slate',
    'Brutalist',
    'Soft Neo',
    'Neumorphic',
    'Warm Editorial',
    'Lavender',
    'Nordic Frost',
    'Cyberpunk',
    'tema', 'theme', 'estilo', 'style', 'cores', 'colors', 'fonte', 'font',
    'escuro', 'dark', 'claro', 'light', 'sistema', 'system', 'visual', 'aparencia',
  ];

  List<String> _languageKeywords() => [
    tr.idiomaPrincipalTagsAutocompleteSteamApi,
    tr.asTagsSaoEnviadasEmIngles,
    'idioma', 'language', 'lingua', 'tags', 'steam', 'api', 'autocomplete', 'traducao', 'translation', 'pt', 'en', 'zh',
  ];

  List<String> _versionKeywords() => [
    tr.versaoEAtualizacoes,
    tr.novidades,
    tr.procurarAtualizacoes,
    tr.desinstalarChronos2,
    'versao', 'version', 'update', 'atualizacao', 'desinstalar', 'uninstall', 'procurar', 'check', 'release',
  ];

  List<String> _cloudSyncKeywords() => [
    tr.nuvemTitulo,
    tr.nuvemDescricao,
    tr.nuvemConectarWebdav,
    'WebDAV',
    'Nextcloud',
    'Google Drive',
    'OneDrive',
    'Dropbox',
  ];

  List<String> _backupKeywords() => [
    tr.backupDasConfiguracoes,
    tr.backupDescricao,
    tr.exportarConfiguracoes,
    tr.atualizarLista,
    tr.backupsEncontrados,
    tr.importarConfiguracoes,
    tr.caminhoManualDoBackup,
    tr.importarDoCaminho,
    'backup', 'exportar', 'importar', 'export', 'import', 'restaurar', 'restore', 'salvar', 'save', 'json', 'arquivo',
  ];

  List<String> _holidaysKeywords() => [
    tr.feriados,
    tr.aCotaDeFeriadoEDefinida,
    tr.proximosFeriados,
    tr.feriadosPersonalizados,
    tr.adicionarData,
    tr.nomeDoFeriado,
    'feriado', 'holiday', 'feriados', 'holidays', 'data', 'date', 'personalizado', 'custom', 'cota', 'calendario',
  ];

  List<String> _adultFilterKeywords() => [
    tr.filtroDeConteudoAdulto,
    tr.ativarFiltro,
    tr.bloqueiaSitesAdultosComATela,
    tr.permitirAExtensaoNoAnonimoAbrir,
    tr.listaDeSitesAdultos,
    tr.iaDeImagensLocal,
    tr.desfocaImagensAteUmModeloDe,
    tr.iaDeImagensNaTelaInteira,
    tr.cobrirATela,
    tr.censurarSoAImagem,
    tr.safesearchForcado,
    tr.googleBingEDuckduckgoEmModo,
    tr.protecaoPorDnsComputadorInteiro,
    tr.usaUmDnsFamiliaEmTodo,
    tr.servicoDeDnsFamilia,
    tr.registrarTentativas,
    tr.ultimasTentativas,
    tr.verHistoricoCompleto,
    tr.excecoesSitesNuncaBloqueadosPorEste,
    tr.limiaresAvancado,
    'adulto', 'adult', 'nsfw', '+18', 'porn', 'pornografia', 'censura', 'censor', 'safesearch', 'dns', 'familia', 'incognito', 'anonimo', 'guia anonima', 'ia', 'imagens',
  ];

  List<String> _tamperLogKeywords() => [
    tr.registroDeBurlas,
    tr.aoDetectarUmaBurla,
    tr.restaurarERegistrar,
    tr.restaurarRegistrarEBloquearTudoAte,
    tr.verHistoricoCompleto,
    tr.historicoDeBurlas,
    'burla', 'tamper', 'log', 'registro', 'tentativas', 'violacao', 'penalidade', 'cofre', 'relogio',
  ];

  List<String> _timezoneKeywords() => [
    tr.fusoHorario,
    if (_tzStatus != null) tr.chronosUsaOFuso(_tzStatus!.locked),
    if (_tzStatus?.system != null) tr.sistemaEstaEmFuso(_tzStatus!.system!),
    'fuso', 'horario', 'horário', 'timezone', 'tz',
  ];

  List<String> _accountProtectionKeywords() => [
    if (_isWindows) ...[
      tr.contaDaCriancaTitulo,
      tr.contaDaCriancaNaoVerificadaWindows,
    ] else ...[
      tr.contaDaCriancaProtegida,
      tr.protegerEstaConta,
      tr.devolverAdministrador,
    ],
    'conta', 'account', 'parental', 'crianca', 'protecao', 'protection', 'sudo', 'root', 'admin',
  ];

  List<String> _notificationsKeywords() => [
    tr.notificacoesDeDesktop,
    tr.pilulaNaAreaDeTrabalho,
    tr.pilulaNaAreaDeTrabalhoDescricao,
    tr.pilulaEsconderSemContagem,
    tr.pilulaEsconderTelaCheiaCompartilhamento,
    tr.pilulaEsconderTelaCheiaCompartilhamentoDescricao,
    tr.pilulaEsconderAppAberto,
    tr.pilulaEsconderAppAbertoDescricao,
    tr.pilulaFlutuanteAndroid,
    tr.pilulaFlutuanteAndroidDescricao,
    tr.pilulaOlhoAoEsconderAndroidDescricao,
    tr.pilulaEsconderAppAbertoAndroidDescricao,
    tr.pilulaOlhoAoEsconder,
    tr.pilulaOlhoAoEsconderDescricao,
    tr.pilulaTransparencia,
    tr.pilulaTamanho,
    tr.oModoNaoPerturbeDoSistema,
    tr.notificarInicioDeAppMonitorado,
    tr.exibeUmaNotificacaoNoDesktopAvisando,
    tr.alertasDeTempoDeTelaRestante,
    tr.avisosAutomaticosQuandoRestarem15m5m,
    tr.avisosPeriodicosDeUsoAtivo,
    tr.lembretesEmIntervalosRegularesExA,
    tr.respiroAntesDeAbrir,
    tr.respiroAplicarATodasRegras,
    tr.lembretesDeCotaTitulo,
    tr.dndDuranteFocoTitulo,
    'notificacao', 'notification', 'aviso', 'alerta', 'sound', 'som', 'tempo restante', 'nao perturbe', 'dnd', 'desktop', 'lembrete', 'pilula', 'pill', 'transparencia', 'opacidade', 'respiro', 'breath', 'cota', 'quota', 'mako', 'swaync', 'dunst', 'gnome', 'kde',
  ];

  List<String> _androidFirefoxPairingKeywords() => [
    tr.androidFirefoxPairingTitulo,
    tr.androidFirefoxPairingDesc,
    tr.androidFirefoxPairingInstrucoes,
    tr.androidMostrarToken,
    tr.androidCopiarToken,
    'firefox', 'android', 'token', 'pareamento', 'pairing', 'extensao', 'extension',
  ];

  List<String> _extensionsKeywords() => [
    tr.extensoesDosNavegadores,
    tr.protegeTodosOsNavegadoresDoDispositivo,
    tr.pacoteEmbutido,
    tr.politicaGuard,
    tr.atualizarGuard,
    tr.ativoNosNavegadores,
    tr.navegadoresDetectadosNoSistema,
    tr.instalarAtualizarEmTodosOsNavegadores,
    tr.instalacaoManualFallbackAvancado,
    tr.baixarChromeZip,
    tr.baixarFirefoxXpi,
    tr.ativarNoChromeManual,
    tr.ativarNoFirefoxManual,
    tr.comandoTerminalGuard,
    tr.atualizacoesDaExtensao,
    tr.atualizarExtensoesAutomaticamente,
    tr.quandoOChronosForAtualizadoOs,
    tr.atualizarExtensoesAgora,
    'extensao', 'extension', 'navegador', 'browser', 'chrome', 'firefox', 'brave', 'edge', 'opera', 'vivaldi', 'chromium', 'guard', 'manual', 'fallback', 'zip', 'xpi', 'update', 'atualizacao',
  ];

  List<String> _focusFiltersKeywords() => [
    tr.filtrosDeConteudoAntiDistracaoPor,
    tr.configureFiltrosDeCssEHtml,
    tr.detoxGlobalTodosOsSites,
    tr.tonsDeCinzaTitulo,
    tr.tonsDeCinzaDescricao,
    tr.modoPretoEBrancoGrayscaleDetox,
    tr.tonsDeCinzaModoManualDesc,
    tr.tonsDeCinzaAlcance,
    tr.tonsDeCinzaAlcanceNavegador,
    tr.tonsDeCinzaAlcancePcInteiro,
    tr.tonsDeCinzaHoraDeDesacelerar,
    tr.bloquearNotificacoesEBadges,
    tr.removeSinosVermelhosEAlertasNumericos,
    tr.youtubeFocus,
    tr.bloquearYoutubeShorts,
    tr.ocultaCarrosseisDeShortsNaHome,
    tr.bloquearYoutubePlayables,
    tr.ocultaPlayablesDoYoutube,
    tr.ocultarFeedDaHome,
    tr.ocultaTodasAsRecomendacoesAlgoritmicasDa,
    tr.ocultarVideosRelacionadosBarraLateral,
    tr.removeSugestoesDeVideosAoLado,
    tr.ocultarComentariosDoYoutube,
    tr.ocultaTodaASecaoDeComentarios,
    tr.mostrarApenasVideosDestesTipos,
    tr.instagramFocus,
    tr.bloquearInstagramReels,
    tr.removeAAbaEOCarrossel,
    tr.ocultarFeedPrincipalExplore,
    tr.ocultaOFeedInfinitoDePostagens,
    tr.ocultarComentariosDoInstagram,
    tr.ocultaComentariosSobPostagensEVideos,
    tr.tiktokFocus,
    tr.bloquearFeedDeVideosRecomendados,
    tr.bloqueiaOFluxoInfinitoDeVideos,
    tr.redditFocus,
    tr.bloquearFeedPrincipalPopular,
    tr.ocultaATimelineDePostsInfinitos,
    tr.ocultarSecoesDeComentarios,
    tr.ocultaAsArvoresDeDiscussaoE,
    tr.bloquearConteudo18Nsfw,
    tr.escondePostsNsfwNosFeedsE,
    tr.xTwitterFocus,
    tr.bloquearTimelineFeedPrincipal,
    tr.ocultaATimelineParaVoceE,
    tr.ocultarAssuntosDoMomentoTrending,
    tr.removeABarraLateralDeTendencias,
    tr.bloquearConteudo18Sensivel,
    tr.escondePostsComMidiaSensivelE,
    tr.linkedinFocus,
    tr.bloquearFeedDeNoticiasDoLinkedin,
    tr.ocultaATimelineDePostagensPara,
    tr.hudFlutuanteNosNavegadoresPilula,
    tr.opacidadeDaPilulaAlfa,
    tr.controlaATransparenciaDaPilulaRecolhida,
    tr.tamanhoDaPilula,
    tr.ajustaAEscalaDaPilulaE,
    tr.aoEsconderPilulaMostrarIconeDe,
    tr.quandoAtivoMinimizarTransformaAPilula,
    ..._grayscaleSearchKeywords,
    'filtro', 'filter', 'foco', 'focus', 'detox', 'grayscale', 'tons de cinza', 'preto e branco', 'youtube', 'shorts', 'reels', 'playables', 'sidebar', 'comentarios', 'comments', 'explore', 'feed', 'timeline', 'trending', 'twitter', 'x', 'reddit', 'tiktok', 'instagram', 'linkedin', 'steam', 'launcher', 'hud', 'pilula', 'pill', 'opacidade', 'escala', 'transicao', 'horario',
  ];

  List<String> _guardKeywords() => [
    tr.protecaoPermanenteDoSistemaAntiBurla,
    tr.protecaoDoSistemaAtivaTrancada,
    tr.politicasForcadasAtivasEmChromeChromium,
    tr.reAplicarPoliticasDoSistema,
    _isWindows ? tr.guardWindowsGravaPoliticas : tr.oChronosGuardGravaPoliticasPermanentes,
    tr.oChronosGuardInstaladoPossuiPoliticas,
    _isWindows ? tr.ativarGuardWindows1Clique : tr.ativarGuardViaPolkit1Clique,
    _isWindows ? tr.atualizarGuardWindows1Clique : tr.atualizarGuardViaPolkit1Clique,
    tr.removerExtensaoVerificarAntiCheat,
    'guard', 'politicas', 'policies', 'protecao', 'protection', 'sistema', 'system', 'anti-burla', 'trancada',
    if (_isWindows) ...['administrador', 'registro', 'uac'] else ...['polkit', 'root', 'sudo'],
  ];

  List<String> _appModeKeywords() => [
    tr.modoDoAplicativoCadastro,
    tr.trocarModoRefazerCadastro,
    'modo', 'mode', 'cadastro', 'parental', 'autocontrole', 'pin', 'onboarding', 'refazer', 'trocar',
  ];

  List<String> _antiCheatKeywords() => [
    tr.antiCheatProtecaoContraBurlar,
    tr.antiCheatAtivo,
    tr.antiCheatOff,
    tr.antiCheatDesativado,
    tr.antiCheatAtivoDesafioStayfocusd,
    tr.bloqueiaModificacoesDeRegrasAumentoDe,
    tr.gerenciarAntiCheat,
    tr.ativarAntiCheat,
    tr.textosDoDesafio,
    'anti-burla', 'anti-cheat', 'travamento', 'lock', 'desafio', 'challenge', 'nuke', 'textos', 'stayfocusd', 'gerenciar',
  ];

  List<String> _localDataKeywords() => [
    tr.gerenciamentoDeDadosLocaisOffline,
    tr.todasAsInformacoesRegrasETempos,
    tr.zerarConsumoDiarioDeHoje,
    tr.reiniciarBancoDeDadosCompleto,
    tr.reiniciarBancoDeDados2,
    tr.atencaoIssoIraApagarTodasAs,
    tr.zerarTudo,
    'dados', 'data', 'reset', 'sqlite', 'banco', 'zerar', 'consumo', 'limpar', 'apagar', 'reiniciar', 'restaurar',
  ];

  @override
  Widget build(BuildContext context) {
    if (_loading && !_loadedOnce) {
      return const Center(child: CircularProgressIndicator());
    }

    final tokens = context.tokens;
    _visibleSections = 0;

    return SingleChildScrollView(
      key: const PageStorageKey('general-settings-scroll'),
      padding: EdgeInsets.all(context.space(4)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                padding: EdgeInsets.all(context.space(2)),
                decoration: BoxDecoration(
                  color: tokens.primary.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(color: tokens.primary.withValues(alpha: 0.3), width: tokens.borderWidth),
                ),
                child: Icon(Icons.settings, color: tokens.primary, size: context.space(6)),
              ),
              SizedBox(width: context.space(3)),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tr.configuracoesGerais,
                      style: context.text.titleLarge?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                    ),
                    Text(
                      tr.ajustesDeNotificacoesExtensoesLocaisModo,
                      style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                    ),
                  ],
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(4)),
          _buildSearchField(),
          SizedBox(height: context.space(4)),

          // 0. Aparência e Modo de Tema
          _section(_appearanceKeywords(), AppearanceSection(
            forceExpanded: _query.trim().isNotEmpty,
            initiallyExpanded: true,
            onModeChanged: (mode) => _changeTheme(mode),
          )),

          // 0.05 Idioma
          _section(_languageKeywords(), _buildLanguageCard()),

          // 0.1 Versão e atualizações
          _section(_versionKeywords(), _buildCard(
            id: 'version',
            title: tr.versaoEAtualizacoes,
            icon: Icons.system_update_alt,
            iconColor: tokens.info,
            summary: _changelogUnseen ? 'v$appVersion · ${tr.novidades}' : 'v$appVersion',
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  isReleaseBuild
                      ? tr.chronosP0AsAtualizacoesSaoVerificadas(appVersion)
                      : tr.chronosP0BuildDeDesenvolvimentoSem(appVersion),
                  style: context.text.bodyMedium?.copyWith(color: tokens.text),
                ),
                SizedBox(height: context.space(3)),
                Wrap(
                  spacing: context.space(2),
                  runSpacing: context.space(2),
                  children: [
                    Badge(
                      key: const ValueKey('changelog-open'),
                      isLabelVisible: _changelogUnseen,
                      backgroundColor: tokens.danger,
                      smallSize: 10,
                      child: OutlinedButton.icon(
                        icon: const Icon(Icons.new_releases_outlined, size: 16),
                        label: Text(tr.novidades),
                        onPressed: _openChangelog,
                      ),
                    ),
                    OutlinedButton.icon(
                      icon: const Icon(Icons.refresh, size: 16),
                      label: Text(tr.procurarAtualizacoes),
                      onPressed: () => checkAndPromptForUpdate(context, manual: true),
                    ),
                    OutlinedButton.icon(
                      icon: const Icon(Icons.open_in_new, size: 16),
                      label: Text(tr.verNoGithub),
                      onPressed: () => PlatformServices.current.openUrl('https://github.com/$updateRepository/releases'),
                    ),
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: tokens.danger,
                        side: BorderSide(color: tokens.danger, width: tokens.borderWidth),
                      ),
                      icon: const Icon(Icons.delete_forever_outlined, size: 16),
                      label: Text(tr.desinstalarChronos2),
                      onPressed: () => showUninstallDialog(context),
                    ),
                  ],
                ),
              ],
            ),
          )),
          _section(_backupKeywords(), BackupCard(
            forceExpanded: _query.trim().isNotEmpty,
            antiCheatActive: _isAntiCheatActive,
            onImported: _onBackupImported,
          )),
          _section(_cloudSyncKeywords(), CloudSyncCard(
            forceExpanded: _query.trim().isNotEmpty,
            antiCheatActive: _isAntiCheatActive,
          )),
          _section(_holidaysKeywords(), HolidaysCard(
            forceExpanded: _query.trim().isNotEmpty,
          )),
          _section(_adultFilterKeywords(), AdultFilterCard(
            forceExpanded: _query.trim().isNotEmpty,
            isAndroidOverride: _isAndroid,
            isWindowsOverride: _isWindows,
          )),
          _section(_tamperLogKeywords(), TamperLogCard(
            forceExpanded: _query.trim().isNotEmpty,
          )),
          _section(_timezoneKeywords(), _buildTimezoneCard()),
          if (_onboardingState?.appMode == 'PARENTAL' && !_isAndroid) ...[
            _section(_accountProtectionKeywords(), _buildAccountProtectionCard()),
          ],

          // 1. Notificações
          _section(_notificationsKeywords(), _buildCard(
            id: 'notifications',
            title: tr.notificacoesDeDesktop,
            icon: Icons.notifications_active,
            iconColor: tokens.warning,
            child: Column(
              children: [
                if (_isAndroid) ...[
                  _buildAndroidPillSection(),
                  Divider(height: context.space(6), color: tokens.border),
                ] else ...[
                  _buildDesktopPillSection(),
                  Divider(height: context.space(6), color: tokens.border),
                ],
                FutureBuilder<bool>(
                  future: _dndFuture ??= NotificationService.isDoNotDisturbOn(),
                  builder: (context, snap) {
                    if (snap.data != true) return const SizedBox.shrink();
                    return Container(
                      width: double.infinity,
                      margin: EdgeInsets.only(bottom: context.space(2)),
                      padding: EdgeInsets.all(context.space(3)),
                      decoration: BoxDecoration(
                        color: tokens.warning.withValues(alpha: 0.12),
                        borderRadius: BorderRadius.circular(tokens.radiusSm),
                        border: Border.all(color: tokens.warning.withValues(alpha: 0.4), width: tokens.borderWidth),
                      ),
                      child: Row(
                        children: [
                          Icon(Icons.do_not_disturb_on_outlined, color: tokens.warning, size: 18),
                          SizedBox(width: context.space(2)),
                          Expanded(
                            child: Text(
                              tr.oModoNaoPerturbeDoSistema,
                              style: context.text.bodySmall?.copyWith(color: tokens.warning),
                            ),
                          ),
                          TextButton(
                            onPressed: () => setState(() => _dndFuture = NotificationService.isDoNotDisturbOn()),
                            child: Text(tr.verificar),
                          ),
                        ],
                      ),
                    );
                  },
                ),
                SwitchListTile(
                  title: Text(tr.notificarInicioDeAppMonitorado),
                  subtitle: Text(
                    tr.exibeUmaNotificacaoNoDesktopAvisando,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                  value: _notifications.notifyOnAppMonitored,
                  onChanged: (val) {
                    setState(() => _notifications.notifyOnAppMonitored = val);
                    _showSnack(
                      val ? tr.notificacaoDeAppMonitoradoAtivada : tr.notificacaoDeAppMonitoradoDesativada,
                      true,
                    );
                  },
                ),
                Divider(color: tokens.border, height: 1),
                SwitchListTile(
                  title: Text(tr.alertasDeTempoDeTelaRestante),
                  subtitle: Text(
                    tr.avisosAutomaticosQuandoRestarem15m5m,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                  value: _notifications.notifyRemaining,
                  onChanged: (val) {
                    setState(() => _notifications.notifyRemaining = val);
                  },
                ),
                Divider(color: tokens.border, height: 1),
                SwitchListTile(
                  title: Text(tr.avisosPeriodicosDeUsoAtivo),
                  subtitle: Text(
                    tr.lembretesEmIntervalosRegularesExA,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                  value: _notifications.notifyPeriodic,
                  onChanged: (val) {
                    setState(() => _notifications.notifyPeriodic = val);
                  },
                ),
                if (!_isAndroid) ...[
                  Divider(color: tokens.border, height: context.space(4)),
                  _buildFocusDndSection(),
                ],
                Divider(color: tokens.border, height: context.space(4)),
                _buildGlobalBreathSection(),
                Divider(color: tokens.border, height: context.space(4)),
                _buildGlobalQuotaRemindersSection(),
              ],
            ),
          )),

          // 2. Extensões & Proteção dos Navegadores (Fluxo Unificado)
          if (_isAndroid)
            _section(_androidFirefoxPairingKeywords(), _buildAndroidFirefoxPairingCard()),
          if (!_isAndroid)
            _section(_extensionsKeywords(), _buildCard(
            id: 'extensions',
            title: tr.extensoesDosNavegadores,
            icon: Icons.extension,
            iconColor: tokens.info,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  tr.protegeTodosOsNavegadoresDoDispositivo,
                  style: context.text.bodyMedium?.copyWith(color: tokens.mutedText, height: 1.4),
                ),
                SizedBox(height: context.space(3)),
                BrowserSetupFlowStepper(
                  hasPackages: _browsers.isNotEmpty || (_guardStatus?.isInstalled == true),
                  guardStatus: _guardStatus,
                  browsers: _browsers,
                ),
                SizedBox(height: context.space(3)),
                Text(
                  tr.navegadoresDetectadosNoSistema,
                  style: context.text.labelMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                ),
                SizedBox(height: context.space(2)),
                BrowserStatusChipsWrap(
                  browsers: _browsers,
                  guardStatus: _guardStatus,
                  onFeedback: _showSnack,
                  onShowChromeGuide: _showChromeGuideDialog,
                  onShowEdgeGuide: () => _showChromeGuideDialog(isEdge: true),
                  onShowFirefoxGuide: _showFirefoxGuideDialog,
                  onRequestRelaunch: (browser) async {
                    await showConfirmRelaunchBrowsersDialog(
                      context,
                      [browser],
                      onCompleted: _loadAll,
                      onFeedback: _showSnack,
                    );
                  },
                ),
                if (_extensionsRemovedByUser) ...[
                  SizedBox(height: context.space(3)),
                  Container(
                    padding: EdgeInsets.all(context.space(3)),
                    decoration: BoxDecoration(
                      color: tokens.warning.withValues(alpha: 0.12),
                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                      border: Border.all(color: tokens.warning.withValues(alpha: 0.4), width: tokens.borderWidth),
                    ),
                    child: Row(
                      children: [
                        Icon(Icons.info_outline, color: tokens.warning, size: 18),
                        SizedBox(width: context.space(2)),
                        Expanded(
                          child: Text(
                            tr.extensaoRemovidaAposVerificacaoAntiCheat,
                            style: context.text.bodySmall?.copyWith(color: tokens.warning),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
                SizedBox(height: context.space(4)),
                FilledButton.icon(
                  icon: _installingExtensions
                      ? SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2, color: tokens.onPrimary),
                        )
                      : const Icon(Icons.security_update_good, size: 18),
                  label: Text(
                    _installingExtensions
                        ? tr.configurandoNavegadoresGuard
                        : tr.instalarAtualizarEmTodosOsNavegadores,
                  ),
                  onPressed: _installingExtensions
                      ? null
                      : () async {
                          setState(() => _installingExtensions = true);
                          try {
                            await runUnifiedBrowserSetupFlow(
                              context,
                              isAntiCheatActive: _antiCheatState?.isActive ?? false,
                              onRefresh: _loadAll,
                              onFeedback: _showSnack,
                              onPolkitFallback: _showGuardInstallDialog,
                            );
                          } finally {
                            if (mounted) setState(() => _installingExtensions = false);
                          }
                        },
                ),
                SizedBox(height: context.space(2)),
                ManualBrowserFallbackTile(
                  browsers: _browsers,
                  guardStatus: _guardStatus,
                  onFeedback: _showSnack,
                  onShowChromeGuide: _showChromeGuideDialog,
                  onShowEdgeGuide: () => _showChromeGuideDialog(isEdge: true),
                  onShowFirefoxGuide: _showFirefoxGuideDialog,
                  onShowGuardTerminal: _showGuardInstallDialog,
                ),
                Divider(height: context.space(7), color: tokens.border),
                _buildExtensionUpdateSection(),
              ],
            ),
          )),

          // 2.2 Filtros de Conteúdo Anti-Distração (inclui Detox Global com Tons de Cinza)
          _section(_focusFiltersKeywords(), _buildFocusFiltersCard()),

          // 2.5 Proteção Permanente do Sistema (Anti-Burla & Remoção Anti-Burla)
          if (!_isAndroid)
            _section(_guardKeywords(), _buildCard(
            id: 'guard',
            title: tr.protecaoPermanenteDoSistemaAntiBurla,
            icon: Icons.security,
            iconColor: tokens.primary,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (_guardStatus?.isFullyActive == true) ...[
                  Container(
                    padding: EdgeInsets.all(context.space(3)),
                    decoration: BoxDecoration(
                      color: tokens.success.withValues(alpha: 0.12),
                      borderRadius: BorderRadius.circular(tokens.radiusSm),
                      border: Border.all(color: tokens.success.withValues(alpha: 0.4), width: tokens.borderWidth),
                    ),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Icon(Icons.verified_user, color: tokens.success, size: 22),
                        SizedBox(width: context.space(2)),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                tr.protecaoDoSistemaAtivaTrancada,
                                style: context.text.bodyMedium?.copyWith(
                                  fontWeight: FontWeight.bold,
                                  color: tokens.success,
                                ),
                              ),
                              SizedBox(height: context.space(1)),
                              Text(
                                tr.politicasForcadasAtivasEmChromeChromium,
                                style: context.text.bodySmall?.copyWith(color: tokens.mutedText, height: 1.3),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                  SizedBox(height: context.space(3)),
                  Wrap(
                    spacing: context.space(2),
                    runSpacing: context.space(2),
                    children: [
                      OutlinedButton.icon(
                        icon: const Icon(Icons.refresh, size: 16),
                        label: Text(tr.reAplicarPoliticasDoSistema),
                        onPressed: () async {
                          final res = await ChronosGuardService.applyPoliciesIfInstalledWithResult();
                          await _loadAll();
                          _showSnack(
                            res.success
                                ? tr.politicasDoSistemaVerificadasERe
                                : (res.message.isNotEmpty
                                    ? res.message
                                    : tr.falhaAoReAplicarPoliticas),
                            res.success,
                          );
                        },
                      ),
                      // Release: the only way out is "Desinstalar Chronos" (removes everything);
                      // removing just the extension is a dev-only tool.
                      if (ChronosProfile.isDev)
                        OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            foregroundColor: tokens.danger,
                            side: BorderSide(color: tokens.danger, width: tokens.borderWidth),
                          ),
                          icon: _removingExtensions
                              ? SizedBox(
                                  width: 16,
                                  height: 16,
                                  child: CircularProgressIndicator(strokeWidth: 2, color: tokens.danger),
                                )
                              : const Icon(Icons.delete_forever_outlined, size: 16),
                          label: Text(_removingExtensions ? tr.removendo : tr.removerExtensaoVerificarAntiCheat),
                          onPressed: _removingExtensions ? null : _handleRemoveExtensionsWithAntiCheat,
                        ),
                    ],
                  ),
                ] else ...[
                  Text(
                    _guardStatus?.isGuardOutdated == true
                        ? tr.oChronosGuardInstaladoPossuiPoliticas
                        : (_isWindows
                            ? tr.guardWindowsGravaPoliticas
                            : tr.oChronosGuardGravaPoliticasPermanentes),
                    style: context.text.bodyMedium?.copyWith(color: tokens.mutedText, height: 1.4),
                  ),
                  SizedBox(height: context.space(3)),
                  Wrap(
                    spacing: context.space(2),
                    runSpacing: context.space(2),
                    children: [
                      FilledButton.icon(
                        icon: const Icon(Icons.admin_panel_settings, size: 16),
                        label: Text(
                          _guardStatus?.isGuardOutdated == true
                              ? (_isWindows
                                  ? tr.atualizarGuardWindows1Clique
                                  : tr.atualizarGuardViaPolkit1Clique)
                              : (_isWindows
                                  ? tr.ativarGuardWindows1Clique
                                  : tr.ativarGuardViaPolkit1Clique),
                        ),
                        onPressed: _installingExtensions
                            ? null
                            : () async {
                                setState(() => _installingExtensions = true);
                                try {
                                  await runUnifiedBrowserSetupFlow(
                                    context,
                                    isAntiCheatActive: _antiCheatState?.isActive ?? false,
                                    onRefresh: _loadAll,
                                    onFeedback: _showSnack,
                                    onPolkitFallback: _showGuardInstallDialog,
                                  );
                                } finally {
                                  if (mounted) setState(() => _installingExtensions = false);
                                }
                              },
                      ),
                      if (!_extensionsRemovedByUser && ChronosProfile.isDev)
                        OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            foregroundColor: tokens.danger,
                            side: BorderSide(color: tokens.danger, width: tokens.borderWidth),
                          ),
                          icon: _removingExtensions
                              ? SizedBox(
                                  width: 16,
                                  height: 16,
                                  child: CircularProgressIndicator(strokeWidth: 2, color: tokens.danger),
                                )
                              : const Icon(Icons.delete_forever_outlined, size: 16),
                          label: Text(tr.removerExtensaoVerificarAntiCheat),
                          onPressed: _removingExtensions ? null : _handleRemoveExtensionsWithAntiCheat,
                        ),
                    ],
                  ),
                ],
              ],
            ),
          )),

          // 3. Modo do Aplicativo
          _section(_appModeKeywords(), _buildCard(
            id: 'app_mode',
            title: tr.modoDoAplicativoCadastro,
            icon: Icons.psychology,
            iconColor: tokens.accent,
            summary: _onboardingState?.appMode == 'PARENTAL' ? tr.controleParental : tr.autoControle,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                LayoutBuilder(
                  builder: (context, constraints) {
                    final isNarrow = constraints.maxWidth < 600;
                    final textColumn = Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          tr.modoAtivoP0(_onboardingState?.appMode == "PARENTAL" ? tr.controleParental : tr.autoControle),
                          style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                        ),
                        SizedBox(height: context.space(1)),
                        Text(
                          _onboardingState?.appMode == 'PARENTAL'
                              ? tr.configuradoComPinEProtecaoParental
                              : tr.focadoEmAutonomiaComprometimentoPessoalE,
                          style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                        ),
                      ],
                    );

                    final button = OutlinedButton.icon(
                      icon: const Icon(Icons.restart_alt, size: 16),
                      label: Text(tr.trocarModoRefazerCadastro),
                      onPressed: _handleResetOnboardingPressed,
                    );

                    if (isNarrow) {
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [textColumn, SizedBox(height: context.space(3)), button],
                      );
                    }

                    return Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Expanded(child: textColumn),
                        SizedBox(width: context.space(4)),
                        button,
                      ],
                    );
                  },
                ),
              ],
            ),
          )),

          // 4. Anti-Burla & Travamento
          _section(_antiCheatKeywords(), _buildCard(
            id: 'anti_cheat',
            title: tr.antiCheatProtecaoContraBurlar,
            icon: Icons.shield,
            iconColor: tokens.warning,
            summary: _antiCheatState?.isActive == true ? tr.antiCheatAtivo : tr.antiCheatOff,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                LayoutBuilder(
                  builder: (context, constraints) {
                    final isNarrow = constraints.maxWidth < 520;
                    final statusColumn = Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          _antiCheatState?.isActive == true
                              ? (_antiCheatState?.mode == 'NUKE'
                                    ? tr.modoNukeAtivoP0SRestantes(_antiCheatState?.nukeRemainingSeconds ?? 0)
                                    : tr.antiCheatAtivoDesafioStayfocusd)
                              : tr.antiCheatDesativado,
                          style: context.text.titleSmall?.copyWith(
                            fontWeight: FontWeight.bold,
                            color: _antiCheatState?.isActive == true ? tokens.warning : tokens.text,
                          ),
                        ),
                        SizedBox(height: context.space(1)),
                        Text(
                          tr.bloqueiaModificacoesDeRegrasAumentoDe,
                          style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                        ),
                      ],
                    );

                    final manageButton = FilledButton.icon(
                      style: _antiCheatState?.isActive == true
                          ? FilledButton.styleFrom(
                              backgroundColor: tokens.danger,
                              foregroundColor: tokens.onDanger,
                            )
                          : null,
                      icon: const Icon(Icons.security, size: 16),
                      label: Text(_antiCheatState?.isActive == true ? tr.gerenciarAntiCheat : tr.ativarAntiCheat),
                      onPressed: () {
                        showDialog(
                          context: context,
                          builder: (ctx) => AntiCheatDialog(
                            onStateChanged: () {
                              _loadAll();
                              widget.onSettingsChanged();
                            },
                          ),
                        );
                      },
                    );

                    if (isNarrow) {
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [statusColumn, SizedBox(height: context.space(3)), manageButton],
                      );
                    }

                    return Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Expanded(child: statusColumn),
                        SizedBox(width: context.space(3)),
                        manageButton,
                      ],
                    );
                  },
                ),
                SizedBox(height: context.space(2)),
                OutlinedButton.icon(
                  icon: const Icon(Icons.edit_note, size: 16),
                  label: Text(tr.textosDoDesafio),
                  onPressed: _antiCheatState?.isActive == true
                      ? () => _showSnack(tr.antiBurlaAtivoOsTextosDo, false)
                      : _editChallengeTexts,
                ),
              ],
            ),
          )),

          // 5. Dados & Resets (dev only: in release they would reset screen time and rules)
          if (ChronosProfile.isDev)
            _section(_localDataKeywords(), _buildCard(
              id: 'local_data',
              title: tr.gerenciamentoDeDadosLocaisOffline,
              icon: Icons.storage,
              iconColor: tokens.info,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    tr.todasAsInformacoesRegrasETempos,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  ),
                  SizedBox(height: context.space(3)),
                  Wrap(
                    spacing: context.space(2),
                    runSpacing: context.space(2),
                    children: [
                      FilledButton.tonalIcon(
                        icon: const Icon(Icons.history_toggle_off, size: 16),
                        label: Text(tr.zerarConsumoDiarioDeHoje),
                        onPressed: () async {
                          final res = await resetDailyUsage();
                          _showSnack(res.message, res.success);
                          widget.onSettingsChanged();
                        },
                      ),
                      OutlinedButton.icon(
                        style: OutlinedButton.styleFrom(
                          foregroundColor: tokens.danger,
                          side: BorderSide(color: tokens.danger, width: tokens.borderWidth),
                        ),
                        icon: const Icon(Icons.restore, size: 16),
                        label: Text(tr.reiniciarBancoDeDadosCompleto),
                        onPressed: () async {
                          final confirm = await showDialog<bool>(
                            context: context,
                            builder: (ctx) => AlertDialog(
                              title: Text(tr.reiniciarBancoDeDados2),
                              content: Text(
                                tr.atencaoIssoIraApagarTodasAs,
                                style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                              ),
                              actions: [
                                TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
                                FilledButton(
                                  style: FilledButton.styleFrom(
                                    backgroundColor: tokens.danger,
                                    foregroundColor: tokens.onDanger,
                                  ),
                                  onPressed: () => Navigator.pop(ctx, true),
                                  child: Text(tr.zerarTudo),
                                ),
                              ],
                            ),
                          );
                          if (confirm == true) {
                            final res = await resetDatabaseFull();
                            _showSnack(res.message, res.success);
                            widget.onSettingsChanged();
                          }
                        },
                      ),
                    ],
                  ),
                ],
              ),
            )),
          if (_visibleSections == 0)
            Padding(
              padding: EdgeInsets.symmetric(vertical: context.space(6)),
              child: Center(
                child: Text(
                  tr.configBuscarNenhum(_query.trim()),
                  textAlign: TextAlign.center,
                  style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Future<void> _showGuardInstallDialog() async {
    await ChronosGuardService.prepareStaging();
    final cmd = ChronosGuardService.getInstallCliCommand();
    if (!mounted) return;
    final tokens = context.tokens;

    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Row(
          children: [
            Icon(Icons.admin_panel_settings, color: tokens.primary),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.instalarProtecaoPermanente)),
          ],
        ),
        content: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 540),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  _isWindows ? tr.guardWindowsEtapaConfigura : tr.estaEtapaConfiguraOsArquivosDe,
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText, height: 1.4),
                ),
                SizedBox(height: context.space(3)),
                Text(
                  tr.comoDesejaProsseguir,
                  style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                ),
                SizedBox(height: context.space(2)),
                Text(
                  tr.opcao1CliqueEmAbrirTerminal,
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText, height: 1.4),
                ),
                SizedBox(height: context.space(3)),
                Container(
                  padding: EdgeInsets.symmetric(horizontal: context.space(3), vertical: context.space(2)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.border, width: tokens.borderWidth),
                  ),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          cmd,
                          style: context.text.labelSmall?.copyWith(
                            fontFamily: tokens.fontMono,
                            color: tokens.text,
                          ),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      A11ySafeTooltip(
                        message: tr.copiarComando,
                        child: IconButton(
                          icon: Icon(Icons.copy, size: 16, color: tokens.primary),
                          onPressed: () {
                            Clipboard.setData(ClipboardData(text: cmd));
                            ScaffoldMessenger.of(
                              context,
                            ).showSnackBar(SnackBar(content: Text(tr.comandoCopiadoParaAAreaDe)));
                          },
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.fechar)),
          OutlinedButton.icon(
            icon: const Icon(Icons.refresh, size: 16),
            label: Text(tr.verificarStatus),
            onPressed: () async {
              await _loadAll();
              if (ctx.mounted) {
                Navigator.pop(ctx);
              }
              if (mounted) {
                _showSnack(
                  _guardStatus?.isFullyActive == true
                      ? tr.protecaoDoSistemaAtivaEConfirmada
                      : tr.protecaoAindaPendenteDeInstalacao,
                  _guardStatus?.isFullyActive == true,
                );
              }
            },
          ),
          FilledButton.icon(
            icon: const Icon(Icons.terminal, size: 16),
            label: Text(tr.abrirTerminal),
            onPressed: () async {
              final launched = await ChronosGuardService.launchInstallerInTerminal();
              if (mounted) {
                if (launched) {
                  _showSnack(tr.terminalAbertoDigiteSuaSenhaNa, true);
                } else {
                  Clipboard.setData(ClipboardData(text: cmd));
                  _showSnack(tr.naoFoiPossivelAbrirOTerminal, false);
                }
              }
            },
          ),
        ],
      ),
    );
  }

  Future<void> _showChromeGuideDialog({bool isEdge = false}) async {
    final path = BrowserExtensionInstaller.getCanonicalExtensionDir();
    if (!mounted) return;
    final tokens = context.tokens;

    BrowserExtensionGuard.markGuideOpened();
    try {
      await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
        title: Row(
          children: [
            Icon(Icons.extension, color: tokens.info),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.ativarNoGoogleChrome)),
          ],
        ),
        content: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 540),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Container(
                  padding: EdgeInsets.all(context.space(3)),
                  decoration: BoxDecoration(
                    color: tokens.info.withValues(alpha: 0.12),
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.info.withValues(alpha: 0.35), width: tokens.borderWidth),
                  ),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Icon(Icons.info_outline, color: tokens.info, size: 20),
                      SizedBox(width: context.space(2)),
                      Expanded(
                        child: Text(
                          tr.oGoogleChromeOficialBloqueiaInjecoes,
                          style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.4),
                        ),
                      ),
                    ],
                  ),
                ),
                SizedBox(height: context.space(4)),
                Text(
                  tr.passoAPassoRapido,
                  style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                ),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '1', tr.cliqueNoBotaoAbrirChromeAbaixo),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '2', isEdge ? tr.passoModoDevEdge : tr.noChromeAtiveAChaveModo),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '3', tr.cliqueNoBotaoCarregarSemCompactacao),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '4', tr.pressioneCtrlVOuSelecioneA),
                SizedBox(height: context.space(3)),
                Container(
                  padding: EdgeInsets.symmetric(horizontal: context.space(3), vertical: context.space(2)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.border, width: tokens.borderWidth),
                  ),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          path,
                          style: context.text.labelSmall?.copyWith(
                            fontFamily: tokens.fontMono,
                            color: tokens.text,
                          ),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      A11ySafeTooltip(
                        message: tr.copiarCaminho,
                        child: IconButton(
                          icon: Icon(Icons.copy, size: 16, color: tokens.primary),
                          onPressed: () {
                            Clipboard.setData(ClipboardData(text: path));
                            ScaffoldMessenger.of(
                              context,
                            ).showSnackBar(SnackBar(content: Text(tr.caminhoCopiadoParaAAreaDe)));
                          },
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.fechar)),
          OutlinedButton.icon(
            icon: const Icon(Icons.download, size: 16),
            label: Text(tr.baixarZip),
            onPressed: () async {
              final zip = await BrowserExtensionInstaller.exportExtensionZipToDownloads();
              if (mounted) {
                _showSnack(
                  zip != null ? tr.arquivoSalvoEmP0(zip) : tr.erroAoGerarZipParaDownloads,
                  zip != null,
                );
              }
            },
          ),
          FilledButton.icon(
            icon: const Icon(Icons.open_in_browser, size: 16),
            label: Text(tr.abrirChrome),
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: path));
              await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(isEdge: isEdge);
              if (mounted) {
                _showSnack(tr.chromeAbertoCaminhoCopiadoParaA, true);
              }
            },
          ),
        ],
      ),
    );
    } finally {
      BrowserExtensionGuard.markGuideClosed();
    }
  }

  void _showFirefoxGuideDialog() {
    final path = BrowserExtensionInstaller.getFirefoxExtensionDir();
    final manifestPath = '$path/manifest.json';
    final tokens = context.tokens;
    showDialog(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Row(
          children: [
            Icon(Icons.extension, color: tokens.warning),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.ativarExtensaoNoFirefox)),
          ],
        ),
        content: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 520),
          child: SingleChildScrollView(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  tr.noFirefoxReleasePadraoAMozilla,
                  style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
                ),
                SizedBox(height: context.space(3)),
                _buildStepItem(ctx, '1', tr.cliqueNoBotaoAbrirFirefoxAbaixo),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '2', tr.cliqueNoBotaoCarregarExtensaoTemporaria),
                SizedBox(height: context.space(2)),
                _buildStepItem(ctx, '3', tr.selecioneOArquivoManifestJsonNa),
                SizedBox(height: context.space(3)),
                Container(
                  padding: EdgeInsets.symmetric(horizontal: context.space(3), vertical: context.space(2)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.border, width: tokens.borderWidth),
                  ),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          manifestPath,
                          style: context.text.labelSmall?.copyWith(
                            fontFamily: tokens.fontMono,
                            color: tokens.text,
                          ),
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                      A11ySafeTooltip(
                        message: tr.copiarCaminho,
                        child: IconButton(
                          icon: Icon(Icons.copy, size: 16, color: tokens.warning),
                          onPressed: () {
                            Clipboard.setData(ClipboardData(text: manifestPath));
                            ScaffoldMessenger.of(context)
                                .showSnackBar(SnackBar(content: Text(tr.caminhoDoManifestJsonCopiado)));
                          },
                        ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.fechar)),
          OutlinedButton.icon(
            icon: const Icon(Icons.download, size: 16),
            label: const Text('Baixar .xpi'),
            onPressed: () async {
              final xpi = await BrowserExtensionInstaller.exportFirefoxExtensionZipToDownloads();
              if (mounted) {
                _showSnack(
                  xpi != null ? tr.arquivoSalvoEmP0(xpi) : tr.erroAoGerarXpiParaDownloads,
                  xpi != null,
                );
              }
            },
          ),
          FilledButton.icon(
            icon: const Icon(Icons.open_in_browser, size: 16),
            label: Text(tr.abrirFirefox),
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: manifestPath));
              await BrowserExtensionInstaller.launchFirefoxWithExtensionGuide();
              if (mounted) {
                _showSnack(tr.firefoxAbertoCaminhoCopiadoParaA, true);
              }
            },
          ),
        ],
      ),
    );
  }

  static Widget _buildStepItem(BuildContext context, String number, String text) {
    final tokens = context.tokens;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          width: 20,
          height: 20,
          alignment: Alignment.center,
          decoration: BoxDecoration(color: tokens.primary, shape: BoxShape.circle),
          child: Text(
            number,
            style: context.text.labelSmall?.copyWith(
              fontWeight: FontWeight.bold,
              fontFamily: tokens.fontMono,
              color: tokens.onPrimary,
            ),
          ),
        ),
        SizedBox(width: context.space(2)),
        Expanded(
          child: Text(
            text,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText, height: 1.3),
          ),
        ),
      ],
    );
  }

  Widget _buildLanguageCard() {
    final tokens = context.tokens;
    final langLabel = kAppLanguages
        .firstWhere((l) => l.$1 == _primaryLanguage, orElse: () => ('', _primaryLanguage))
        .$2;

    return _buildCard(
      id: 'language',
      title: tr.idiomaPrincipalTagsAutocompleteSteamApi,
      icon: Icons.translate_outlined,
      iconColor: tokens.info,
      summary: langLabel,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            tr.asTagsSaoEnviadasEmIngles,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(2)),
          DropdownButtonFormField<String>(
            key: ValueKey(_primaryLanguage),
            initialValue: kAppLanguages.any((l) => l.$1 == _primaryLanguage) ? _primaryLanguage : 'pt-BR',
            isDense: true,
            isExpanded: true,
            decoration: const InputDecoration(
              prefixIcon: Icon(Icons.translate_outlined, size: 18),
              isDense: true,
            ),
            items: [
              for (final (code, label) in kAppLanguages)
                DropdownMenuItem(
                  value: code,
                  child: Text(label, overflow: TextOverflow.ellipsis),
                ),
            ],
            onChanged: (val) {
              if (val != null) _changePrimaryLanguage(val);
            },
          ),
        ],
      ),
    );
  }

  /// Highest installed Chronos extension version per Chromium-family browser profile.
  static Map<String, String> _installedChromiumExtensionVersions() {
    final home = Platform.environment['HOME'] ?? '';
    final out = <String, String>{};
    final browsers = {
      'Chrome': '.config/google-chrome',
      'Chromium': '.config/chromium',
      'Brave': '.config/BraveSoftware/Brave-Browser',
    };
    for (final entry in browsers.entries) {
      final root = Directory('$home/${entry.value}');
      if (!root.existsSync()) continue;
      String? best;
      for (final profile in root.listSync().whereType<Directory>()) {
        final extDir = Directory('${profile.path}/Extensions/${ChronosGuardService.extensionId}');
        if (!extDir.existsSync()) continue;
        for (final v in extDir.listSync().whereType<Directory>()) {
          final ver = v.uri.pathSegments.where((s) => s.isNotEmpty).last.split('_').first;
          if (best == null || compareVersions(a: ver, b: best) > 0) best = ver;
        }
      }
      if (best != null) out[entry.key] = best;
    }
    return out;
  }

  Widget _buildAndroidFirefoxPairingCard() {
    final tokens = context.tokens;
    final token = _androidApiToken;
    final maskedToken = token != null && token.isNotEmpty
        ? '•' * (token.length > 24 ? 24 : token.length)
        : '';

    return _buildCard(
      id: 'android_firefox_pairing',
      title: tr.androidFirefoxPairingTitulo,
      icon: Icons.extension,
      iconColor: tokens.info,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            tr.androidFirefoxPairingDesc,
            style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(3)),
          Container(
            width: double.infinity,
            padding: EdgeInsets.all(context.space(3)),
            decoration: BoxDecoration(
              color: tokens.mutedBg,
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: tokens.border, width: tokens.borderWidth),
            ),
            child: Text(
              tr.androidFirefoxPairingInstrucoes,
              style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.4),
            ),
          ),
          SizedBox(height: context.space(3)),
          Container(
            width: double.infinity,
            padding: EdgeInsets.symmetric(
              horizontal: context.space(3),
              vertical: context.space(2),
            ),
            decoration: BoxDecoration(
              color: tokens.cardBg,
              borderRadius: BorderRadius.circular(tokens.radiusSm),
              border: Border.all(color: tokens.border, width: tokens.borderWidth),
            ),
            child: token == null || token.isEmpty
                ? Text(
                    tr.androidTokenCarregando,
                    style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                  )
                : SelectableText(
                    key: const Key('android_firefox_token_text'),
                    _showAndroidToken ? token : maskedToken,
                    style: context.text.labelMedium?.copyWith(
                      fontFamily: tokens.fontMono,
                      color: tokens.text,
                    ),
                  ),
          ),
          SizedBox(height: context.space(3)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              OutlinedButton.icon(
                key: const Key('android_toggle_token_visibility_btn'),
                icon: Icon(
                  _showAndroidToken ? Icons.visibility_off_outlined : Icons.visibility_outlined,
                  size: 16,
                ),
                label: Text(_showAndroidToken ? tr.androidOcultarToken : tr.androidMostrarToken),
                onPressed: token == null || token.isEmpty
                    ? null
                    : () => setState(() => _showAndroidToken = !_showAndroidToken),
              ),
              FilledButton.icon(
                key: const Key('android_copy_token_btn'),
                icon: _loadingAndroidToken
                    ? SizedBox(
                        width: 16,
                        height: 16,
                        child: CircularProgressIndicator(strokeWidth: 2, color: tokens.onPrimary),
                      )
                    : const Icon(Icons.copy, size: 16),
                label: Text(tr.androidCopiarToken),
                onPressed: _loadingAndroidToken
                    ? null
                    : () async {
                        var current = _androidApiToken;
                        if (current == null || current.isEmpty) {
                          setState(() => _loadingAndroidToken = true);
                          current = await _androidPlatform.getOrCreateLocalApiToken();
                          if (!mounted) return;
                          setState(() {
                            _androidApiToken = current;
                            _loadingAndroidToken = false;
                          });
                        }
                        if (current == null || current.isEmpty) return;
                        await _androidPlatform.copyToClipboard(current);
                        await Clipboard.setData(ClipboardData(text: current));
                        _showSnack(tr.androidTokenCopiado, true);
                      },
              ),
            ],
          ),
        ],
      ),
    );
  }

  /// Parental mode: a child account with admin rights can remove Chronos as root.
  Widget _buildAccountProtectionCard() {
    final tokens = context.tokens;
    final st = ChronosGuardService.accountProtectionStatus();
    final isAdmin = st.isAdmin;
    if (isAdmin == null) {
      return _buildCard(
        id: 'account_protection',
        title: tr.contaDaCriancaTitulo,
        icon: Icons.help_outline,
        iconColor: tokens.warning,
        child: Text(
          tr.contaDaCriancaNaoVerificadaWindows,
          style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
        ),
      );
    }
    final ok = st.isProtected || !isAdmin;
    return _buildCard(
      id: 'account_protection',
      title: tr.contaDaCriancaProtegida,
      icon: ok ? Icons.verified_user : Icons.admin_panel_settings,
      iconColor: ok ? tokens.success : tokens.warning,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            st.isProtected
                ? tr.contaProtegidaDescricao(st.user)
                : isAdmin
                    ? tr.contaEhAdministradoraAviso(st.user)
                    : tr.contaSemAdministrador(st.user),
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          if (isAdmin || st.isProtected) ...[
            SizedBox(height: context.space(2)),
            OutlinedButton.icon(
              icon: Icon(st.isProtected ? Icons.lock_open : Icons.lock, size: 16),
              label: Text(st.isProtected ? tr.devolverAdministrador : tr.protegerEstaConta),
              onPressed: () async {
                final err = await ChronosGuardService.setAccountProtection(!st.isProtected);
                _showSnack(err ?? tr.feitoValeNoProximoLogin, err == null);
                if (mounted) setState(() {});
              },
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildFocusDndSection() {
    final tokens = context.tokens;
    final status = _focusDndStatus;
    final isWindows = Platform.isWindows || status?.reason == 'windows_unsupported';
    final available = !isWindows && (status?.available ?? false);
    final subtitle = isWindows
        ? tr.dndIndisponivelWindows
        : (!available
              ? tr.dndNenhumBackendLinux
              : '${tr.dndDuranteFocoDesc}\n${tr.dndBackendDetectado(status!.backend)}');
    return SwitchListTile(
      key: const ValueKey('focus_dnd_switch'),
      contentPadding: EdgeInsets.zero,
      secondary: const Icon(Icons.do_not_disturb_on_outlined),
      title: Text(tr.dndDuranteFocoTitulo, style: context.text.bodyMedium),
      subtitle: Text(
        subtitle,
        style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
      ),
      value: available && (status?.enabledDuringFocus ?? false),
      onChanged: available
          ? (val) async {
              final res = await setFocusDndEnabled(enabled: val);
              try {
                final next = await getFocusDndStatus();
                if (mounted) setState(() => _focusDndStatus = next);
              } catch (_) {}
              if (mounted && !res.success && res.message.isNotEmpty) {
                _showSnack(res.message, false);
              }
            }
          : null,
    );
  }

  Widget _buildGlobalBreathSection() {
    final tokens = context.tokens;
    final antiCheatActive = _antiCheatState?.isActive == true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          tr.respiroAntesDeAbrir,
          style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold),
        ),
        SizedBox(height: context.space(1)),
        Text(
          tr.respiroAntesDeAbrirDesc,
          style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
        ),
        SizedBox(height: context.space(2)),
        Wrap(
          spacing: 8,
          runSpacing: 6,
          children: [0, 5, 10, 20, 30].map((secs) {
            final locked = antiCheatActive && secs < _globalBreathSeconds;
            final label = secs == 0 ? tr.respiroDesligado : tr.respiroSegundos(secs);
            return ChoiceChip(
              key: ValueKey('global_breath_chip_$secs'),
              label: Text(label),
              selected: _globalBreathSeconds == secs,
              onSelected: locked
                  ? null
                  : (_) => setState(() => _globalBreathSeconds = secs),
            );
          }).toList(),
        ),
        SizedBox(height: context.space(2)),
        OutlinedButton.icon(
          key: const ValueKey('global_breath_apply_btn'),
          icon: const Icon(Icons.done_all_rounded, size: 18),
          label: Text(tr.respiroAplicarATodasRegras),
          onPressed: () async {
            final res = await applyGlobalBreathSeconds(
              breathSeconds: _globalBreathSeconds,
            );
            if (!mounted) return;
            if (res.success) {
              _showSnack(tr.respiroAplicadoATodas(_globalBreathSeconds), true);
            } else {
              final current = getGlobalBreathSeconds().toInt();
              setState(() => _globalBreathSeconds = current);
              _showSnack(
                res.message.isNotEmpty ? res.message : tr.respiroAntiBurlaBloqueado,
                false,
              );
            }
          },
        ),
        if (antiCheatActive) ...[
          SizedBox(height: context.space(1)),
          Text(
            tr.respiroAntiBurlaBloqueado,
            style: context.text.labelSmall?.copyWith(color: tokens.warning),
          ),
        ],
      ],
    );
  }

  Widget _buildGlobalQuotaRemindersSection() {
    final cfg = _globalQuotaReminders ??
        QuotaReminderConfigDto(
          enabled: true,
          percentThresholds: Int64List.fromList([50, 80, 95]),
          remainingMinutesEnabled: true,
          remainingMinutes: Int64List.fromList([5]),
        );
    return QuotaReminderEditor(
      enabled: cfg.enabled,
      percentThresholds: cfg.percentThresholds.map((e) => e.toInt()).toList(),
      remainingMinutesEnabled: cfg.remainingMinutesEnabled,
      remainingMinutes: cfg.remainingMinutes.map((e) => e.toInt()).toList(),
      onChanged: (next) async {
        setState(() => _globalQuotaReminders = next);
        final res = await setGlobalQuotaReminders(config: next);
        if (mounted) {
          _showSnack(
            res.success ? tr.lembretesSalvos : res.message,
            res.success,
          );
        }
      },
    );
  }

  Widget _buildPillSlider({
    Key? sliderKey,
    required String title,
    required double value,
    required double min,
    required double max,
    required int divisions,
    required ValueChanged<double> onChanged,
    required Future<void> Function(double) onChangeEnd,
  }) {
    final tokens = context.tokens;
    final clamped = value.clamp(min, max);
    final pctLabel = '${(clamped * 100).round()}%';
    return Padding(
      padding: EdgeInsets.only(left: context.space(6), top: context.space(1)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  title,
                  style: context.text.bodyMedium?.copyWith(color: tokens.text),
                ),
              ),
              SizedBox(width: context.space(2)),
              Text(
                pctLabel,
                style: context.text.labelMedium?.copyWith(
                  fontFamily: tokens.fontMono,
                  fontWeight: FontWeight.bold,
                  color: tokens.text,
                ),
              ),
            ],
          ),
          Slider(
            key: sliderKey,
            value: clamped,
            min: min,
            max: max,
            divisions: divisions,
            label: pctLabel,
            onChanged: onChanged,
            onChangeEnd: onChangeEnd,
          ),
        ],
      ),
    );
  }

  /// Floating Accessibility pill settings for Android.
  Widget _buildAndroidPillSection() {
    final tokens = context.tokens;
    final on = _safeBool(getDesktopPillEnabled, true);
    final f = _focusFilters;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          key: const Key('android_pill_enabled_switch'),
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.timer_outlined),
          title: Text(tr.pilulaFlutuanteAndroid, style: context.text.bodyLarge),
          subtitle: Text(
            tr.pilulaFlutuanteAndroidDescricao,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          value: on,
          onChanged: (v) async {
            await setDesktopPillEnabled(enabled: v);
            if (Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
              unawaited(AndroidEnforcementService.instance.syncPillNow());
            }
            if (mounted) setState(() {});
          },
        ),
        if (on) ...[
          SwitchListTile(
            key: const Key('android_pill_hide_when_app_open_switch'),
            contentPadding: EdgeInsets.only(left: context.space(6)),
            dense: true,
            title: Text(tr.pilulaEsconderAppAberto, style: context.text.bodyMedium),
            subtitle: Text(
              tr.pilulaEsconderAppAbertoAndroidDescricao,
              style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
            ),
            value: _pillHideWhenAppOpen,
            onChanged: (v) async {
              setState(() => _pillHideWhenAppOpen = v);
              await _savePillSettings({'hideWhenAppOpen': v});
            },
          ),
          if (f != null) ...[
            SwitchListTile(
              key: const Key('android_pill_hide_to_eye_switch'),
              contentPadding: EdgeInsets.only(left: context.space(6)),
              dense: true,
              title: Text(tr.pilulaOlhoAoEsconder, style: context.text.bodyMedium),
              subtitle: Text(
                tr.pilulaOlhoAoEsconderAndroidDescricao,
                style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
              ),
              value: f.hudHideToEye,
              onChanged: (v) => _toggleFocusFilter(hudHideToEye: v),
            ),
            _buildPillSlider(
              sliderKey: const Key('android_pill_alpha_slider'),
              title: tr.pilulaTransparencia,
              value: _pillAlphaDrag ?? f.hudAlpha,
              min: 0.15,
              max: 1.0,
              divisions: 17,
              onChanged: (v) => setState(() => _pillAlphaDrag = v),
              onChangeEnd: (v) async {
                await _toggleFocusFilter(hudAlpha: v, silentSuccess: true);
                if (mounted) setState(() => _pillAlphaDrag = null);
              },
            ),
            _buildPillSlider(
              sliderKey: const Key('android_pill_scale_slider'),
              title: tr.pilulaTamanho,
              value: _pillScaleDrag ?? f.hudScale,
              min: 0.7,
              max: 1.6,
              divisions: 18,
              onChanged: (v) => setState(() => _pillScaleDrag = v),
              onChangeEnd: (v) async {
                await _toggleFocusFilter(hudScale: v, silentSuccess: true);
                if (mounted) setState(() => _pillScaleDrag = null);
              },
            ),
          ],
          Padding(
            padding: EdgeInsets.only(left: context.space(6)),
            child: TextButton.icon(
              key: const Key('android_pill_reset_position_button'),
              icon: const Icon(Icons.restart_alt, size: 16),
              label: Text(tr.pilulaVoltarAoCanto),
              onPressed: () async {
                await _androidPlatform.resetPillPosition();
                _showSnack(tr.pilulaVoltouAoCanto, true);
              },
            ),
          ),
        ],
      ],
    );
  }

  /// The desktop pill (drawn by the daemon; replaced the browser pill).
  Widget _buildDesktopPillSection() {
    final tokens = context.tokens;
    final on = _safeBool(getDesktopPillEnabled, true);
    final f = _focusFilters;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          secondary: const Icon(Icons.timer_outlined),
          title: Text(tr.pilulaNaAreaDeTrabalho, style: context.text.bodyLarge),
          subtitle: Text(
            tr.pilulaNaAreaDeTrabalhoDescricao,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          value: on,
          onChanged: (v) async {
            await setDesktopPillEnabled(enabled: v);
            if (mounted) setState(() {});
          },
        ),
        if (on) ...[
          SwitchListTile(
            contentPadding: EdgeInsets.only(left: context.space(6)),
            dense: true,
            title: Text(tr.pilulaEsconderSemContagem, style: context.text.bodyMedium),
            value: _safeBool(getDesktopPillAutohide, false),
            onChanged: (v) async {
              await setDesktopPillAutohide(enabled: v);
              if (mounted) setState(() {});
            },
          ),
          SwitchListTile(
            key: const Key('pill_auto_hide_fullscreen_switch'),
            contentPadding: EdgeInsets.only(left: context.space(6)),
            dense: true,
            title: Text(tr.pilulaEsconderTelaCheiaCompartilhamento, style: context.text.bodyMedium),
            subtitle: Text(
              tr.pilulaEsconderTelaCheiaCompartilhamentoDescricao,
              style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
            ),
            value: _pillAutoHideFullscreen,
            onChanged: (v) async {
              setState(() => _pillAutoHideFullscreen = v);
              await _savePillSettings({'autoHideFullscreen': v});
            },
          ),
          SwitchListTile(
            key: const Key('pill_hide_when_app_open_switch'),
            contentPadding: EdgeInsets.only(left: context.space(6)),
            dense: true,
            title: Text(tr.pilulaEsconderAppAberto, style: context.text.bodyMedium),
            subtitle: Text(
              tr.pilulaEsconderAppAbertoDescricao,
              style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
            ),
            value: _pillHideWhenAppOpen,
            onChanged: (v) async {
              setState(() => _pillHideWhenAppOpen = v);
              await _savePillSettings({'hideWhenAppOpen': v});
            },
          ),
          if (f != null) ...[
            SwitchListTile(
              contentPadding: EdgeInsets.only(left: context.space(6)),
              dense: true,
              title: Text(tr.pilulaOlhoAoEsconder, style: context.text.bodyMedium),
              subtitle: Text(
                tr.pilulaOlhoAoEsconderDescricao,
                style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
              ),
              value: f.hudHideToEye,
              onChanged: (v) => _toggleFocusFilter(hudHideToEye: v),
            ),
            Padding(
              padding: EdgeInsets.only(left: context.space(6), top: context.space(1)),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          tr.pilulaTransparencia,
                          style: context.text.bodyMedium?.copyWith(color: tokens.text),
                        ),
                      ),
                      SizedBox(width: context.space(2)),
                      Text(
                        '${((_pillAlphaDrag ?? f.hudAlpha) * 100).round()}%',
                        style: context.text.labelMedium?.copyWith(
                          fontFamily: tokens.fontMono,
                          fontWeight: FontWeight.bold,
                          color: tokens.text,
                        ),
                      ),
                    ],
                  ),
                  Slider(
                    value: (_pillAlphaDrag ?? f.hudAlpha).clamp(0.15, 1.0),
                    min: 0.15,
                    max: 1.0,
                    divisions: 17,
                    label: '${((_pillAlphaDrag ?? f.hudAlpha) * 100).round()}%',
                    onChanged: (v) => setState(() => _pillAlphaDrag = v),
                    onChangeEnd: (v) async {
                      await _toggleFocusFilter(hudAlpha: v);
                      if (mounted) setState(() => _pillAlphaDrag = null);
                    },
                  ),
                ],
              ),
            ),
            Padding(
              padding: EdgeInsets.only(left: context.space(6), top: context.space(1)),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          tr.pilulaTamanho,
                          style: context.text.bodyMedium?.copyWith(color: tokens.text),
                        ),
                      ),
                      SizedBox(width: context.space(2)),
                      Text(
                        '${((_pillScaleDrag ?? f.hudScale) * 100).round()}%',
                        style: context.text.labelMedium?.copyWith(
                          fontFamily: tokens.fontMono,
                          fontWeight: FontWeight.bold,
                          color: tokens.text,
                        ),
                      ),
                    ],
                  ),
                  Slider(
                    value: (_pillScaleDrag ?? f.hudScale).clamp(0.7, 1.6),
                    min: 0.7,
                    max: 1.6,
                    divisions: 18,
                    label: '${((_pillScaleDrag ?? f.hudScale) * 100).round()}%',
                    onChanged: (v) => setState(() => _pillScaleDrag = v),
                    onChangeEnd: (v) async {
                      await _toggleFocusFilter(hudScale: v);
                      if (mounted) setState(() => _pillScaleDrag = null);
                    },
                  ),
                ],
              ),
            ),
          ],
          Padding(
            padding: EdgeInsets.only(left: context.space(6)),
            child: TextButton.icon(
              icon: const Icon(Icons.restart_alt, size: 16),
              label: Text(tr.pilulaVoltarAoCanto),
              onPressed: () async {
                await resetDesktopPillPosition();
                _showSnack(tr.pilulaVoltouAoCanto, true);
              },
            ),
          ),
        ],
      ],
    );
  }

  static bool _safeBool(bool Function() f, bool fallback) {
    try {
      return f();
    } catch (_) {
      return fallback;
    }
  }

  /// Chronos add-on version installed in Firefox (newest across profiles).
  static String? _installedFirefoxExtensionVersion() {
    final home = Platform.environment['HOME'] ?? '';
    String? best;
    for (final base in [
      '$home/.mozilla/firefox',
      '$home/.config/mozilla/firefox',
      '$home/snap/firefox/common/.mozilla/firefox', // Ubuntu snap
    ]) {
      final root = Directory(base);
      if (!root.existsSync()) continue;
      for (final profile in root.listSync().whereType<Directory>()) {
        final f = File('${profile.path}/extensions.json');
        if (!f.existsSync()) continue;
        try {
          final addons = (jsonDecode(f.readAsStringSync()) as Map)['addons'] as List;
          for (final a in addons) {
            if (a is Map && a['id'] == 'chronos-focus@chronos.local') {
              final v = a['version']?.toString() ?? '';
              if (v.isNotEmpty && (best == null || compareVersions(a: v, b: best) > 0)) best = v;
            }
          }
        } catch (_) {}
      }
    }
    return best;
  }

  /// Browser extensions follow app updates automatically (toggle) or on demand.
  /// Own challenge texts (one per block, separated by a blank line). They are drawn
  /// together with the built-in texts whenever the challenge mode is activated.
  Future<void> _editChallengeTexts() async {
    final msg = await showDialog<String>(context: context, builder: (_) => const ChallengeTextsDialog());
    if (msg != null && msg.isNotEmpty) _showSnack(msg, true);
  }

  /// Version / auto-update part of the browser extensions card.
  Widget _buildExtensionUpdateSection() {
    final tokens = context.tokens;
    final status = getExtensionUpdateStatus();
    final installed = _installedChromiumExtensionVersions();
    // Live version reported by the extension itself (< 2 min old) beats profile files.
    const names = {
      'chrome': 'Chrome', 'chromium': 'Chromium', 'brave': 'Brave', 'edge': 'Edge',
      'opera': 'Opera', 'vivaldi': 'Vivaldi', 'firefox': 'Firefox',
    };
    try {
      for (final r in getExtensionReports()) {
        if (r.ageSeconds.toInt() > 120 || r.version.isEmpty) continue;
        installed[names[r.browser] ?? r.browser] = r.version;
      }
    } catch (_) {}
    final firefox = installed.remove('Firefox') ?? _installedFirefoxExtensionVersion();
    // Firefox builds carry a 4th signing part (1.1.142.29919989): show X.Y.Z only.
    String short(String v) => v.split('.').take(3).join('.');
    String line(String browser, String version, String latest) {
      final upToDate = latest.isEmpty || compareVersions(a: version, b: latest) >= 0;
      return '$browser: ${short(version)} ${upToDate ? tr.extVersaoAtualizada : tr.extVersaoPendente(short(latest))}';
    }
    final lines = [
      for (final e in installed.entries) line(e.key, e.value, status.latestVersion),
      // Firefox only installs Mozilla-signed versions: compare with the signed one.
      if (firefox != null)
        status.firefoxLatestVersion.isEmpty || compareVersions(a: status.firefoxLatestVersion, b: firefox) <= 0
            ? (compareVersions(a: firefox, b: status.latestVersion) >= 0
                ? line('Firefox', firefox, '')
                : 'Firefox: ${short(firefox)} ${tr.extFirefoxPrecisaAssinar(status.latestVersion)}')
            : line('Firefox', firefox, status.firefoxLatestVersion),
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          tr.atualizacoesDaExtensao,
          style: context.text.labelMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: Text(tr.atualizarExtensoesAutomaticamente, style: context.text.bodyLarge),
          subtitle: Text(
            tr.quandoOChronosForAtualizadoOs,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          value: status.autoUpdate,
          onChanged: (v) async {
            await setExtensionAutoUpdate(enabled: v);
            if (mounted) setState(() {});
          },
        ),
        Text(
          [
            tr.extVersaoDisponivel(status.latestVersion.isEmpty ? '—' : status.latestVersion),
            ...lines,
          ].join('\n'),
          style: context.text.bodySmall?.copyWith(
            color: tokens.mutedText,
            height: 1.5,
            fontFamily: tokens.fontMono,
          ),
        ),
        SizedBox(height: context.space(2)),
        OutlinedButton.icon(
          icon: const Icon(Icons.system_update, size: 16),
          label: Text(tr.atualizarExtensoesAgora),
          onPressed: () async {
            await requestExtensionUpdateNow();
            _showSnack(tr.pedidoEnviadoOChromeInstalaA, true);
            Future.delayed(const Duration(seconds: 15), () {
              if (mounted) setState(() {});
            });
          },
        ),
      ],
    );
  }

  /// YouTube "Mostrar apenas": only videos of the chosen types appear on the home feed
  /// and related list; disallowed Shorts are skipped. Search still shows everything.
  Widget _buildYoutubeShowOnlySection(FocusFiltersDto filters) {
    final types = getYoutubeContentTypes();
    final selected = filters.ytShowOnlyTypes.map((t) => t.toLowerCase()).toSet();

    void setTypes(Set<String> next) {
      final list = next.toList()..sort();
      _toggleFocusFilter(ytShowOnlyTypes: list, ytShowOnlyEnabled: list.isEmpty ? false : filters.ytShowOnlyEnabled);
    }

    return Padding(
      padding: EdgeInsets.symmetric(vertical: context.space(1)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _buildFilterSwitch(
            title: tr.mostrarApenasVideosDestesTipos,
            subtitle: selected.isEmpty ? tr.escolhaAoMenosUmTipoAbaixo : tr.aHomeEOsRelacionadosSo,
            icon: Icons.filter_alt_outlined,
            value: filters.ytShowOnlyEnabled,
            onChanged: (val) {
              if (val && selected.isEmpty) {
                _showSnack(tr.escolhaAoMenosUmTipoAntes, false);
                return;
              }
              _toggleFocusFilter(ytShowOnlyEnabled: val);
            },
          ),
          Padding(
            padding: EdgeInsets.fromLTRB(context.space(3), 0, context.space(3), context.space(2)),
            child: Wrap(
              spacing: context.space(2),
              runSpacing: context.space(2),
              children: [
                for (final t in types)
                  FilterChip(
                    label: Text(t.label),
                    selected: selected.contains(t.id),
                    onSelected: (on) {
                      final next = {...selected};
                      on ? next.add(t.id) : next.remove(t.id);
                      setTypes(next);
                    },
                  ),
              ],
            ),
          ),
          Padding(
            padding: EdgeInsets.symmetric(horizontal: context.space(3)),
            child: Wrap(
              spacing: context.space(2),
              runSpacing: context.space(2),
              children: [
                OutlinedButton.icon(
                  icon: const Icon(Icons.download, size: 16),
                  label: Text(tr.importarDaListaBranca),
                  onPressed: () async {
                    final imported = <String>{};
                    for (final g in await getAllWhitelistGroups()) {
                      try {
                        final decoded = jsonDecode(g.items);
                        if (decoded is Map && decoded['yt_types'] is List) {
                          for (final t in decoded['yt_types']) {
                            final id = t is String ? t : (t is Map ? (t['type'] ?? '').toString() : '');
                            if (id.isNotEmpty) imported.add(id.toLowerCase());
                          }
                        }
                      } catch (_) {}
                    }
                    if (imported.isEmpty) {
                      _showSnack(tr.nenhumTipoDoYoutubeNaLista, false);
                      return;
                    }
                    setTypes({...selected, ...imported});
                  },
                ),
                OutlinedButton.icon(
                  icon: const Icon(Icons.tune, size: 16),
                  label: Text(tr.tiposPorCanalPalavra),
                  onPressed: () async {
                    await showDialog<void>(
                      context: context,
                      builder: (_) => YoutubeCustomTypesDialog(isAndroidOverride: _isAndroid),
                    );
                    if (mounted) setState(() {});
                  },
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  static const List<String> _grayscaleSearchKeywords = [
    'tons de cinza',
    'grayscale',
    'preto e branco',
    'desacelerar',
    'alcance',
    'navegador',
    'pc inteiro',
    'screen shader',
    'detox global',
  ];

  Widget _buildUnifiedGrayscaleControls(FocusFiltersDto filters) {
    final tokens = context.tokens;
    final cfg = _grayscaleConfig ?? _defaultGrayscaleConfig;
    final isManual = cfg.mode == 'manual' || (cfg.mode == 'off' && filters.globalGrayscale);
    final isScheduled = cfg.mode == 'scheduled' || (isManual && _rememberedWindDownOn);
    final timeLabel = _formatHhMm(cfg.scheduleHour, cfg.scheduleMinute);
    final summary = isManual
        ? tr.tonsDeCinzaManualResumo
        : (isScheduled ? timeLabel : tr.tonsDeCinzaDesligado);

    final systemLabel = _isAndroid ? tr.tonsDeCinzaAlcanceAparelhoInteiro : tr.tonsDeCinzaAlcancePcInteiro;
    final systemIcon = _isAndroid ? Icons.smartphone_outlined : Icons.desktop_windows_outlined;

    final scopes = <(String id, String label, IconData icon)>[
      if (!_isAndroid)
        ('browser', tr.tonsDeCinzaAlcanceNavegador, Icons.public),
      ('system', systemLabel, systemIcon),
    ];

    return Padding(
      padding: EdgeInsets.symmetric(vertical: context.space(1)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.monochrome_photos, size: 18, color: tokens.accent),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(
                  tr.tonsDeCinzaTitulo,
                  style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                ),
              ),
              Container(
                padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1) / 2),
                decoration: BoxDecoration(
                  color: tokens.mutedBg,
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(color: tokens.border, width: tokens.borderWidth),
                ),
                child: Text(
                  summary,
                  style: context.text.labelSmall?.copyWith(
                    fontFamily: tokens.fontMono,
                    color: tokens.mutedText,
                  ),
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(1)),
          Text(
            tr.tonsDeCinzaDescricao,
            style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
          ),
          SizedBox(height: context.space(2)),
          SwitchListTile(
            key: const Key('grayscale_manual_switch'),
            contentPadding: EdgeInsets.zero,
            secondary: const Icon(Icons.contrast),
            title: Text(tr.modoPretoEBrancoGrayscaleDetox, style: context.text.bodyLarge),
            subtitle: Text(
              tr.tonsDeCinzaModoManualDesc,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
            value: isManual,
            onChanged: (val) => _toggleManualGrayscale(cfg, filters, val),
          ),
          SizedBox(height: context.space(2)),
          Text(
            tr.tonsDeCinzaAlcance,
            style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
          ),
          SizedBox(height: context.space(2)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              for (final (scopeId, label, icon) in scopes)
                ChoiceChip(
                  key: Key('grayscale_scope_$scopeId'),
                  avatar: Icon(icon, size: 16),
                  label: Text(label),
                  selected: _isAndroid || (cfg.scope == 'both' ? 'system' : cfg.scope) == scopeId,
                  onSelected: (_) {
                    if (cfg.scope == scopeId) return;
                    _saveGrayscaleConfig(_grayscaleWith(cfg, scope: scopeId));
                  },
                ),
            ],
          ),
          if (!_isAndroid && !cfg.systemSupported) ...[
            SizedBox(height: context.space(2)),
            Text(
              tr.tonsDeCinzaPcIndisponivel,
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
          ],
          if (_isAndroid) ...[
            FutureBuilder<AndroidGrayscaleStatus?>(
              future: _androidGrayscaleStatusFuture ??= _androidPlatform.getGrayscaleStatus(),
              builder: (context, snap) {
                final st = snap.data;
                final bool hasRealPermission = st != null &&
                    (st.mode == 'daltonizer' || st.hasWriteSecureSettings || st.isDeviceOwner);
                final String? text;
                if (st == null) {
                  text = snap.connectionState == ConnectionState.done
                      ? tr.tonsDeCinzaAndroidSemAcessibilidade
                      : null;
                } else if (st.mode == 'daltonizer') {
                  text = tr.tonsDeCinzaAndroidFiltroSistemaAtivo;
                } else if (st.mode == 'overlay' && st.accessibilityActive) {
                  text = tr.tonsDeCinzaAndroidAproximacao;
                } else {
                  text = tr.tonsDeCinzaAndroidSemAcessibilidade;
                }
                if (text == null) return const SizedBox.shrink();
                return Container(
                  width: double.infinity,
                  margin: EdgeInsets.only(top: context.space(2)),
                  padding: EdgeInsets.all(context.space(2)),
                  decoration: BoxDecoration(
                    color: tokens.mutedBg,
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                    border: Border.all(color: tokens.border, width: tokens.borderWidth),
                  ),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        text,
                        style: context.text.bodySmall?.copyWith(color: tokens.mutedText, height: 1.35),
                      ),
                      if (!hasRealPermission) ...[
                        SizedBox(height: context.space(2)),
                        Text(
                          tr.tonsDeCinzaAndroidAdbTitulo,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.text,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                        SizedBox(height: context.space(1)),
                        Text(
                          tr.tonsDeCinzaAndroidAdbPassos,
                          style: context.text.bodySmall?.copyWith(
                            color: tokens.mutedText,
                            height: 1.35,
                          ),
                        ),
                        SizedBox(height: context.space(1)),
                        Container(
                          width: double.infinity,
                          padding: EdgeInsets.symmetric(
                            horizontal: context.space(2),
                            vertical: context.space(1),
                          ),
                          decoration: BoxDecoration(
                            color: tokens.cardBg,
                            borderRadius: BorderRadius.circular(tokens.radiusSm),
                            border: Border.all(color: tokens.border, width: tokens.borderWidth),
                          ),
                          child: Row(
                            children: [
                              Expanded(
                                child: SelectableText(
                                  tr.tonsDeCinzaAndroidComandoAdb,
                                  style: context.text.bodySmall?.copyWith(
                                    fontFamily: tokens.fontMono,
                                    color: tokens.text,
                                  ),
                                ),
                              ),
                              A11ySafeTooltip(
                                message: tr.tonsDeCinzaAndroidComandoAdb,
                                child: IconButton(
                                  key: const Key('android_grayscale_copy_adb_button'),
                                  icon: const Icon(Icons.copy, size: 16),
                                  onPressed: () {
                                    Clipboard.setData(
                                      ClipboardData(text: tr.tonsDeCinzaAndroidComandoAdb),
                                    );
                                    _showSnack(tr.tonsDeCinzaAndroidComandoCopiado, true);
                                  },
                                ),
                              ),
                            ],
                          ),
                        ),
                        SizedBox(height: context.space(2)),
                        OutlinedButton.icon(
                          key: const Key('android_grayscale_verify_button'),
                          icon: const Icon(Icons.verified_user_outlined, size: 16),
                          label: Text(tr.tonsDeCinzaAndroidVerificar),
                          onPressed: _verifyingAndroidGrayscale
                              ? null
                              : _verifyAndroidGrayscalePermission,
                        ),
                      ],
                    ],
                  ),
                );
              },
            ),
          ],
          SizedBox(height: context.space(2)),
          SwitchListTile(
            key: const Key('grayscale_scheduled_switch'),
            contentPadding: EdgeInsets.zero,
            secondary: const Icon(Icons.bedtime_outlined),
            title: Text(tr.tonsDeCinzaHoraDeDesacelerar, style: context.text.bodyLarge),
            subtitle: Text(
              tr.tonsDeCinzaHoraDeDesacelerarDesc(cfg.transitionMinutes),
              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
            ),
            value: isScheduled,
            onChanged: (val) {
              if (isManual && !val && _rememberedWindDownOn) {
                setState(() => _rememberedWindDownOn = false);
                return;
              }
              _saveGrayscaleConfig(
                _grayscaleWith(cfg, mode: val ? 'scheduled' : 'off'),
                nextWindDownRemembered: val,
              );
            },
          ),
          SizedBox(height: context.space(2)),
          Wrap(
            spacing: context.space(3),
            runSpacing: context.space(2),
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              Text(
                tr.tonsDeCinzaHorarioAlvo,
                style: context.text.bodyMedium?.copyWith(color: tokens.text, fontWeight: FontWeight.w600),
              ),
              OutlinedButton.icon(
                key: const Key('grayscale_time_button'),
                icon: const Icon(Icons.schedule, size: 16),
                label: Text(
                  timeLabel,
                  style: context.text.bodyMedium?.copyWith(
                    fontFamily: tokens.fontMono,
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
                onPressed: () async {
                  final picked = await _pickWindDownTime(cfg.scheduleHour, cfg.scheduleMinute);
                  if (picked == null || !mounted) return;
                  // Anti-Burla (only moving the time earlier) is enforced by the backend;
                  // a refusal reverts the state and shows the snackbar.
                  await _saveGrayscaleConfig(
                    _grayscaleWith(
                      cfg,
                      scheduleHour: picked.hour,
                      scheduleMinute: picked.minute,
                    ),
                  );
                },
              ),
              if (cfg.currentIntensity > 0.001)
                Text(
                  tr.tonsDeCinzaIntensidadeAtual((cfg.currentIntensity * 100).round()),
                  style: context.text.bodySmall?.copyWith(
                    fontFamily: tokens.fontMono,
                    color: tokens.mutedText,
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildFocusFiltersCard() {
    final tokens = context.tokens;
    final filters = _focusFilters ?? _defaultFocusFilters;
    final grayCfg = _grayscaleConfig ?? _defaultGrayscaleConfig;
    final grayscaleOn = grayCfg.mode != 'off' || filters.globalGrayscale;
    final safeAlpha = filters.hudAlpha.isFinite ? filters.hudAlpha.clamp(0.15, 1.0) : 0.94;
    final safeScale = filters.hudScale.isFinite ? filters.hudScale.clamp(0.70, 1.60) : 1.0;
    final isSearching = _query.trim().isNotEmpty;
    final expandGlobalForSearch = isSearching &&
        settingsSectionMatches(_query, [
          ..._grayscaleSearchKeywords,
          tr.tonsDeCinzaTitulo,
          tr.tonsDeCinzaDescricao,
          tr.modoPretoEBrancoGrayscaleDetox,
          tr.tonsDeCinzaAlcance,
          tr.tonsDeCinzaHoraDeDesacelerar,
          tr.bloquearNotificacoesEBadges,
          tr.removeSinosVermelhosEAlertasNumericos,
          'detox', 'cinza', 'grayscale', 'notificacoes', 'badges', 'sinos', 'preto e branco',
        ]);
    final expandYtForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.youtubeFocus,
          tr.bloquearYoutubeShorts,
          tr.ocultaCarrosseisDeShortsNaHome,
          tr.bloquearYoutubePlayables,
          tr.ocultaPlayablesDoYoutube,
          tr.ocultarFeedDaHome,
          tr.ocultaTodasAsRecomendacoesAlgoritmicasDa,
          tr.ocultarVideosRelacionadosBarraLateral,
          tr.removeSugestoesDeVideosAoLado,
          tr.ocultarComentariosDoYoutube,
          tr.ocultaTodaASecaoDeComentarios,
          tr.mostrarApenasVideosDestesTipos,
          'youtube', 'shorts', 'playables', 'sidebar', 'comments', 'comentarios', 'feed', 'videos',
        ]);
    final expandIgForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.instagramFocus,
          tr.bloquearInstagramReels,
          tr.removeAAbaEOCarrossel,
          tr.ocultarFeedPrincipalExplore,
          tr.ocultaOFeedInfinitoDePostagens,
          tr.ocultarComentariosDoInstagram,
          tr.ocultaComentariosSobPostagensEVideos,
          'instagram', 'reels', 'explore', 'feed', 'comentarios', 'comments',
        ]);
    final expandTtForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.tiktokFocus,
          tr.bloquearFeedDeVideosRecomendados,
          tr.bloqueiaOFluxoInfinitoDeVideos,
          'tiktok', 'feed', 'videos',
        ]);
    final expandRdForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.redditFocus,
          tr.bloquearFeedPrincipalPopular,
          tr.ocultaATimelineDePostsInfinitos,
          tr.ocultarSecoesDeComentarios,
          tr.ocultaAsArvoresDeDiscussaoE,
          tr.bloquearConteudo18Nsfw,
          tr.escondePostsNsfwNosFeedsE,
          'reddit', 'feed', 'popular', 'comentarios', 'comments', 'nsfw', '+18',
        ]);
    final expandTwForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.xTwitterFocus,
          tr.bloquearTimelineFeedPrincipal,
          tr.ocultaATimelineParaVoceE,
          tr.ocultarAssuntosDoMomentoTrending,
          tr.removeABarraLateralDeTendencias,
          tr.bloquearConteudo18Sensivel,
          tr.escondePostsComMidiaSensivelE,
          'twitter', 'x', 'timeline', 'trending', 'assuntos do momento', 'sensivel',
        ]);
    final expandLiForSearch = isSearching &&
        settingsSectionMatches(_query, [
          tr.linkedinFocus,
          tr.bloquearFeedDeNoticiasDoLinkedin,
          tr.ocultaATimelineDePostagensPara,
          'linkedin', 'feed', 'noticias',
        ]);

    return _buildCard(
      id: 'focus_filters',
      title: tr.filtrosDeConteudoAntiDistracaoPor,
      icon: Icons.filter_alt_outlined,
      iconColor: tokens.accent,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            tr.configureFiltrosDeCssEHtml,
            style: context.text.bodyMedium?.copyWith(color: tokens.mutedText),
          ),
          if (_isAndroid) ...[
            SizedBox(height: context.space(3)),
            Container(
              width: double.infinity,
              padding: EdgeInsets.all(context.space(3)),
              decoration: BoxDecoration(
                color: tokens.info.withValues(alpha: 0.12),
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                border: Border.all(color: tokens.info.withValues(alpha: 0.4), width: tokens.borderWidth),
              ),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Icon(Icons.info_outline, color: tokens.info, size: 20),
                  SizedBox(width: context.space(2)),
                  Expanded(
                    child: Text(
                      tr.filtrosFocoAvisoAndroid,
                      style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.4),
                    ),
                  ),
                ],
              ),
            ),
          ],
          SizedBox(height: context.space(4)),

          // 🌐 DETOX GLOBAL (PRIMEIRO) — inclui Tons de cinza unificado
          _buildPlatformSection(
            id: 'global',
            title: tr.detoxGlobalTodosOsSites,
            icon: Icons.public,
            color: tokens.primary,
            values: [grayscaleOn, filters.globalBlockNotifications],
            onAll: _toggleGlobalDetoxAll,
            forceExpanded: expandGlobalForSearch,
            children: [
              _buildUnifiedGrayscaleControls(filters),
              Divider(color: tokens.border, height: context.space(3)),
              _buildFilterSwitch(
                title: tr.bloquearNotificacoesEBadges,
                subtitle: tr.removeSinosVermelhosEAlertasNumericos,
                icon: Icons.notifications_off_outlined,
                value: filters.globalBlockNotifications,
                onChanged: (val) => _toggleFocusFilter(globalBlockNotifications: val),
              ),
            ],
          ),

          // 🔴 YOUTUBE FOCUS
          _buildPlatformSection(
            id: 'youtube',
            title: tr.youtubeFocus,
            icon: Icons.play_circle_filled,
            color: tokens.danger,
            forceExpanded: expandYtForSearch,
            values: [
              filters.ytBlockShorts,
              filters.ytBlockPlayables,
              filters.ytEducationalMode,
              filters.ytBlockSidebar,
              filters.ytBlockComments,
            ],
            onAll: (v) => _toggleFocusFilter(
              ytBlockShorts: v,
              ytBlockPlayables: v,
              ytEducationalMode: v,
              ytBlockSidebar: v,
              ytBlockComments: v,
            ),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearYoutubeShorts,
                subtitle: tr.ocultaCarrosseisDeShortsNaHome,
                icon: Icons.movie_filter_outlined,
                value: filters.ytBlockShorts,
                onChanged: (val) => _toggleFocusFilter(ytBlockShorts: val),
              ),
              _buildFilterSwitch(
                title: tr.bloquearYoutubePlayables,
                subtitle: tr.ocultaPlayablesDoYoutube,
                icon: Icons.sports_esports_outlined,
                value: filters.ytBlockPlayables,
                onChanged: (val) => _toggleFocusFilter(ytBlockPlayables: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarFeedDaHome,
                subtitle: tr.ocultaTodasAsRecomendacoesAlgoritmicasDa,
                icon: Icons.school_outlined,
                value: filters.ytEducationalMode,
                onChanged: (val) => _toggleFocusFilter(ytEducationalMode: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarVideosRelacionadosBarraLateral,
                subtitle: tr.removeSugestoesDeVideosAoLado,
                icon: Icons.view_sidebar_outlined,
                value: filters.ytBlockSidebar,
                onChanged: (val) => _toggleFocusFilter(ytBlockSidebar: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarComentariosDoYoutube,
                subtitle: tr.ocultaTodaASecaoDeComentarios,
                icon: Icons.speaker_notes_off_outlined,
                value: filters.ytBlockComments,
                onChanged: (val) => _toggleFocusFilter(ytBlockComments: val),
              ),
              _buildYoutubeShowOnlySection(filters),
            ],
          ),

          // 📸 INSTAGRAM FOCUS
          _buildPlatformSection(
            id: 'instagram',
            title: tr.instagramFocus,
            icon: Icons.camera_alt,
            color: tokens.accent,
            forceExpanded: expandIgForSearch,
            values: [filters.igBlockReels, filters.igBlockFeed, filters.igBlockComments],
            onAll: (v) => _toggleFocusFilter(igBlockReels: v, igBlockFeed: v, igBlockComments: v),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearInstagramReels,
                subtitle: tr.removeAAbaEOCarrossel,
                icon: Icons.slow_motion_video,
                value: filters.igBlockReels,
                onChanged: (val) => _toggleFocusFilter(igBlockReels: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarFeedPrincipalExplore,
                subtitle: tr.ocultaOFeedInfinitoDePostagens,
                icon: Icons.dynamic_feed_outlined,
                value: filters.igBlockFeed,
                onChanged: (val) => _toggleFocusFilter(igBlockFeed: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarComentariosDoInstagram,
                subtitle: tr.ocultaComentariosSobPostagensEVideos,
                icon: Icons.speaker_notes_off_outlined,
                value: filters.igBlockComments,
                onChanged: (val) => _toggleFocusFilter(igBlockComments: val),
              ),
            ],
          ),

          // 🎵 TIKTOK FOCUS
          _buildPlatformSection(
            id: 'tiktok',
            title: tr.tiktokFocus,
            icon: Icons.music_note,
            color: tokens.info,
            forceExpanded: expandTtForSearch,
            values: [filters.ttBlockFeed],
            onAll: (v) => _toggleFocusFilter(ttBlockFeed: v),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearFeedDeVideosRecomendados,
                subtitle: tr.bloqueiaOFluxoInfinitoDeVideos,
                icon: Icons.motion_photos_off_outlined,
                value: filters.ttBlockFeed,
                onChanged: (val) => _toggleFocusFilter(ttBlockFeed: val),
              ),
            ],
          ),

          // 🤖 REDDIT FOCUS
          _buildPlatformSection(
            id: 'reddit',
            title: tr.redditFocus,
            icon: Icons.forum,
            color: tokens.warning,
            forceExpanded: expandRdForSearch,
            values: [filters.rdBlockFeed, filters.rdBlockComments, filters.rdBlockNsfw],
            onAll: (v) => _toggleFocusFilter(rdBlockFeed: v, rdBlockComments: v, rdBlockNsfw: v),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearFeedPrincipalPopular,
                subtitle: tr.ocultaATimelineDePostsInfinitos,
                icon: Icons.dashboard_outlined,
                value: filters.rdBlockFeed,
                onChanged: (val) => _toggleFocusFilter(rdBlockFeed: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarSecoesDeComentarios,
                subtitle: tr.ocultaAsArvoresDeDiscussaoE,
                icon: Icons.speaker_notes_off_outlined,
                value: filters.rdBlockComments,
                onChanged: (val) => _toggleFocusFilter(rdBlockComments: val),
              ),
              _buildFilterSwitch(
                title: tr.bloquearConteudo18Nsfw,
                subtitle: tr.escondePostsNsfwNosFeedsE,
                icon: Icons.no_adult_content,
                value: filters.rdBlockNsfw,
                onChanged: (val) => _toggleFocusFilter(rdBlockNsfw: val),
              ),
            ],
          ),

          // 🐦 TWITTER / X FOCUS
          _buildPlatformSection(
            id: 'twitter',
            title: tr.xTwitterFocus,
            icon: Icons.flutter_dash,
            color: tokens.info,
            forceExpanded: expandTwForSearch,
            values: [filters.twBlockFeed, filters.twBlockTrends, filters.twBlockSensitive],
            onAll: (v) => _toggleFocusFilter(twBlockFeed: v, twBlockTrends: v, twBlockSensitive: v),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearTimelineFeedPrincipal,
                subtitle: tr.ocultaATimelineParaVoceE,
                icon: Icons.timeline,
                value: filters.twBlockFeed,
                onChanged: (val) => _toggleFocusFilter(twBlockFeed: val),
              ),
              _buildFilterSwitch(
                title: tr.ocultarAssuntosDoMomentoTrending,
                subtitle: tr.removeABarraLateralDeTendencias,
                icon: Icons.trending_up,
                value: filters.twBlockTrends,
                onChanged: (val) => _toggleFocusFilter(twBlockTrends: val),
              ),
              _buildFilterSwitch(
                title: tr.bloquearConteudo18Sensivel,
                subtitle: tr.escondePostsComMidiaSensivelE,
                icon: Icons.no_adult_content,
                value: filters.twBlockSensitive,
                onChanged: (val) => _toggleFocusFilter(twBlockSensitive: val),
              ),
            ],
          ),

          // 💼 LINKEDIN FOCUS
          _buildPlatformSection(
            id: 'linkedin',
            title: tr.linkedinFocus,
            icon: Icons.business_center,
            color: tokens.primary,
            forceExpanded: expandLiForSearch,
            values: [filters.liBlockFeed],
            onAll: (v) => _toggleFocusFilter(liBlockFeed: v),
            children: [
              _buildFilterSwitch(
                title: tr.bloquearFeedDeNoticiasDoLinkedin,
                subtitle: tr.ocultaATimelineDePostagensPara,
                icon: Icons.article_outlined,
                value: filters.liBlockFeed,
                onChanged: (val) => _toggleFocusFilter(liBlockFeed: val),
              ),
            ],
          ),
          Divider(height: context.space(6), color: tokens.border),

          // 🎮 LAUNCHERS & JOGOS (STEAM API + GENERIC LAUNCHERS)
          if (!_isAndroid) ...[
            ..._buildLauncherSection(filters),
            Divider(height: context.space(6), color: tokens.border),
          ],

          // 🎯 HUD FLUTUANTE NOS NAVEGADORES
          _buildPlatformHeader(tr.hudFlutuanteNosNavegadoresPilula, Icons.layers_outlined, tokens.info),
          if (_isAndroid)
            Padding(
              padding: EdgeInsets.only(bottom: context.space(2)),
              child: Text(
                tr.funcionaApenasNoFirefoxAndroidComExtensao,
                style: context.text.labelSmall?.copyWith(color: tokens.warning),
              ),
            ),
          _buildHudSlider(
            icon: Icons.opacity,
            title: tr.opacidadeDaPilulaAlfa,
            subtitle: tr.controlaATransparenciaDaPilulaRecolhida,
            value: safeAlpha,
            min: 0.15,
            max: 1.0,
            divisions: 17,
            displayValue: '${(safeAlpha * 100).round()}%',
            onChanged: (val) => setState(() => _focusFilters = _buildUpdatedFilters(hudAlpha: val)),
            onChangeEnd: (val) => _toggleFocusFilter(hudAlpha: val),
          ),
          _buildHudSlider(
            icon: Icons.aspect_ratio_outlined,
            title: tr.tamanhoDaPilula,
            subtitle: tr.ajustaAEscalaDaPilulaE,
            value: safeScale,
            min: 0.70,
            max: 1.60,
            divisions: 18,
            displayValue: '${(safeScale * 100).round()}%',
            onChanged: (val) => setState(() => _focusFilters = _buildUpdatedFilters(hudScale: val)),
            onChangeEnd: (val) => _toggleFocusFilter(hudScale: val),
          ),
          _buildFilterSwitch(
            title: tr.aoEsconderPilulaMostrarIconeDe,
            subtitle: tr.quandoAtivoMinimizarTransformaAPilula,
            icon: Icons.visibility_outlined,
            value: filters.hudHideToEye,
            onChanged: (val) => _toggleFocusFilter(hudHideToEye: val),
          ),
        ],
      ),
    );
  }

  Widget _buildHudSlider({
    required IconData icon,
    required String title,
    required String subtitle,
    required double value,
    required double min,
    required double max,
    required int divisions,
    required String displayValue,
    required ValueChanged<double> onChanged,
    required ValueChanged<double> onChangeEnd,
  }) {
    final tokens = context.tokens;
    return Padding(
      padding: EdgeInsets.symmetric(vertical: context.space(1)),
      child: Row(
        children: [
          Icon(icon, size: 22, color: tokens.info),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        title,
                        style: context.text.bodyLarge?.copyWith(
                          fontWeight: FontWeight.w600,
                          color: tokens.text,
                        ),
                      ),
                    ),
                    SizedBox(width: context.space(2)),
                    Text(
                      displayValue,
                      style: context.text.labelLarge?.copyWith(
                        fontWeight: FontWeight.bold,
                        fontFamily: tokens.fontMono,
                        color: tokens.text,
                      ),
                    ),
                  ],
                ),
                Text(subtitle, style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
                Slider(
                  value: value,
                  min: min,
                  max: max,
                  divisions: divisions,
                  label: displayValue,
                  onChanged: onChanged,
                  onChangeEnd: onChangeEnd,
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  List<Widget> _buildLauncherSection(FocusFiltersDto filters) {
    final tokens = context.tokens;
    final acLocked = _isAntiCheatActive;
    final tagSuggestions = _popularTagItems
        .where((t) => !filters.launcherBlockedTags.any((b) => b.toLowerCase() == t.canonicalEn.toLowerCase()))
        .take(12)
        .map(
          (t) => _LauncherSuggestionOption(
            value: t.canonicalEn,
            label: t.displayName,
            secondaryLabel: t.displayName.toLowerCase() != t.canonicalEn.toLowerCase() ? t.canonicalEn : null,
          ),
        )
        .toList();

    final tagAutocompleteOptions = _tagAutocomplete
        .where((t) => !filters.launcherBlockedTags.any((b) => b.toLowerCase() == t.canonicalEn.toLowerCase()))
        .map(
          (t) => _LauncherSuggestionOption(
            value: t.canonicalEn,
            label: t.displayName,
            secondaryLabel: t.displayName.toLowerCase() != t.canonicalEn.toLowerCase() ? t.canonicalEn : null,
          ),
        )
        .toList();

    final gameAutocompleteOptions = _gameAutocomplete
        .where((g) => !filters.launcherBlockedNames.any((b) => b.toLowerCase() == g.title.toLowerCase()))
        .map(
          (g) => _LauncherSuggestionOption(
            value: g.title,
            label: g.title,
            secondaryLabel: g.appId > 0 ? '${g.source} • #${g.appId}' : g.source,
            imageUrl: g.tinyImage.isNotEmpty ? g.tinyImage : null,
          ),
        )
        .toList();

    return [
      _buildPlatformSection(
        id: 'launchers',
        title: tr.launchersJogosSteamApiHeroicEpic,
        icon: Icons.sports_esports_outlined,
        color: tokens.warning,
        values: [filters.launcherFilterEnabled],
        onAll: (val) {
          if (!val && acLocked) {
            _showSnack(tr.antiCheatAtivoDesativeOAnti3, false);
            return;
          }
          _toggleFocusFilter(launcherFilterEnabled: val);
        },
        children: [
          if (acLocked)
            Padding(
              padding: EdgeInsets.only(bottom: context.space(2)),
              child: Container(
                padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1)),
                decoration: BoxDecoration(
                  color: tokens.warning.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(color: tokens.warning.withValues(alpha: 0.5), width: tokens.borderWidth),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.lock, size: 12, color: tokens.warning),
                    SizedBox(width: context.space(1)),
                    Flexible(
                      child: Text(
                        tr.antiCheatAtivoRemocaoBloqueada,
                        style: context.text.labelSmall?.copyWith(
                          fontWeight: FontWeight.w700,
                          color: tokens.warning,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          _buildFilterSwitch(
            title: tr.ativarFiltroEmLaunchersLojasDe,
            subtitle: tr.bloqueiaJogosEmExecucaoPaginasDe,
            icon: Icons.shield_outlined,
            value: filters.launcherFilterEnabled,
            onChanged: (val) {
              if (!val && acLocked) {
                _showSnack(tr.antiCheatAtivoDesativeOAnti3, false);
                return;
              }
              _toggleFocusFilter(launcherFilterEnabled: val);
            },
          ),
          SizedBox(height: context.space(2)),
          _buildTermListEditor(
            label: tr.tagsProibidasSteamApi,
            hint: tr.buscarTagNaSteamApiEx,
            icon: Icons.label_outline,
            accentColor: tokens.warning,
            terms: filters.launcherBlockedTags,
            termDisplayMap: _tagDisplayMap,
            controller: _launcherTagCtrl,
            antiCheatActive: acLocked,
            quickSuggestions: tagSuggestions,
            autocompleteOptions: tagAutocompleteOptions,
            loadingAutocomplete: _loadingTagAutocomplete,
            onQueryChanged: _onLauncherTagQueryChanged,
            onAdd: (t) => _addLauncherTerm(isTag: true, rawTerm: t),
            onRemove: (t) => _removeLauncherTerm(isTag: true, term: t),
          ),
          SizedBox(height: context.space(3)),
          _buildTermListEditor(
            label: tr.nomesDeJogosProibidos,
            hint: tr.buscarJogoNaSteamApiEx,
            icon: Icons.videogame_asset_outlined,
            accentColor: tokens.accent,
            terms: filters.launcherBlockedNames,
            controller: _launcherNameCtrl,
            antiCheatActive: acLocked,
            autocompleteOptions: gameAutocompleteOptions,
            loadingAutocomplete: _loadingGameAutocomplete,
            onQueryChanged: _onLauncherGameQueryChanged,
            onAdd: (t) => _addLauncherTerm(isTag: false, rawTerm: t),
            onRemove: (t) => _removeLauncherTerm(isTag: false, term: t),
          ),
          SizedBox(height: context.space(3)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              // The Steam proxy (NSS + .desktop launchers) only exists on Linux.
              if (_isLinux)
                OutlinedButton.icon(
                  onPressed: _configuringLauncherProxy ? null : () => _activateLauncherProxy(true),
                  icon: _configuringLauncherProxy
                      ? const SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2))
                      : const Icon(Icons.security_outlined, size: 16),
                  label: Text(tr.protegerLojaComunidadeDentroDaSteam),
                ),
              OutlinedButton.icon(
                onPressed: _loadingGames
                    ? null
                    : () {
                        if (_gamesExpanded && _installedGames.isNotEmpty) {
                          setState(() => _gamesExpanded = false);
                        } else {
                          _refreshInstalledGames();
                        }
                      },
                icon: _loadingGames
                    ? const SizedBox(width: 14, height: 14, child: CircularProgressIndicator(strokeWidth: 2))
                    : Icon(_gamesExpanded ? Icons.expand_less : Icons.search, size: 16),
                label: Text(
                  _gamesExpanded
                      ? tr.ocultarJogosDetectadosP0(_installedGames.length)
                      : tr.consultarJogosDosLaunchersSteamApi,
                ),
              ),
            ],
          ),
          if (_gamesExpanded) ...[
            SizedBox(height: context.space(3)),
            Container(
              constraints: const BoxConstraints(maxHeight: 240),
              decoration: BoxDecoration(
                color: tokens.mutedBg,
                borderRadius: BorderRadius.circular(tokens.radiusMd),
                border: Border.all(color: tokens.border, width: tokens.borderWidth),
              ),
              child: _loadingGames
                  ? Padding(
                      padding: EdgeInsets.all(context.space(4)),
                      child: const Center(child: CircularProgressIndicator(strokeWidth: 2)),
                    )
                  : (_installedGames.isEmpty
                        ? Padding(
                            padding: EdgeInsets.all(context.space(3)),
                            child: Text(
                              tr.nenhumJogoInstaladoDetectadoNosLaunchers,
                              style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                            ),
                          )
                        : ListView.separated(
                            shrinkWrap: true,
                            padding: EdgeInsets.all(context.space(2)),
                            itemCount: _installedGames.length,
                            separatorBuilder: (_, _) => Divider(height: context.space(3), color: tokens.border),
                            itemBuilder: (_, idx) {
                              final g = _installedGames[idx];
                              final tags = {...g.tags, ...g.genres}.take(6).toList();
                              return Row(
                                children: [
                                  Expanded(
                                    child: Column(
                                      crossAxisAlignment: CrossAxisAlignment.start,
                                      children: [
                                        Text(
                                          '${g.title} • ${g.launcher}',
                                          style: context.text.bodySmall?.copyWith(
                                            fontWeight: FontWeight.w600,
                                            color: tokens.text,
                                          ),
                                        ),
                                        if (tags.isNotEmpty)
                                          Text(
                                            tags.join(', '),
                                            style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
                                            maxLines: 1,
                                            overflow: TextOverflow.ellipsis,
                                          ),
                                      ],
                                    ),
                                  ),
                                  TextButton(
                                    onPressed: () => _addLauncherTerm(isTag: false, rawTerm: g.title),
                                    child: Text(tr.bloquearJogo),
                                  ),
                                ],
                              );
                            },
                          )),
            ),
          ],
        ],
      ),
    ];
  }

  Widget _buildTermListEditor({
    required String label,
    required String hint,
    required IconData icon,
    required Color accentColor,
    required List<String> terms,
    required TextEditingController controller,
    required bool antiCheatActive,
    required ValueChanged<String> onAdd,
    required ValueChanged<String> onRemove,
    Map<String, String> termDisplayMap = const {},
    List<_LauncherSuggestionOption> quickSuggestions = const [],
    List<_LauncherSuggestionOption> autocompleteOptions = const [],
    bool loadingAutocomplete = false,
    ValueChanged<String>? onQueryChanged,
  }) {
    final tokens = context.tokens;
    return Container(
      padding: EdgeInsets.all(context.space(3)),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.border, width: tokens.borderWidth),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(icon, size: 16, color: accentColor),
              SizedBox(width: context.space(2)),
              Expanded(
                child: Text(
                  label,
                  style: context.text.bodyMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                    color: tokens.text,
                  ),
                ),
              ),
            ],
          ),
          SizedBox(height: context.space(2)),
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: controller,
                  style: context.text.bodyMedium?.copyWith(color: tokens.text),
                  decoration: InputDecoration(
                    hintText: hint,
                    isDense: true,
                    suffixIcon: loadingAutocomplete
                        ? Padding(
                            padding: EdgeInsets.all(context.space(2)),
                            child: const SizedBox(
                              width: 14,
                              height: 14,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            ),
                          )
                        : null,
                  ),
                  onChanged: onQueryChanged,
                  onSubmitted: onAdd,
                ),
              ),
              SizedBox(width: context.space(2)),
              FilledButton.tonal(onPressed: () => onAdd(controller.text), child: Text(tr.adicionar)),
            ],
          ),
          if (autocompleteOptions.isNotEmpty) ...[
            SizedBox(height: context.space(2)),
            Container(
              constraints: const BoxConstraints(maxHeight: 190),
              decoration: BoxDecoration(
                color: tokens.cardBg,
                borderRadius: BorderRadius.circular(tokens.radiusSm),
                border: Border.all(color: accentColor.withValues(alpha: 0.45), width: tokens.borderWidth),
              ),
              child: ListView.separated(
                shrinkWrap: true,
                padding: EdgeInsets.symmetric(vertical: context.space(1)),
                itemCount: autocompleteOptions.length,
                separatorBuilder: (_, _) => Divider(height: 1, color: tokens.border),
                itemBuilder: (_, idx) {
                  final opt = autocompleteOptions[idx];
                  return InkWell(
                    onTap: () => onAdd(opt.value),
                    child: Padding(
                      padding: EdgeInsets.symmetric(
                        horizontal: context.space(3),
                        vertical: context.space(2),
                      ),
                      child: Row(
                        children: [
                          if (opt.imageUrl != null) ...[
                            ClipRRect(
                              borderRadius: BorderRadius.circular(tokens.radiusSm),
                              child: Image.network(
                                opt.imageUrl!,
                                width: 46,
                                height: 18,
                                fit: BoxFit.cover,
                                errorBuilder: (_, _, _) => Icon(icon, size: 15, color: accentColor),
                              ),
                            ),
                            SizedBox(width: context.space(2)),
                          ] else ...[
                            Icon(icon, size: 15, color: accentColor),
                            SizedBox(width: context.space(2)),
                          ],
                          Expanded(
                            child: Text(
                              opt.label,
                              style: context.text.bodySmall?.copyWith(
                                fontWeight: FontWeight.w600,
                                color: tokens.text,
                              ),
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                          if (opt.secondaryLabel != null) ...[
                            SizedBox(width: context.space(2)),
                            Text(
                              opt.secondaryLabel!,
                              style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
                            ),
                          ],
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
          ],
          if (terms.isNotEmpty) ...[
            SizedBox(height: context.space(2)),
            Wrap(
              spacing: context.space(2),
              runSpacing: context.space(2),
              children: terms.map((term) {
                final display = termDisplayMap[term] ?? term;
                final labelText = display.toLowerCase() != term.toLowerCase() ? '$display ($term)' : display;
                return A11ySafeTooltip(
                  message: display.toLowerCase() != term.toLowerCase() ? tr.tagCanonicaSteamApiP0(term) : '',
                  child: InputChip(
                    label: Text(labelText, style: context.text.bodySmall?.copyWith(color: tokens.text)),
                    deleteIcon: Icon(
                      antiCheatActive ? Icons.lock_outline : Icons.close,
                      size: 15,
                      color: antiCheatActive ? tokens.warning : null,
                    ),
                    onDeleted: () => onRemove(term),
                  ),
                );
              }).toList(),
            ),
          ],
          if (quickSuggestions.isNotEmpty) ...[
            SizedBox(height: context.space(2)),
            Text(
              tr.sugestoesSteamApi,
              style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
            ),
            SizedBox(height: context.space(1)),
            Wrap(
              spacing: context.space(2),
              runSpacing: context.space(1),
              children: quickSuggestions.map((tag) {
                return A11ySafeTooltip(
                  message: tag.secondaryLabel != null ? tr.enviaP0ParaASteamApi(tag.value) : '',
                  child: ActionChip(
                    label: Text('+ ${tag.label}', style: context.text.labelSmall?.copyWith(color: tokens.text)),
                    visualDensity: VisualDensity.compact,
                    onPressed: () => onAdd(tag.value),
                  ),
                );
              }).toList(),
            ),
          ],
        ],
      ),
    );
  }

  final Set<String> _expandedFilterSections = <String>{'global'};

  /// Collapsible platform section: the title row has a switch that turns every filter
  /// of the platform on/off (on only when all are on) and a chevron to show the list.
  Widget _buildPlatformSection({
    required String id,
    required String title,
    required IconData icon,
    required Color color,
    required List<bool> values,
    required ValueChanged<bool> onAll,
    required List<Widget> children,
    bool forceExpanded = false,
  }) {
    final tokens = context.tokens;
    final disableAnimations = MediaQuery.maybeDisableAnimationsOf(context) ?? false;
    final expanded = forceExpanded || _expandedFilterSections.contains(id);
    final onCount = values.where((v) => v).length;
    final allOn = values.isNotEmpty && onCount == values.length;
    void toggleExpanded() => setState(() {
          if (!_expandedFilterSections.remove(id)) _expandedFilterSections.add(id);
        });
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        InkWell(
          borderRadius: BorderRadius.circular(tokens.radiusSm),
          onTap: toggleExpanded,
          child: Padding(
            padding: EdgeInsets.symmetric(vertical: context.space(1)),
            child: Row(
              children: [
                Icon(icon, size: 18, color: color),
                SizedBox(width: context.space(2)),
                Expanded(
                  child: Text(
                    title,
                    style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
                  ),
                ),
                Text(
                  '$onCount/${values.length}',
                  style: context.text.labelSmall?.copyWith(
                    fontFamily: tokens.fontMono,
                    color: tokens.mutedText,
                  ),
                ),
                SizedBox(width: context.space(2)),
                A11ySafeTooltip(
                  message: allOn ? tr.desativarTodos : tr.ativarTodos,
                  child: Switch(value: allOn, onChanged: onAll),
                ),
                Icon(expanded ? Icons.expand_less : Icons.expand_more, color: tokens.mutedText),
              ],
            ),
          ),
        ),
        AnimatedSize(
          duration: disableAnimations ? Duration.zero : const Duration(milliseconds: 180),
          alignment: Alignment.topCenter,
          child: expanded
              ? Padding(
                  padding: EdgeInsets.only(left: context.space(2), bottom: context.space(2)),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (_isAndroid) ...[
                        Container(
                          width: double.infinity,
                          margin: EdgeInsets.only(bottom: context.space(2)),
                          padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1)),
                          decoration: BoxDecoration(
                            color: tokens.warning.withValues(alpha: 0.10),
                            borderRadius: BorderRadius.circular(tokens.radiusSm),
                          ),
                          child: Row(
                            children: [
                              Icon(Icons.info_outline, size: 14, color: tokens.warning),
                              SizedBox(width: context.space(1)),
                              Expanded(
                                child: Text(
                                  tr.funcionaApenasNoFirefoxAndroidComExtensao,
                                  style: context.text.labelSmall?.copyWith(color: tokens.warning),
                                ),
                              ),
                            ],
                          ),
                        ),
                        if (FocusedBrowserPolicy.serviceById(id) != null)
                          Padding(
                            padding: EdgeInsets.only(bottom: context.space(2)),
                            child: OutlinedButton.icon(
                              key: ValueKey<String>('open_focused_browser_$id'),
                              onPressed: () {
                                Navigator.of(context).push(
                                  MaterialPageRoute<void>(
                                    builder: (_) => FocusedBrowserScreen(
                                      initialServiceId: FocusedBrowserPolicy.serviceById(id)!.id,
                                    ),
                                  ),
                                );
                              },
                              icon: const Icon(Icons.public_rounded, size: 16),
                              label: Text(tr.abrirNoNavegadorFocado),
                            ),
                          ),
                      ],
                      ...children,
                    ],
                  ),
                )
              : const SizedBox(width: double.infinity),
        ),
        Divider(height: context.space(3), color: tokens.border),
      ],
    );
  }

  Widget _buildPlatformHeader(String title, IconData icon, Color color) {
    final tokens = context.tokens;
    return Padding(
      padding: EdgeInsets.only(top: context.space(2), bottom: context.space(2)),
      child: Row(
        children: [
          Icon(icon, size: 18, color: color),
          SizedBox(width: context.space(2)),
          Expanded(
            child: Text(
              title,
              style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildFilterSwitch({
    required String title,
    required String subtitle,
    required IconData icon,
    required bool value,
    required ValueChanged<bool> onChanged,
  }) {
    final tokens = context.tokens;
    final activeIconColor =
        contrastRatio(tokens.primary, tokens.cardBg) >= 3.0 ? tokens.primary : tokens.text;

    return Padding(
      padding: EdgeInsets.symmetric(vertical: context.space(1)),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          Icon(icon, size: 22, color: value ? activeIconColor : tokens.mutedText),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: context.text.bodyLarge?.copyWith(
                    fontWeight: FontWeight.w600,
                    color: tokens.text,
                  ),
                ),
                Text(
                  subtitle,
                  style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
                ),
              ],
            ),
          ),
          SizedBox(width: context.space(2)),
          Switch(value: value, onChanged: onChanged),
        ],
      ),
    );
  }

  Future<void> _applySystemTimezone(String systemTz) async {
    if (_savingTz) return;
    setState(() => _savingTz = true);
    try {
      final res = await setLockedTz(name: systemTz);
      if (!mounted) return;
      if (!res.success) {
        ScaffoldMessenger.of(context).showSnackBar(
          context.feedbackSnackBar(res.message, ok: false),
        );
        return;
      }
      final updated = await getTzStatus();
      if (!mounted) return;
      setState(() => _tzStatus = updated);
    } catch (_) {
    } finally {
      if (mounted) setState(() => _savingTz = false);
    }
  }

  Widget _buildTimezoneCard() {
    final tokens = context.tokens;
    final status = _tzStatus;
    final systemTz = status?.system;
    final showSystemDiff = status != null && status.differs && systemTz != null && systemTz.isNotEmpty;

    return _buildCard(
      id: 'timezone',
      title: tr.fusoHorario,
      icon: Icons.public,
      iconColor: tokens.info,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (status != null) ...[
            Text(tr.chronosUsaOFuso(status.locked), style: context.text.bodyMedium),
            if (showSystemDiff) ...[
              SizedBox(height: context.space(1)),
              Text(
                tr.sistemaEstaEmFuso(systemTz),
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
              ),
              SizedBox(height: context.space(3)),
              OutlinedButton.icon(
                icon: const Icon(Icons.sync, size: 16),
                label: Text(tr.usarFusoDoSistema(systemTz)),
                onPressed: _savingTz ? null : () => _applySystemTimezone(systemTz),
              ),
            ],
          ],
        ],
      ),
    );
  }

  Widget _buildCard({
    String? id,
    required String title,
    required IconData icon,
    required Color iconColor,
    String? summary,
    Widget? summaryWidget,
    bool initiallyExpanded = true,
    bool? forceExpanded,
    required Widget child,
  }) {
    final isSearching = forceExpanded ?? _query.trim().isNotEmpty;
    return CollapsibleSection(
      id: id,
      title: title,
      icon: icon,
      iconColor: iconColor,
      summary: summary,
      summaryWidget: summaryWidget,
      initiallyExpanded: initiallyExpanded,
      forceExpanded: isSearching,
      child: child,
    );
  }
}
