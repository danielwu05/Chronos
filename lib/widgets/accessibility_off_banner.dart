import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';

import '../l10n/app_localizations.dart';
import '../platform/android_platform_services.dart';
import '../theme/theme_context.dart';
import 'chronos_card.dart';

/// Tempo de espera antes de exibir a faixa após `accessibility_changed` com
/// `enabled: false`, evitando falso positivo durante reconexão do serviço.
const Duration kAccessibilityOffDebounce = Duration(seconds: 15);

/// Faixa fixa na aba Tempo (apenas Android) avisando que a Acessibilidade está
/// desligada e oferecendo atalho para ligá-la.
class AccessibilityOffBanner extends StatefulWidget {
  final bool? isAndroid;
  final Future<Map<String, bool>> Function()? getPermissionsStatus;
  final Stream<Map<String, dynamic>> Function()? watchSystemEvents;
  final Future<bool> Function()? openAccessibilitySettings;
  final Future<void> Function(Duration)? wait;

  const AccessibilityOffBanner({
    super.key,
    this.isAndroid,
    this.getPermissionsStatus,
    this.watchSystemEvents,
    this.openAccessibilitySettings,
    this.wait,
  });

  @override
  State<AccessibilityOffBanner> createState() => _AccessibilityOffBannerState();
}

class _AccessibilityOffBannerState extends State<AccessibilityOffBanner>
    with WidgetsBindingObserver {
  bool _visible = false;
  int _eventEpoch = 0;
  StreamSubscription<Map<String, dynamic>>? _systemSub;
  AndroidPlatformServices? _defaultPlatform;

  bool get _isAndroid => widget.isAndroid ?? Platform.isAndroid;

  AndroidPlatformServices get _platform =>
      _defaultPlatform ??= AndroidPlatformServices();

  Future<Map<String, bool>> _readPermissions() =>
      (widget.getPermissionsStatus ?? _platform.getPermissionsStatus)();

  Stream<Map<String, dynamic>> _eventsStream() =>
      (widget.watchSystemEvents ?? _platform.watchSystemEvents)();

  Future<bool> _openSettings() =>
      (widget.openAccessibilitySettings ?? _platform.openAccessibilitySettings)();

  Future<void> _wait(Duration d) =>
      (widget.wait ?? Future<void>.delayed)(d);

  @override
  void initState() {
    super.initState();
    if (!_isAndroid) return;
    WidgetsBinding.instance.addObserver(this);
    _systemSub = _eventsStream().listen(_onSystemEvent, onError: (_) {});
    unawaited(_refresh());
  }

  @override
  void dispose() {
    _eventEpoch++;
    if (_isAndroid) {
      WidgetsBinding.instance.removeObserver(this);
    }
    unawaited(_systemSub?.cancel());
    _systemSub = null;
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!_isAndroid) return;
    if (state == AppLifecycleState.resumed) {
      unawaited(_refresh());
    }
  }

  void _onSystemEvent(Map<String, dynamic> event) {
    if (event['type'] != 'accessibility_changed') return;
    final enabled = event['enabled'];
    if (enabled == true) {
      _eventEpoch++;
      if (_visible && mounted) {
        setState(() => _visible = false);
      }
    } else if (enabled == false) {
      unawaited(_handleDisabledEvent());
    }
  }

  Future<void> _handleDisabledEvent() async {
    final epoch = ++_eventEpoch;
    await _wait(kAccessibilityOffDebounce);
    if (!mounted || epoch != _eventEpoch) return;
    await _refresh();
  }

  Future<void> _refresh() async {
    final epoch = ++_eventEpoch;
    var shouldShow = false;
    try {
      final status = await _readPermissions();
      shouldShow = status['accessibility'] == false;
    } catch (_) {
      shouldShow = false;
    }
    if (!mounted || epoch != _eventEpoch) return;
    if (_visible != shouldShow) {
      setState(() => _visible = shouldShow);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!_isAndroid || !_visible) return const SizedBox.shrink();
    final tokens = context.tokens;
    final l10n = AppLocalizations.of(context);
    return ChronosCard(
      key: const Key('accessibility_off_banner'),
      color: tokens.danger.withValues(alpha: 0.10),
      margin: EdgeInsets.only(bottom: context.space(3)),
      padding: EdgeInsets.symmetric(
        horizontal: context.space(4),
        vertical: context.space(3),
      ),
      child: Row(
        children: [
          Icon(Icons.warning_amber_rounded, color: tokens.danger, size: 22),
          SizedBox(width: context.space(3)),
          Expanded(
            child: Text(
              l10n.acessibilidadeDesligadaFaixa,
              style: context.text.bodyMedium,
            ),
          ),
          SizedBox(width: context.space(2)),
          TextButton(
            onPressed: _openSettings,
            style: TextButton.styleFrom(foregroundColor: tokens.danger),
            child: Text(l10n.acessibilidadeLigar),
          ),
        ],
      ),
    );
  }
}
