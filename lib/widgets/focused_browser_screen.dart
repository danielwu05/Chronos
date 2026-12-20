import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/adult_domain_list.dart';
import 'package:chronos_app/services/android_enforcement_service.dart';
import 'package:chronos_app/services/focused_browser_policy.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:chronos_app/widgets/focused_filters_panel.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:webview_flutter/webview_flutter.dart';

abstract class FocusedBrowserWebViewAdapter {
  void attach({
    required void Function(String url) onPageStarted,
    required void Function(String url) onPageFinished,
    required void Function(String url) onUrlChange,
    required FutureOr<bool> Function(String url) onNavigationRequest,
    void Function(String message)? onYoutubeClassifyMessage,
  });

  Future<void> loadUrl(String url);
  Future<void> runJavaScript(String script);
  Future<bool> canGoBack();
  Future<void> goBack();
  Future<void> reload();
  Widget buildView({Key? key});
}

class PlatformFocusedWebViewAdapter implements FocusedBrowserWebViewAdapter {
  late final WebViewController _controller;
  Future<void>? _channelReadyFuture;

  PlatformFocusedWebViewAdapter() {
    _controller = WebViewController()
      ..setJavaScriptMode(JavaScriptMode.unrestricted);
  }

  @override
  void attach({
    required void Function(String url) onPageStarted,
    required void Function(String url) onPageFinished,
    required void Function(String url) onUrlChange,
    required FutureOr<bool> Function(String url) onNavigationRequest,
    void Function(String message)? onYoutubeClassifyMessage,
  }) {
    if (onYoutubeClassifyMessage != null) {
      _channelReadyFuture = _controller
          .addJavaScriptChannel(
            FocusedBrowserPolicy.youtubeClassifyChannelName,
            onMessageReceived: (JavaScriptMessage msg) {
              onYoutubeClassifyMessage(msg.message);
            },
          )
          .catchError((_) {});
    }
    _controller.setNavigationDelegate(
      NavigationDelegate(
        onPageStarted: onPageStarted,
        onPageFinished: onPageFinished,
        onUrlChange: (change) {
          final url = change.url;
          if (url != null && url.isNotEmpty) {
            onUrlChange(url);
          }
        },
        onNavigationRequest: (request) async {
          final allow = await onNavigationRequest(request.url);
          return allow
              ? NavigationDecision.navigate
              : NavigationDecision.prevent;
        },
      ),
    );
  }

  @override
  Future<void> loadUrl(String url) async {
    final uri = Uri.tryParse(url);
    if (uri == null) return;
    await _channelReadyFuture;
    await _controller.loadRequest(uri);
  }

  @override
  Future<void> runJavaScript(String script) async {
    await _controller.runJavaScript(script);
  }

  @override
  Future<bool> canGoBack() => _controller.canGoBack();

  @override
  Future<void> goBack() => _controller.goBack();

  @override
  Future<void> reload() => _controller.reload();

  @override
  Widget buildView({Key? key}) => WebViewWidget(key: key, controller: _controller);
}

class FocusedBrowserLaunchCoordinator {
  final Future<String?> Function() consumePendingFn;
  final Widget Function(
    String serviceId,
    ValueNotifier<String?> serviceNotifier,
  )? screenBuilder;

  bool _checking = false;
  bool _isOpen = false;
  ValueNotifier<String?>? _activeServiceNotifier;

  FocusedBrowserLaunchCoordinator({
    required this.consumePendingFn,
    this.screenBuilder,
  });

  Future<void> checkPending(NavigatorState? navigator) async {
    if (_checking || navigator == null || !navigator.mounted) return;
    _checking = true;
    try {
      final serviceId = await consumePendingFn();
      if (serviceId == null || serviceId.isEmpty || !navigator.mounted) return;

      if (_isOpen && _activeServiceNotifier != null) {
        _activeServiceNotifier!.value = serviceId;
        return;
      }

      final notifier = ValueNotifier<String?>(serviceId);
      _activeServiceNotifier = notifier;
      _isOpen = true;
      unawaited(
        navigator
            .push(
              MaterialPageRoute<void>(
                builder: (_) =>
                    screenBuilder?.call(serviceId, notifier) ??
                    FocusedBrowserScreen(
                      initialServiceId: serviceId,
                      externalServiceNotifier: notifier,
                    ),
              ),
            )
            .whenComplete(() {
              _isOpen = false;
              if (identical(_activeServiceNotifier, notifier)) {
                _activeServiceNotifier = null;
              }
              notifier.dispose();
            }),
      );
    } catch (_) {
    } finally {
      _checking = false;
    }
  }
}

class FocusedBrowserScreen extends StatefulWidget {
  final String? initialServiceId;
  final ValueNotifier<String?>? externalServiceNotifier;
  final FocusedBrowserWebViewAdapter Function(FocusedServiceSpec)? webViewFactory;
  final Future<String> Function()? loadCoreJsFn;
  final Future<FocusFiltersDto> Function()? getFocusFiltersFn;
  final Future<ForegroundDecisionDto> Function(String identity)? evaluateForegroundFn;
  final Future<bool> Function(String identity, int startUtc, int endUtc)?
      recordUsageIntervalFn;
  final AdultFilterDto Function()? getAdultFilterFn;
  final Future<bool> Function(String url)? openExternalUrlFn;
  final FutureOr<List<String>?> Function(String videoId)? classifyYoutubeFn;
  final DateTime Function()? nowFn;
  final Duration tickInterval;
  /// FB-3: avisa que os filtros mudaram (padrão: `WebBlockServer.filtersChanged`).
  final Stream<void>? filtersChangedStream;
  /// FB-4: grava os filtros vindos do painel flutuante (padrão: `setFocusFilters` do núcleo).
  final Future<ActionFeedback> Function(FocusFiltersDto next)? saveFocusFiltersFn;

  const FocusedBrowserScreen({
    super.key,
    this.initialServiceId,
    this.externalServiceNotifier,
    this.webViewFactory,
    this.loadCoreJsFn,
    this.getFocusFiltersFn,
    this.filtersChangedStream,
    this.saveFocusFiltersFn,
    this.evaluateForegroundFn,
    this.recordUsageIntervalFn,
    this.getAdultFilterFn,
    this.openExternalUrlFn,
    this.classifyYoutubeFn,
    this.nowFn,
    this.tickInterval = const Duration(seconds: 1),
  });

  @override
  State<FocusedBrowserScreen> createState() => _FocusedBrowserScreenState();
}

class _FocusedBrowserBlockState {
  final String targetLabel;
  final String reasonCode;
  final String? customReason;
  final int? secondsUntilUnlock;
  final bool isBreathOnly;

  const _FocusedBrowserBlockState({
    required this.targetLabel,
    required this.reasonCode,
    this.customReason,
    this.secondsUntilUnlock,
    this.isBreathOnly = false,
  });
}

class _FocusedBrowserScreenState extends State<FocusedBrowserScreen> {
  static final RegExp _ytVideoIdPattern = RegExp(r'^[A-Za-z0-9_-]{11}$');

  FocusedServiceSpec? _selectedService;
  FocusedBrowserWebViewAdapter? _adapter;
  String? _coreJs;
  FocusFiltersDto? _filters;
  String _currentUrl = '';
  bool _isLoading = false;
  bool _isOnBlockedPage = false;
  _FocusedBrowserBlockState? _blockedState;
  Timer? _usageTimer;
  DateTime? _lastTickAt;
  bool _tickBusy = false;
  int _pageSessionId = 0;

  @override
  void initState() {
    super.initState();
    _loadFiltersAndCore();
    _filtersSub = (widget.filtersChangedStream ?? WebBlockServer.filtersChanged)
        .listen((_) => unawaited(_onFiltersChanged()));
    widget.externalServiceNotifier?.addListener(_onExternalServiceChanged);
    final initial = FocusedBrowserPolicy.serviceById(widget.initialServiceId);
    if (initial != null) {
      _openService(initial);
    }
  }

  @override
  void didUpdateWidget(covariant FocusedBrowserScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.externalServiceNotifier != widget.externalServiceNotifier) {
      oldWidget.externalServiceNotifier?.removeListener(_onExternalServiceChanged);
      widget.externalServiceNotifier?.addListener(_onExternalServiceChanged);
    }
    if (widget.initialServiceId != oldWidget.initialServiceId &&
        widget.initialServiceId != null) {
      final next = FocusedBrowserPolicy.serviceById(widget.initialServiceId);
      if (next != null && next.id != _selectedService?.id) {
        _openService(next);
      }
    }
  }

  @override
  void dispose() {
    _filtersSub?.cancel();
    _filtersSub = null;
    widget.externalServiceNotifier?.removeListener(_onExternalServiceChanged);
    _usageTimer?.cancel();
    super.dispose();
  }

  void _onExternalServiceChanged() {
    final nextId = widget.externalServiceNotifier?.value;
    final next = FocusedBrowserPolicy.serviceById(nextId);
    if (next != null && next.id != _selectedService?.id && mounted) {
      _openService(next);
    }
  }

  DateTime _now() => (widget.nowFn ?? DateTime.now).call();

  Future<String> _loadCoreJs() async {
    if (_coreJs != null) return _coreJs!;
    final loaded = widget.loadCoreJsFn != null
        ? await widget.loadCoreJsFn!()
        : await rootBundle.loadString('chronos_extension/focus_filters_core.js');
    _coreJs = loaded;
    return loaded;
  }

  StreamSubscription<void>? _filtersSub;
  int _filtersGen = 0;

  /// FB-3: relê os filtros e reaplica na página aberta, sem recarregar. Mudanças seguidas:
  /// só a mais nova injeta (as anteriores desistem ao ver a geração trocada).
  Future<void> _onFiltersChanged() async {
    final gen = ++_filtersGen;
    await _loadFilters();
    if (!mounted || gen != _filtersGen) return;
    await _injectFilters();
  }

  /// FB-4: depois de gravar pelo painel, avisa todos (a própria página reaplica via FB-3,
  /// a extensão/SSE e a guarda de filtro do Android também).
  void _onPanelSaved() {
    if (widget.filtersChangedStream != null) {
      unawaited(_onFiltersChanged());
      return;
    }
    WebBlockServer.nudgeObservers();
    if (Platform.isAndroid && !Platform.environment.containsKey('FLUTTER_TEST')) {
      unawaited(AndroidEnforcementService.instance.syncPillNow());
      unawaited(AndroidEnforcementService.instance.syncFilterGuardNow());
    }
  }

  Future<FocusFiltersDto?> _loadFilters() async {
    try {
      final loaded = widget.getFocusFiltersFn != null
          ? await widget.getFocusFiltersFn!()
          : await getFocusFilters();
      if (mounted) {
        setState(() => _filters = loaded);
      } else {
        _filters = loaded;
      }
      return loaded;
    } catch (_) {
      return _filters;
    }
  }

  Future<void> _loadFiltersAndCore() async {
    await Future.wait(<Future<void>>[
      _loadCoreJs().then((_) {}),
      _loadFilters().then((_) {}),
    ]);
    await _injectFilters();
  }

  Future<ForegroundDecisionDto> _evaluateForeground(String identity) async {
    if (widget.evaluateForegroundFn != null) {
      return widget.evaluateForegroundFn!(identity);
    }
    final nowUtc = widget.nowFn != null
        ? widget.nowFn!().toUtc().millisecondsSinceEpoch ~/ 1000
        : null;
    return evaluateForeground(identity: identity, nowUtc: nowUtc);
  }

  Future<bool> _recordUsageInterval(String identity, int startUtc, int endUtc) {
    if (widget.recordUsageIntervalFn != null) {
      return widget.recordUsageIntervalFn!(identity, startUtc, endUtc);
    }
    return recordUsageInterval(
      identity: identity,
      startUtc: startUtc,
      endUtc: endUtc,
    );
  }

  AdultFilterDto? _currentAdultFilter() {
    if (widget.getAdultFilterFn != null) {
      return widget.getAdultFilterFn!();
    }
    try {
      return getAdultFilter();
    } catch (_) {
      return null;
    }
  }

  Future<bool> _openExternalUrl(String url) async {
    if (widget.openExternalUrlFn != null) {
      return widget.openExternalUrlFn!(url);
    }
    return PlatformServices.current.openUrl(url);
  }

  void _openService(FocusedServiceSpec spec) {
    final adapter = (widget.webViewFactory ??
            (_) => PlatformFocusedWebViewAdapter())(spec);
    adapter.attach(
      onPageStarted: _handlePageStarted,
      onPageFinished: _handlePageFinished,
      onUrlChange: _handleUrlChange,
      onNavigationRequest: _handleNavigationRequest,
      onYoutubeClassifyMessage: (msg) =>
          unawaited(_handleYoutubeClassifyMessage(adapter, msg)),
    );

    _usageTimer?.cancel();
    _pageSessionId++;
    _selectedService = spec;
    _adapter = adapter;
    _currentUrl = spec.startUrl;
    _isLoading = true;
    _isOnBlockedPage = false;
    _blockedState = null;
    _lastTickAt = _now();
    _startUsageTimer();

    if (mounted) {
      setState(() {});
    }

    unawaited(_initialLoadForService(spec, adapter));
  }

  void _applyBlockedState(_FocusedBrowserBlockState nextState) {
    _pageSessionId++;
    if (mounted) {
      setState(() {
        _blockedState = nextState;
        _isOnBlockedPage = true;
        _isLoading = false;
      });
    } else {
      _blockedState = nextState;
      _isOnBlockedPage = true;
      _isLoading = false;
    }
  }

  void _showBlockedDecision(
    FocusedServiceSpec service,
    ForegroundDecisionDto decision,
  ) {
    final disp = decision.displayName?.trim() ?? '';
    final targetLabel = disp.isNotEmpty ? disp : service.displayName;
    _applyBlockedState(
      _FocusedBrowserBlockState(
        targetLabel: targetLabel,
        reasonCode: decision.reason,
        customReason: decision.customReason,
        secondsUntilUnlock: decision.secondsUntilUnlock?.toInt(),
        isBreathOnly: !decision.isBlocked && decision.requiresBreath,
      ),
    );
  }

  Future<void> _initialLoadForService(
    FocusedServiceSpec spec,
    FocusedBrowserWebViewAdapter adapter,
  ) async {
    await _loadFiltersAndCore();
    if (!mounted || _adapter != adapter) return;
    try {
      final decision = await _evaluateForeground(spec.primaryHost);
      if (!mounted || _adapter != adapter) return;
      if (decision.isBlocked || decision.requiresBreath) {
        _showBlockedDecision(spec, decision);
        return;
      }
    } catch (_) {}

    await adapter.loadUrl(spec.startUrl);
  }

  void _startUsageTimer() {
    _usageTimer?.cancel();
    _usageTimer = Timer.periodic(widget.tickInterval, (_) {
      unawaited(_onUsageTick());
    });
  }

  Future<void> _onUsageTick() async {
    final service = _selectedService;
    final adapter = _adapter;
    if (service == null || adapter == null || _tickBusy) return;
    _tickBusy = true;
    try {
      final now = _now();
      final prev = _lastTickAt ?? now.subtract(widget.tickInterval);
      _lastTickAt = now;

      if (_isOnBlockedPage) return;

      final identity =
          FocusedBrowserPolicy.usageIdentityForUrl(_currentUrl, service);
      final endUtc = now.toUtc().millisecondsSinceEpoch ~/ 1000;
      var startUtc = prev.toUtc().millisecondsSinceEpoch ~/ 1000;
      if (startUtc >= endUtc) {
        startUtc = endUtc - 1;
      }

      await _recordUsageInterval(identity, startUtc, endUtc);
      final decision = await _evaluateForeground(identity);
      if (!mounted || _adapter != adapter) return;

      if (decision.isBlocked || decision.requiresBreath) {
        _showBlockedDecision(service, decision);
      }
    } catch (_) {
    } finally {
      _tickBusy = false;
    }
  }

  void _handlePageStarted(String url) {
    _pageSessionId++;
    final uri = Uri.tryParse(url);
    final blocked = uri != null && FocusedBrowserPolicy.isLocalBlockedUri(uri);
    if (mounted) {
      setState(() {
        _currentUrl = url;
        _isLoading = true;
        _isOnBlockedPage = blocked;
      });
    } else {
      _currentUrl = url;
      _isOnBlockedPage = blocked;
    }
    if (!blocked) {
      unawaited(_injectFilters());
    }
  }

  void _handlePageFinished(String url) {
    final uri = Uri.tryParse(url);
    final blocked = uri != null && FocusedBrowserPolicy.isLocalBlockedUri(uri);
    if (mounted) {
      setState(() {
        _currentUrl = url;
        _isLoading = false;
        _isOnBlockedPage = blocked;
      });
    } else {
      _currentUrl = url;
      _isOnBlockedPage = blocked;
    }
    if (!blocked) {
      unawaited(_injectFilters());
    }
  }

  void _handleUrlChange(String url) {
    if (url != _currentUrl) {
      _pageSessionId++;
    }
    final uri = Uri.tryParse(url);
    final blocked = uri != null && FocusedBrowserPolicy.isLocalBlockedUri(uri);
    if (mounted) {
      setState(() {
        _currentUrl = url;
        _isOnBlockedPage = blocked;
      });
    } else {
      _currentUrl = url;
      _isOnBlockedPage = blocked;
    }
    if (!blocked) {
      unawaited(_injectFilters());
    }
  }

  Future<bool> _handleNavigationRequest(String url) async {
    final service = _selectedService;
    final uri = Uri.tryParse(url);
    if (service == null || uri == null) return true;

    final action = FocusedBrowserPolicy.classifyNavigation(
      service: service,
      uri: uri,
    );
    switch (action) {
      case FocusedNavigationAction.blockScheme:
        return false;
      case FocusedNavigationAction.openExternal:
        unawaited(_openExternalUrl(url));
        return false;
      case FocusedNavigationAction.allowInside:
        if (FocusedBrowserPolicy.isLocalBlockedUri(uri)) {
          return true;
        }
        final adult = _currentAdultFilter();
        if (adult != null &&
            adult.enabled &&
            adult.useDomainList &&
            !AdultDomainList.isAllowlisted(uri.host, adult.allowlist) &&
            AdultDomainList.isAdultDomain(uri.host)) {
          _applyBlockedState(
            _FocusedBrowserBlockState(
              targetLabel: uri.host,
              reasonCode: 'adult',
            ),
          );
          return false;
        }
        return true;
    }
  }

  Future<void> _handleYoutubeClassifyMessage(
    FocusedBrowserWebViewAdapter adapter,
    String rawMessage,
  ) async {
    if (!mounted ||
        _adapter != adapter ||
        _selectedService?.id != 'youtube') {
      return;
    }
    final sessionAtStart = _pageSessionId;
    dynamic decoded;
    try {
      decoded = jsonDecode(rawMessage);
    } catch (_) {
      return;
    }
    if (decoded is! Map) return;
    final requestId = decoded['requestId'];
    if (requestId == null) return;
    final pageGen = decoded['pageGen'];
    final pageUrl =
        decoded['pageUrl'] is String ? decoded['pageUrl'] as String : null;
    final rawItems = decoded['items'];
    final items = rawItems is List ? rawItems : const <dynamic>[];

    final results = <Map<String, dynamic>>[];
    var success = true;
    try {
      for (final it in items.take(80)) {
        if (it is! Map) continue;
        final id = it['id'];
        final videoId = it['videoId'];
        if (id is! String ||
            videoId is! String ||
            !_ytVideoIdPattern.hasMatch(videoId)) {
          continue;
        }
        final types = widget.classifyYoutubeFn != null
            ? await widget.classifyYoutubeFn!(videoId)
            : classifyYoutubeCachedOrSpawn(videoId: videoId);
        if (!mounted ||
            _adapter != adapter ||
            sessionAtStart != _pageSessionId) {
          return;
        }
        if (types != null) {
          results.add(<String, dynamic>{
            'id': id,
            'types': types,
            'known': true,
          });
        } else {
          results.add(<String, dynamic>{
            'id': id,
            'types': const <String>[],
            'known': false,
          });
        }
      }
    } catch (_) {
      success = false;
      results.clear();
    }

    if (!mounted || _adapter != adapter || sessionAtStart != _pageSessionId) {
      return;
    }

    final payloadJson = jsonEncode(<String, dynamic>{
      'requestId': requestId,
      'pageGen': ?pageGen,
      'pageUrl': ?pageUrl,
      'success': success,
      'results': results,
    }).replaceAll('\u2028', r'\u2028').replaceAll('\u2029', r'\u2029');

    try {
      await adapter.runJavaScript(
        'window.__chronosOnYoutubeClassifyResult && window.__chronosOnYoutubeClassifyResult($payloadJson);',
      );
    } catch (_) {}
  }

  Future<void> _injectFilters() async {
    final adapter = _adapter;
    if (adapter == null || _isOnBlockedPage) return;
    try {
      final coreJs = await _loadCoreJs();
      final filters = _filters ?? await _loadFilters();
      if (filters == null) return;
      final js = FocusedBrowserPolicy.buildFocusedBrowserBootstrapJs(
        coreJs: coreJs,
        filtersMap: FocusedBrowserPolicy.filtersToJsMap(filters),
      );
      await adapter.runJavaScript(js);
    } catch (_) {}
  }

  void _switchToServiceSelector() {
    _usageTimer?.cancel();
    _pageSessionId++;
    setState(() {
      _selectedService = null;
      _adapter = null;
      _currentUrl = '';
      _isLoading = false;
      _isOnBlockedPage = false;
      _blockedState = null;
    });
  }

  Future<void> _handleBack(FocusedBrowserWebViewAdapter adapter) async {
    if (_blockedState != null || _isOnBlockedPage) {
      if (!mounted) return;
      _switchToServiceSelector();
      return;
    }
    if (await adapter.canGoBack()) {
      await adapter.goBack();
      return;
    }
    if (!mounted) return;
    _switchToServiceSelector();
  }

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final tokens = context.tokens;
    final selected = _selectedService;
    final adapter = _adapter;

    if (selected == null || adapter == null) {
      return Scaffold(
        appBar: AppBar(
          title: Text(tr.navegadorFocadoTitulo),
        ),
        body: SafeArea(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
                child: Text(
                  tr.navegadorFocadoSubtitulo,
                  style: theme.textTheme.bodyMedium?.copyWith(
                    color: cs.onSurfaceVariant,
                  ),
                ),
              ),
              Expanded(
                child: GridView.builder(
                  padding: const EdgeInsets.all(16),
                  gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                    crossAxisCount: 2,
                    crossAxisSpacing: 12,
                    mainAxisSpacing: 12,
                    mainAxisExtent: 180,
                  ),
                  itemCount: FocusedBrowserPolicy.services.length,
                  itemBuilder: (context, index) {
                    final spec = FocusedBrowserPolicy.services[index];
                    final filterOn =
                        FocusedBrowserPolicy.hasActiveFilterForService(
                      spec.id,
                      _filters,
                    );
                    return _ServiceCard(
                      spec: spec,
                      filterActive: filterOn,
                      statusLabel: filterOn
                          ? tr.navegadorFocadoFiltroAtivo
                          : tr.navegadorFocadoSemFiltro,
                      onTap: () => _openService(spec),
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      );
    }

    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) return;
        unawaited(_handleBack(adapter));
      },
      child: Scaffold(
        body: SafeArea(
          child: Column(
            children: [
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
                decoration: BoxDecoration(
                  color: cs.surface,
                  border: Border(
                    bottom: BorderSide(
                      color: cs.outlineVariant.withValues(alpha: 0.4),
                    ),
                  ),
                ),
                child: Row(
                  children: [
                    A11ySafeTooltip(
                      message: tr.navegadorFocadoVoltar,
                      child: IconButton(
                        icon: const Icon(Icons.arrow_back_rounded, size: 20),
                        onPressed: () => unawaited(_handleBack(adapter)),
                      ),
                    ),
                    A11ySafeTooltip(
                      message: tr.navegadorFocadoRecarregar,
                      child: IconButton(
                        icon: const Icon(Icons.refresh_rounded, size: 20),
                        onPressed: () {
                          if (_blockedState != null) {
                            _openService(selected);
                          } else {
                            adapter.reload();
                          }
                        },
                      ),
                    ),
                    Expanded(
                      child: A11ySafeTooltip(
                        message: tr.navegadorFocadoEnderecoLeitura,
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10,
                            vertical: 7,
                          ),
                          decoration: BoxDecoration(
                            color: cs.surfaceContainerHighest.withValues(
                              alpha: 0.55,
                            ),
                            borderRadius: BorderRadius.circular(tokens.radiusMd),
                          ),
                          child: Row(
                            children: [
                              Icon(
                                Icons.lock_outline_rounded,
                                size: 14,
                                color: cs.primary,
                              ),
                              const SizedBox(width: 6),
                              Expanded(
                                child: Text(
                                  _currentUrl.isNotEmpty
                                      ? _currentUrl
                                      : selected.startUrl,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: theme.textTheme.bodySmall?.copyWith(
                                    color: cs.onSurfaceVariant,
                                  ),
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(width: 4),
                    Flexible(
                      child: TextButton.icon(
                        onPressed: _switchToServiceSelector,
                        icon: const Icon(Icons.apps_rounded, size: 18),
                        label: Text(
                          tr.navegadorFocadoTrocarServico,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: theme.textTheme.labelMedium,
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              if (_isLoading && _blockedState == null)
                const LinearProgressIndicator(minHeight: 2),
              Expanded(
                child: _blockedState != null
                    ? _FocusedBrowserBlockView(
                        blocked: _blockedState!,
                        onBackToGrid: _switchToServiceSelector,
                      )
                    : Stack(
                        children: [
                          Positioned.fill(
                            child: adapter.buildView(
                              key: ValueKey<String>('focused_webview_${selected.id}'),
                            ),
                          ),
                          FocusedFiltersPanel(
                            loadFilters: () async => (await _loadFilters())!,
                            saveFilters: (next) => widget.saveFocusFiltersFn != null
                                ? widget.saveFocusFiltersFn!(next)
                                : setFocusFilters(filters: next),
                            onSaved: _onPanelSaved,
                          ),
                        ],
                      ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _FocusedBrowserBlockView extends StatelessWidget {
  final _FocusedBrowserBlockState blocked;
  final VoidCallback onBackToGrid;

  const _FocusedBrowserBlockView({
    required this.blocked,
    required this.onBackToGrid,
  });

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final tokens = context.tokens;
    final accent = blocked.isBreathOnly ? tokens.warning : cs.error;
    final badgeText = blocked.isBreathOnly ? tr.respiroBadge : tr.bloqueioBadge;
    final reasonText = blocked.isBreathOnly
        ? tr.respiroJanelaGracaInfo
        : AndroidEnforcementService.localizeReason(
            tr,
            blocked.reasonCode,
            blocked.customReason,
            isSite: true,
          );
    final unlockText = blocked.isBreathOnly
        ? ''
        : AndroidEnforcementService.localizeUnlock(
            tr,
            blocked.reasonCode,
            blocked.secondsUntilUnlock,
          );

    return Center(
      key: const ValueKey('focused_browser_block_view'),
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(24),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Container(
            padding: const EdgeInsets.all(24),
            decoration: BoxDecoration(
              color: cs.surface,
              borderRadius: BorderRadius.circular(tokens.radiusLg),
              border: Border.all(
                color: accent.withValues(alpha: 0.4),
              ),
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Align(
                  alignment: Alignment.centerLeft,
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 10,
                      vertical: 5,
                    ),
                    decoration: ShapeDecoration(
                      color: accent.withValues(alpha: 0.14),
                      shape: const StadiumBorder(),
                    ),
                    child: Text(
                      badgeText,
                      style: theme.textTheme.labelSmall?.copyWith(
                        color: accent,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 0.4,
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 16),
                Row(
                  children: [
                    Container(
                      width: 44,
                      height: 44,
                      decoration: BoxDecoration(
                        color: accent.withValues(alpha: 0.14),
                        borderRadius: BorderRadius.circular(tokens.radiusMd),
                      ),
                      child: Icon(
                        blocked.isBreathOnly
                            ? Icons.hourglass_bottom_rounded
                            : Icons.block_rounded,
                        color: accent,
                      ),
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Text(
                        blocked.targetLabel,
                        style: theme.textTheme.headlineSmall?.copyWith(
                          fontWeight: FontWeight.w800,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 14),
                Text(
                  reasonText,
                  style: theme.textTheme.bodyMedium?.copyWith(
                    color: cs.onSurfaceVariant,
                    height: 1.45,
                  ),
                ),
                if (unlockText.isNotEmpty) ...[
                  const SizedBox(height: 12),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 12,
                      vertical: 8,
                    ),
                    decoration: BoxDecoration(
                      color: cs.surfaceContainerHighest.withValues(alpha: 0.55),
                      borderRadius: BorderRadius.circular(tokens.radiusMd),
                    ),
                    child: Text(
                      unlockText,
                      style: theme.textTheme.bodySmall?.copyWith(
                        color: cs.onSurface,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
                const SizedBox(height: 22),
                FilledButton.icon(
                  key: const ValueKey('focused_browser_blocked_back_button'),
                  onPressed: onBackToGrid,
                  icon: const Icon(Icons.arrow_back_rounded),
                  label: Text(tr.entendiVoltar),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _ServiceCard extends StatelessWidget {
  final FocusedServiceSpec spec;
  final bool filterActive;
  final String statusLabel;
  final VoidCallback onTap;

  const _ServiceCard({
    required this.spec,
    required this.filterActive,
    required this.statusLabel,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final tokens = context.tokens;
    final (icon, accent) = switch (spec.id) {
      'youtube' => (Icons.play_circle_filled_rounded, tokens.danger),
      'instagram' => (Icons.camera_alt_rounded, tokens.accent),
      'tiktok' => (Icons.music_note_rounded, tokens.info),
      'linkedin' => (Icons.work_rounded, tokens.info),
      'x' => (Icons.alternate_email_rounded, cs.onSurface),
      'reddit' => (Icons.forum_rounded, tokens.warning),
      _ => (Icons.public_rounded, cs.primary),
    };

    return Card(
      key: ValueKey<String>('focused_service_card_${spec.id}'),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              Row(
                children: [
                  Container(
                    width: 36,
                    height: 36,
                    decoration: BoxDecoration(
                      color: accent.withValues(alpha: 0.14),
                      borderRadius: BorderRadius.circular(tokens.radiusMd),
                    ),
                    child: Icon(icon, color: accent, size: 20),
                  ),
                  const Spacer(),
                  Icon(
                    Icons.arrow_forward_ios_rounded,
                    size: 14,
                    color: cs.onSurfaceVariant,
                  ),
                ],
              ),
              Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    spec.displayName,
                    style: theme.textTheme.titleMedium?.copyWith(
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 8,
                      vertical: 3,
                    ),
                    decoration: ShapeDecoration(
                      color: filterActive
                          ? cs.primary.withValues(alpha: 0.14)
                          : cs.surfaceContainerHighest.withValues(alpha: 0.5),
                      shape: const StadiumBorder(),
                    ),
                    child: Text(
                      statusLabel,
                      style: theme.textTheme.labelSmall?.copyWith(
                        color: filterActive ? cs.primary : cs.onSurfaceVariant,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
