import 'dart:async';
import 'dart:io';

import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';

import '../services/browser_extension_installer.dart';
import '../services/chronos_daemon_service.dart';
import '../services/chronos_guard_service.dart';
import '../services/locked_time_format.dart';
import '../src/rust/api/adult.dart';
import '../src/rust/api/simple.dart' hide formatLockedTs, lockedDayStartUtc;
import 'anti_cheat_dialog.dart';
import 'collapsible_section.dart';

/// Adult content filter: public adult-site list, forced SafeSearch and system-wide
/// family DNS (guard). Parental mode keeps it always on; anti-cheat forbids loosening.
class AdultFilterCard extends StatefulWidget {
  final bool forceExpanded;
  final bool initiallyExpanded;

  @visibleForTesting
  final bool? isAndroidOverride;

  @visibleForTesting
  final bool? isWindowsOverride;

  const AdultFilterCard({
    super.key,
    this.forceExpanded = false,
    this.initiallyExpanded = true,
    this.isAndroidOverride,
    this.isWindowsOverride,
  });

  @override
  State<AdultFilterCard> createState() => _AdultFilterCardState();
}

class _AdultFilterCardState extends State<AdultFilterCard> {
  bool get _isAndroid => widget.isAndroidOverride ?? Platform.isAndroid;
  bool get _isWindows => !_isAndroid && (widget.isWindowsOverride ?? ChronosGuardService.isWindows);

  late AdultFilterDto _f;
  bool _busy = false;
  bool _advancedThresholdsOpen = false;
  final Map<String, double> _draftThresholds = {};
  final _allowCtl = TextEditingController();
  Timer? _domainListPoll;

  @override
  void initState() {
    super.initState();
    _f = getAdultFilter();
    _privateBlock = getPrivateBrowsingBlock();
    _guestBlock = getGuestModeBlock();
    antiCheatStateRevision.addListener(_loadAntiCheat);
    ChronosDaemonEvents.instance.revision.addListener(_onDaemonStateChanged);
    _loadAntiCheat();
    _syncDomainListPoll();
    networkDnsFiltersAdult().then((v) {
      if (mounted) setState(() => _networkFilters = v);
    }).catchError((_) {});
  }

  @override
  void dispose() {
    _domainListPoll?.cancel();
    _domainListPoll = null;
    ChronosDaemonEvents.instance.revision.removeListener(_onDaemonStateChanged);
    antiCheatStateRevision.removeListener(_loadAntiCheat);
    _allowCtl.dispose();
    super.dispose();
  }

  void _syncDomainListPoll() {
    final waitingForList = _f.enabled && _f.useDomainList && _f.domainListSize <= 0;
    if (!waitingForList) {
      _domainListPoll?.cancel();
      _domainListPoll = null;
      return;
    }
    if (_domainListPoll != null && _domainListPoll!.isActive) return;
    _domainListPoll = Timer.periodic(const Duration(seconds: 2), (_) {
      if (!mounted) {
        _domainListPoll?.cancel();
        _domainListPoll = null;
        return;
      }
      try {
        final next = getAdultFilter();
        if (next.domainListSize != _f.domainListSize ||
            next.enabled != _f.enabled ||
            next.useDomainList != _f.useDomainList) {
          setState(() => _f = next);
        }
        if (!next.enabled || !next.useDomainList || next.domainListSize > 0) {
          _domainListPoll?.cancel();
          _domainListPoll = null;
        }
      } catch (_) {}
    });
  }

  void _onDaemonStateChanged() {
    if (!mounted) return;
    try {
      final next = getAdultFilter();
      final priv = getPrivateBrowsingBlock();
      final guest = getGuestModeBlock();
      setState(() {
        _f = next;
        _privateBlock = priv;
        _guestBlock = guest;
        _draftThresholds.clear();
      });
      _syncDomainListPoll();
    } catch (_) {}
    _loadAntiCheat();
  }

  /// The network's DNS (router/provider) already blocks adult sites.
  bool _networkFilters = false;
  bool _antiCheatActive = false;

  late bool _privateBlock;
  late bool _guestBlock;

  Future<void> _loadAntiCheat() async {
    try {
      final s = await getAntiCheatState();
      if (mounted) setState(() => _antiCheatActive = s.isActive);
    } catch (_) {}
  }

  /// Incognito/private windows + guest profiles (user or parents choose; anti-cheat
  /// forbids turning it off). Saved first, then applied by the root guard.
  Future<void> _setPrivateBlock(bool blocked) async {
    setState(() => _busy = true);
    final res = await setPrivateBrowsingBlock(blocked: blocked);
    String? err = res.success ? null : res.message;
    if (err == null) {
      err = await ChronosGuardService.applyPrivateBrowsingBlock(blocked);
      if (err != null) {
        // Guard refused (e.g. password cancelled): keep the saved choice in sync.
        await setPrivateBrowsingBlock(blocked: !blocked);
      }
    }
    if (!mounted) return;
    setState(() {
      _privateBlock = getPrivateBrowsingBlock();
      _busy = false;
    });
    // Unblocked without the extension allowed in incognito: Chrome only shows that
    // toggle now, so explain the grace window.
    if (err == null && !blocked && res.message.isNotEmpty) {
      await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(tr.permitaAExtensaoNoAnonimo),
          content: Text(res.message),
          actions: [
            TextButton(
              onPressed: () {
                Navigator.pop(ctx);
                _openIncognitoPermission();
              },
              child: Text(tr.abrirNosNavegadores),
            ),
            FilledButton(onPressed: () => Navigator.pop(ctx), child: Text(tr.entendi)),
          ],
        ),
      );
      return;
    }
    _snack(err ?? (blocked ? tr.guiaAnonimaBloqueadaNosNavegadores : tr.guiaAnonimaLiberada), err == null);
  }

  /// Guest mode + new browser profiles in Chromium browsers (user or parents choose;
  /// anti-cheat forbids turning it off). Saved first, then applied by the root guard.
  Future<void> _setGuestBlock(bool blocked) async {
    final loc = AppLocalizations.of(context);
    setState(() => _busy = true);
    final res = await setGuestModeBlock(blocked: blocked);
    String? err = res.success ? null : res.message;
    if (err == null) {
      err = await ChronosGuardService.applyGuestModeBlock(blocked);
      if (err != null) {
        // Guard refused (e.g. password cancelled): keep the saved choice in sync.
        await setGuestModeBlock(blocked: !blocked);
      }
    }
    if (!mounted) return;
    setState(() {
      _guestBlock = getGuestModeBlock();
      _busy = false;
    });
    _snack(err ?? (blocked ? loc.modoConvidadoBloqueadoNosNavegadores : loc.modoConvidadoLiberado), err == null);
  }

  /// Opens the Chronos extension page in each Chromium browser so the user can turn on
  /// "Allow in Incognito" (Chrome has no policy for it).
  /// Opens the permission page only in browsers that still lack it: browsers that
  /// reported "allowed" are skipped; closed browsers (no report) are opened.
  Future<void> _openIncognitoPermission() async {
    var skip = <String>{};
    try {
      final acc = getIncognitoAccess();
      skip = acc.reportedBrowsers.where((b) => !acc.deniedBrowsers.contains(b)).toSet();
    } catch (_) {}
    final opened = await BrowserExtensionInstaller.openIncognitoPermissionPages(skip: skip);
    _snack(
      opened.isEmpty
          ? (skip.isNotEmpty ? tr.todosOsNavegadoresJaPermitemAnonimo : tr.nenhumNavegadorChromiumEncontrado)
          : tr.abertoEmP0(opened.join(', ')),
      opened.isNotEmpty || skip.isNotEmpty,
    );
  }

  void _snack(String msg, bool ok) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(context.feedbackSnackBar(msg, ok: ok));
  }

  bool get _screenAiSupported {
    try {
      return screenAiSupported();
    } catch (_) {
      return false;
    }
  }

  static const double _thresholdMin = 0.30;
  static const double _thresholdMax = 0.95;

  static const Map<String, ({double porn, double hentai, double sexy, double combined})> _sensitivityPresets = {
    'explicit': (porn: 0.60, hentai: 0.60, sexy: 0.85, combined: 0.95),
    'balanced': (porn: 0.50, hentai: 0.50, sexy: 0.60, combined: 0.70),
    'strict': (porn: 0.50, hentai: 0.50, sexy: 0.40, combined: 0.55),
  };

  AdultFilterDto _copy({
    bool? enabled,
    bool? useDomainList,
    bool? safeSearch,
    bool? logAttempts,
    List<String>? allowlist,
    bool? dnsProtection,
    String? dnsProvider,
    bool? imageAi,
    bool? screenAi,
    String? screenMode,
    String? screenSensitivity,
    double? screenThresholdPorn,
    double? screenThresholdHentai,
    double? screenThresholdSexy,
    double? screenThresholdCombined,
  }) =>
      AdultFilterDto(
        enabled: enabled ?? _f.enabled,
        useDomainList: useDomainList ?? _f.useDomainList,
        safeSearch: safeSearch ?? _f.safeSearch,
        logAttempts: logAttempts ?? _f.logAttempts,
        allowlist: allowlist ?? _f.allowlist,
        dnsProtection: dnsProtection ?? _f.dnsProtection,
        dnsProvider: dnsProvider ?? _f.dnsProvider,
        imageAi: imageAi ?? _f.imageAi,
        screenAi: screenAi ?? _f.screenAi,
        screenMode: screenMode ?? _f.screenMode,
        screenSensitivity: screenSensitivity ?? _f.screenSensitivity,
        screenThresholdPorn: screenThresholdPorn ?? _f.screenThresholdPorn,
        screenThresholdHentai: screenThresholdHentai ?? _f.screenThresholdHentai,
        screenThresholdSexy: screenThresholdSexy ?? _f.screenThresholdSexy,
        screenThresholdCombined: screenThresholdCombined ?? _f.screenThresholdCombined,
        parentalForced: _f.parentalForced,
        domainListSize: _f.domainListSize,
      );

  static String? _matchingPreset(AdultFilterDto f) {
    const eps = 1e-4;
    for (final entry in _sensitivityPresets.entries) {
      final p = entry.value;
      if ((f.screenThresholdPorn - p.porn).abs() <= eps &&
          (f.screenThresholdHentai - p.hentai).abs() <= eps &&
          (f.screenThresholdSexy - p.sexy).abs() <= eps &&
          (f.screenThresholdCombined - p.combined).abs() <= eps) {
        return entry.key;
      }
    }
    return null;
  }

  static bool _presetWouldLoosen(String presetKey, AdultFilterDto cur) {
    final p = _sensitivityPresets[presetKey];
    if (p == null) return false;
    const eps = 1e-6;
    return p.porn > cur.screenThresholdPorn + eps ||
        p.hentai > cur.screenThresholdHentai + eps ||
        p.sexy > cur.screenThresholdSexy + eps ||
        p.combined > cur.screenThresholdCombined + eps;
  }

  AdultFilterDto _applyPreset(String presetKey) {
    final p = _sensitivityPresets[presetKey]!;
    return _copy(
      screenSensitivity: presetKey,
      screenThresholdPorn: p.porn,
      screenThresholdHentai: p.hentai,
      screenThresholdSexy: p.sexy,
      screenThresholdCombined: p.combined,
    );
  }

  AdultFilterDto _withThreshold(String key, double value) {
    final next = switch (key) {
      'porn' => _copy(screenThresholdPorn: value),
      'hentai' => _copy(screenThresholdHentai: value),
      'sexy' => _copy(screenThresholdSexy: value),
      _ => _copy(screenThresholdCombined: value),
    };
    final matched = _matchingPreset(next) ?? 'custom';
    return AdultFilterDto(
      enabled: next.enabled,
      useDomainList: next.useDomainList,
      safeSearch: next.safeSearch,
      logAttempts: next.logAttempts,
      allowlist: next.allowlist,
      dnsProtection: next.dnsProtection,
      dnsProvider: next.dnsProvider,
      imageAi: next.imageAi,
      screenAi: next.screenAi,
      screenMode: next.screenMode,
      screenSensitivity: matched,
      screenThresholdPorn: next.screenThresholdPorn,
      screenThresholdHentai: next.screenThresholdHentai,
      screenThresholdSexy: next.screenThresholdSexy,
      screenThresholdCombined: next.screenThresholdCombined,
      parentalForced: next.parentalForced,
      domainListSize: next.domainListSize,
    );
  }

  static ({String advanced, String porn, String hentai, String sexy, String combined, String antiCheatHint})
      _thresholdLabels(BuildContext context) => (
            advanced: tr.limiaresAvancado,
            porn: tr.limiarPorn,
            hentai: tr.limiarHentai,
            sexy: tr.limiarSexy,
            combined: tr.limiarCombinado,
            antiCheatHint: tr.limiaresDicaAntiBurla,
          );

  static ({String label, String explicit, String balanced, String strict}) _sensitivityLabels(
    BuildContext context,
  ) {
    final l10n = AppLocalizations.of(context);
    return (
      label: l10n.sensibilidade,
      explicit: l10n.sensibilidadeSoExplicito,
      balanced: l10n.sensibilidadeEquilibrado,
      strict: l10n.sensibilidadeRigoroso,
    );
  }

  Future<void> _save(AdultFilterDto next) async {
    setState(() => _busy = true);
    try {
      final res = await saveAdultFilter(filter: next);
      if (!res.success) {
        _snack(res.message, false);
      } else {
        // System-wide part (Linux root guard): family DNS + browser SafeSearch policies.
        // Android applies the DNS through its local VPN; Windows does not support it yet (R-02).
        String? err;
        if (!_isAndroid && !_isWindows) {
          final saved = getAdultFilter();
          err = await ChronosGuardService.applyFamilyDns(
            provider: saved.enabled && saved.dnsProtection ? saved.dnsProvider : 'off',
            safeSearch: saved.enabled && saved.safeSearch,
          );
        }
        _snack(err ?? res.message, err == null);
      }
    } catch (e) {
      // Never leave the card stuck as busy (e.g. the root guard failed to apply DNS).
      _snack(e.toString(), false);
    }
    if (!mounted) return;
    setState(() {
      _f = getAdultFilter();
      _draftThresholds.clear();
      _busy = false;
    });
    _syncDomainListPoll();
  }

  /// Family DNS replaces the network's DNS for the whole computer/device: warn before enabling.
  Future<bool> _confirmDnsRisk() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.ativarProtecaoPorDns),
        content: Text(
          _isAndroid ? tr.oDnsFamiliaPassaAValerAparelho : tr.oDnsFamiliaPassaAValer,
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: Text(tr.entendiAtivar)),
        ],
      ),
    );
    return ok == true;
  }

  String _fmtTime(int utc) => formatLockedTs(utc, '%d/%m %H:%M');

  @override
  Widget build(BuildContext context) {
    final applied = ChronosGuardService.appliedFamilyDns();
    final attempts = _f.logAttempts ? getAdultAttempts(limit: 8) : const <AdultAttemptDto>[];
    final on = _f.enabled;

    final l10n = AppLocalizations.of(context);
    final parentalSuffix = _f.parentalForced ? l10n.escolhaDosPaisSuffix : '';

    Widget sw(String title, String sub, bool value, ValueChanged<bool>? onChanged, {Key? key}) => SwitchListTile(
          key: key,
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: Text(title, style: context.text.bodyLarge),
          subtitle: Text(sub, style: context.text.bodySmall),
          value: value,
          onChanged: _busy ? null : onChanged,
        );

    final activeLabel = switch (appLocale.value.languageCode) {
      'pt' => 'Ativo',
      'zh' => '已开启',
      _ => 'On',
    };
    final summaryStr = on ? (_f.parentalForced ? tr.parentalPai : activeLabel) : tr.respiroDesligado;

    return CollapsibleSection(
      id: 'adult_filter',
      title: tr.filtroDeConteudoAdulto,
      icon: Icons.no_adult_content,
      iconColor: context.tokens.danger,
      summary: summaryStr,
      forceExpanded: widget.forceExpanded,
      initiallyExpanded: widget.initiallyExpanded,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (_f.parentalForced)
              Text(tr.modoParentalOFiltroFicaSempre,
                  style: context.text.bodySmall?.copyWith(color: context.tokens.warning))
            else
              sw(tr.ativarFiltro, tr.bloqueiaSitesAdultosComATela, on,
                  (v) => _save(_copy(enabled: v))),
            if (!_isAndroid) ...[
              sw(
                l10n.bloquearGuiaAnonima,
                l10n.impedeJanelasAnonimasPrivadas(parentalSuffix),
                _privateBlock,
                _setPrivateBlock,
                key: const ValueKey('private_browsing_switch'),
              ),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  icon: const Icon(Icons.open_in_new, size: 16),
                  label: Text(tr.permitirAExtensaoNoAnonimoAbrir),
                  onPressed: _openIncognitoPermission,
                ),
              ),
              Builder(builder: (_) {
                final acc = getIncognitoAccess();
                if (acc.browsers == 0) return const SizedBox.shrink();
                final ok = acc.denied == 0;
                return Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: Text(
                    ok
                        ? tr.extensaoPermitidaNoAnonimoEmP0(acc.browsers)
                        : tr.extensaoSemPermissaoNoAnonimoEm(acc.denied, acc.browsers, _privateBlock ? '' : tr.guiaAnonimaSeraBloqueadaSuffix),
                    style: context.text.bodySmall?.copyWith(color: ok ? context.tokens.mutedText : context.tokens.warning),
                  ),
                );
              }),
              sw(
                l10n.bloquearModoConvidado,
                l10n.impedeModoConvidadoENovosPerfis(parentalSuffix),
                _guestBlock,
                _setGuestBlock,
                key: const ValueKey('guest_mode_switch'),
              ),
            ],
            if (on && !_f.useDomainList && !_f.safeSearch && (_isWindows || !_f.dnsProtection))
              Padding(
                padding: EdgeInsets.symmetric(vertical: 6),
                child: Row(
                  children: [
                    Icon(Icons.warning_amber_rounded, color: context.tokens.warning, size: 18),
                    SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        _isWindows
                            ? tr.filtroLigadoMasNadaEstaBloqueandoWindows
                            : tr.filtroLigadoMasNadaEstaBloqueando,
                        style: context.text.bodySmall?.copyWith(color: context.tokens.warning),
                      ),
                    ),
                  ],
                ),
              ),
            if (on) ...[
              sw(
                tr.listaDeSitesAdultos,
                _f.domainListSize > 0 ? tr.p0SitesConhecidosAtualizaTodaSemana(_f.domainListSize) : tr.baixandoALista,
                _f.useDomainList,
                (v) => _save(_copy(useDomainList: v)),
              ),
              sw(
                tr.iaDeImagensLocal,
                _isAndroid
                    ? '${tr.desfocaImagensAteUmModeloDe}\n• ${tr.funcionaApenasNoFirefoxAndroidComExtensao}'
                    : tr.desfocaImagensAteUmModeloDe,
                _f.imageAi,
                (v) => _save(_copy(imageAi: v)),
              ),
              sw(
                tr.iaDeImagensNaTelaInteira,
                _screenAiSupported
                    ? tr.iaTelaInteiraDescricao
                    : (_isAndroid ? tr.disponivelApenasNoComputador : tr.iaTelaInteiraNaoSuportada),
                _f.screenAi,
                (v) {
                  if (v && !_screenAiSupported) return;
                  _save(_copy(screenAi: v));
                },
              ),
              if (_f.screenAi) ...[
                Padding(
                  padding: EdgeInsets.only(bottom: context.space(2)),
                  child: SegmentedButton<String>(
                    key: const ValueKey('screen_mode_selector'),
                    segments: [
                      ButtonSegment<String>(
                        value: 'cover',
                        label: Text(tr.cobrirATela),
                      ),
                      ButtonSegment<String>(
                        value: 'censor',
                        label: Text(tr.censurarSoAImagem),
                        enabled: !(_antiCheatActive && _f.screenMode != 'censor'),
                      ),
                    ],
                    selected: {_f.screenMode == 'censor' ? 'censor' : 'cover'},
                    onSelectionChanged: _busy
                        ? null
                        : (sel) {
                            final mode = sel.first;
                            if (mode == _f.screenMode) return;
                            if (_antiCheatActive && _f.screenMode != 'censor' && mode == 'censor') return;
                            _save(_copy(screenMode: mode));
                          },
                  ),
                ),
                Builder(builder: (context) {
                  final labels = _sensitivityLabels(context);
                  final tLabels = _thresholdLabels(context);
                  final matchedPreset = _matchingPreset(_f);

                  Widget thresholdSlider(String key, String title, double savedRaw) {
                    final saved = savedRaw.clamp(_thresholdMin, _thresholdMax);
                    final maxAllowed = _antiCheatActive ? saved : _thresholdMax;
                    final value = (_draftThresholds[key] ?? saved).clamp(_thresholdMin, maxAllowed);
                    final canEdit = !_busy && (!_antiCheatActive || saved > _thresholdMin + 1e-6);
                    double snap(double raw) =>
                        ((raw * 100).roundToDouble() / 100.0).clamp(_thresholdMin, maxAllowed);

                    return Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                title,
                                style: context.text.bodySmall,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            Text(
                              value.toStringAsFixed(2),
                              style: context.text.bodySmall?.copyWith(
                                fontFamily: context.tokens.fontMono,
                                color: context.tokens.mutedText,
                              ),
                            ),
                          ],
                        ),
                        Slider(
                          key: ValueKey('threshold_slider_$key'),
                          min: _thresholdMin,
                          max: _thresholdMax,
                          divisions: 65,
                          value: value,
                          onChanged: canEdit
                              ? (v) => setState(() => _draftThresholds[key] = snap(v))
                              : null,
                          onChangeEnd: canEdit
                              ? (v) {
                                  final clamped = snap(v);
                                  setState(() => _draftThresholds.remove(key));
                                  if ((clamped - saved).abs() < 1e-6) return;
                                  _save(_withThreshold(key, clamped));
                                }
                              : null,
                        ),
                      ],
                    );
                  }

                  return Padding(
                    padding: EdgeInsets.only(bottom: context.space(2)),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          labels.label,
                          style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
                        ),
                        SizedBox(height: context.space(1)),
                        SegmentedButton<String>(
                          key: const ValueKey('screen_sensitivity_selector'),
                          emptySelectionAllowed: true,
                          segments: [
                            ButtonSegment<String>(
                              value: 'explicit',
                              label: Text(labels.explicit, overflow: TextOverflow.ellipsis, maxLines: 1),
                              enabled: !(_antiCheatActive && _presetWouldLoosen('explicit', _f)),
                            ),
                            ButtonSegment<String>(
                              value: 'balanced',
                              label: Text(labels.balanced, overflow: TextOverflow.ellipsis, maxLines: 1),
                              enabled: !(_antiCheatActive && _presetWouldLoosen('balanced', _f)),
                            ),
                            ButtonSegment<String>(
                              value: 'strict',
                              label: Text(labels.strict, overflow: TextOverflow.ellipsis, maxLines: 1),
                              enabled: !(_antiCheatActive && _presetWouldLoosen('strict', _f)),
                            ),
                          ],
                          selected: matchedPreset == null ? const <String>{} : {matchedPreset},
                          onSelectionChanged: _busy
                              ? null
                              : (sel) {
                                  if (sel.isEmpty) return;
                                  final sens = sel.first;
                                  if (sens == matchedPreset) return;
                                  if (_antiCheatActive && _presetWouldLoosen(sens, _f)) return;
                                  _save(_applyPreset(sens));
                                },
                        ),
                        SizedBox(height: context.space(1)),
                        InkWell(
                          key: const ValueKey('screen_thresholds_advanced_toggle'),
                          borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                          onTap: () => setState(() => _advancedThresholdsOpen = !_advancedThresholdsOpen),
                          child: Padding(
                            padding: EdgeInsets.symmetric(vertical: context.space(1)),
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                Text(
                                  tLabels.advanced,
                                  style: context.text.bodySmall?.copyWith(
                                    color: context.tokens.accent,
                                    fontWeight: FontWeight.w600,
                                  ),
                                ),
                                SizedBox(width: context.space(1)),
                                Icon(
                                  _advancedThresholdsOpen ? Icons.expand_less : Icons.expand_more,
                                  size: 18,
                                  color: context.tokens.accent,
                                ),
                              ],
                            ),
                          ),
                        ),
                        if (_advancedThresholdsOpen) ...[
                          if (_antiCheatActive)
                            Padding(
                              padding: EdgeInsets.only(bottom: context.space(1)),
                              child: Text(
                                tLabels.antiCheatHint,
                                style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText),
                              ),
                            ),
                          thresholdSlider('porn', tLabels.porn, _f.screenThresholdPorn),
                          thresholdSlider('hentai', tLabels.hentai, _f.screenThresholdHentai),
                          thresholdSlider('sexy', tLabels.sexy, _f.screenThresholdSexy),
                          thresholdSlider('combined', tLabels.combined, _f.screenThresholdCombined),
                        ],
                      ],
                    ),
                  );
                }),
              ],
              sw(
                tr.safesearchForcado,
                _isAndroid
                    ? '${tr.googleBingEDuckduckgoEmModo}\n• ${tr.funcionaApenasNoFirefoxAndroidComExtensao}'
                    : tr.googleBingEDuckduckgoEmModo,
                _f.safeSearch,
                (v) => _save(_copy(safeSearch: v)),
              ),
              sw(
                _isAndroid ? tr.protecaoPorDnsAparelhoInteiro : tr.protecaoPorDnsComputadorInteiro,
                _isWindows ? tr.dnsFamiliaIndisponivelWindows : tr.usaUmDnsFamiliaEmTodo,
                !_isWindows && _f.dnsProtection,
                _isWindows
                    ? null
                    : (v) async {
                        if (v && !await _confirmDnsRisk()) return;
                        _save(_copy(dnsProtection: v));
                      },
              ),
              // Saved as on (older version/backup): never shown as protection, but it can be
              // cleared. The core still refuses it while Anti-Burla is active.
              if (_isWindows && _f.dnsProtection) ...[
                Text(
                  tr.dnsFamiliaSalvaSemEfeitoWindows,
                  style: context.text.bodySmall?.copyWith(color: context.tokens.warning),
                ),
                TextButton(
                  key: const ValueKey('family_dns_clear_saved'),
                  onPressed: _busy ? null : () => _save(_copy(dnsProtection: false)),
                  child: Text(tr.dnsFamiliaDesligarOpcaoSalva),
                ),
              ],
              if (!_isWindows && _f.dnsProtection)
                Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: DropdownButtonFormField<String>(
                    initialValue: _f.dnsProvider,
                    isDense: true,
                    isExpanded: true,
                    decoration: InputDecoration(labelText: tr.servicoDeDnsFamilia, isDense: true),
                    items: [
                      for (final p in getDnsProviders()) DropdownMenuItem(value: p.id, child: Text(p.label, overflow: TextOverflow.ellipsis)),
                    ],
                    onChanged: _busy ? null : (v) => _save(_copy(dnsProvider: v)),
                  ),
                ),
              // `applied` reads the Linux guard's file: on Android it is always "off".
              if (!(_isAndroid && _f.dnsProtection))
                Text(
                  applied.provider == 'off'
                      ? (_networkFilters
                          ? tr.dnsDoChronosDesligadoMasO
                          : tr.dnsDoSistemaNormalSemDns)
                      : tr.dnsDoSistemaP0AtivoP1(applied.provider, applied.safeSearch ? tr.safesearchNosNavegadoresSuffix : ''),
                  style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
                ),
              sw(
                tr.registrarTentativas,
                tr.anotaDataESiteDeCada(_f.parentalForced ? tr.escolhaDosPaisSuffix : ''),
                _f.logAttempts,
                (v) => _save(_copy(logAttempts: v)),
              ),
              if (attempts.isNotEmpty) ...[
                const SizedBox(height: 4),
                Text(tr.ultimasTentativas, style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
                for (final a in attempts)
                  Text('${_fmtTime(a.atUtc.toInt())} — ${a.site}', style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    icon: const Icon(Icons.history, size: 16),
                    label: Text(tr.verHistoricoCompleto),
                    onPressed: () => showDialog<void>(context: context, builder: (_) => const _AttemptHistoryDialog()),
                  ),
                ),
              ],
              const SizedBox(height: 10),
              Text(tr.excecoesSitesNuncaBloqueadosPorEste,
                  style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
              Wrap(
                spacing: 6,
                children: [
                  for (final a in _f.allowlist)
                    InputChip(
                      label: Text(a),
                      onDeleted: _busy
                          ? null
                          : () => _save(_copy(allowlist: _f.allowlist.where((x) => x != a).toList())),
                    ),
                ],
              ),
              Row(
                children: [
                  Expanded(
                    child: TextField(
                      controller: _allowCtl,
                      decoration: InputDecoration(hintText: tr.exSiteDaEscolaCom, isDense: true),
                    ),
                  ),
                  TextButton(
                    onPressed: _busy
                        ? null
                        : () {
                            final v = _allowCtl.text.trim();
                            if (v.isEmpty) return;
                            _allowCtl.clear();
                            _save(_copy(allowlist: [..._f.allowlist, v]));
                          },
                    child: Text(tr.adicionar),
                  ),
                ],
              ),
            ],
          ],
        ),
      );
  }
}

/// Full attempt log with a period filter (today / 7 days / 30 days / all).
class _AttemptHistoryDialog extends StatefulWidget {
  const _AttemptHistoryDialog();

  @override
  State<_AttemptHistoryDialog> createState() => _AttemptHistoryDialogState();
}

class _AttemptHistoryDialogState extends State<_AttemptHistoryDialog> {
  static List<(String, int?)> get _periods => [(tr.hoje, 0), (tr.t7Dias, 7), (tr.t30Dias, 30), (tr.tudo, null)];
  int _period = 1;
  late final List<AdultAttemptDto> _all = getAdultAttempts(limit: 5000);

  static String _method(String m) => switch (m) {
        'lista' => tr.listaDeSites,
        'reddit' => tr.reddit,
        'imagem' => tr.iaDeImagens,
        'x' => 'X',
        _ => m,
      };

  @override
  Widget build(BuildContext context) {
    final days = _periods[_period].$2;
    final nowUtc = DateTime.now().toUtc().millisecondsSinceEpoch ~/ 1000;
    final fromUtc = days == null
        ? null
        : lockedDayStartUtc(nowUtc) - (days == 0 ? 0 : days - 1) * 86400;
    final items = _all
        .where((a) => fromUtc == null || a.atUtc.toInt() >= fromUtc)
        .toList();
    return AlertDialog(
      title: Text(tr.historicoDeTentativas),
      content: SizedBox(
        width: 520,
        height: 420,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: 8,
              children: [
                for (var i = 0; i < _periods.length; i++)
                  ChoiceChip(
                    label: Text(_periods[i].$1),
                    selected: _period == i,
                    onSelected: (_) => setState(() => _period = i),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            Text(tr.p0TentativaS(items.length), style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
            const SizedBox(height: 4),
            Expanded(
              child: items.isEmpty
                  ? Center(child: Text(tr.nenhumaTentativaNestePeriodo))
                  : ListView.builder(
                      itemCount: items.length,
                      itemBuilder: (_, i) {
                        final a = items[i];
                        return ListTile(
                          dense: true,
                          contentPadding: EdgeInsets.zero,
                          leading: Icon(Icons.block, size: 18, color: context.tokens.danger),
                          title: Text(a.site, style: context.text.bodyMedium),
                          subtitle: Text(
                            '${formatLockedTs(a.atUtc.toInt(), '%d/%m/%Y %H:%M')} • ${_method(a.method)}',
                            style: context.text.labelSmall,
                          ),
                        );
                      },
                    ),
            ),
          ],
        ),
      ),
      actions: [TextButton(onPressed: () => Navigator.pop(context), child: Text(tr.fechar))],
    );
  }
}
