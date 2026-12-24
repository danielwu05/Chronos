import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/locked_time_format.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';

import '../platform/platform_services.dart';
import '../src/rust/api/simple.dart' show ActionFeedback;
import '../src/rust/api/sync.dart' as sync_api;
import '../theme/theme_context.dart';
import 'collapsible_section.dart';

/// Configurações → Sincronização pela nuvem (S3): conectar WebDAV / Google Drive / OneDrive /
/// Dropbox, ver o estado e desconectar (recusado com Anti-Burla ou no filho do modo parental).
class CloudSyncCard extends StatefulWidget {
  final bool forceExpanded;
  final bool initiallyExpanded;
  final Future<sync_api.CloudStatusDto> Function()? getStatusFn;
  final Future<ActionFeedback> Function(String url, String user, String password)? connectWebdavFn;
  final Future<sync_api.CloudOAuthStartDto> Function(String provider)? oauthBeginFn;
  final Future<ActionFeedback> Function()? oauthFinishFn;
  final Future<ActionFeedback> Function()? disconnectFn;
  final Future<ActionFeedback> Function()? syncNowFn;
  final Future<bool> Function(String url)? openUrlFn;

  /// Mudou → relê o estado (o motivo que trava o Desconectar vem do núcleo).
  final bool antiCheatActive;

  const CloudSyncCard({
    super.key,
    this.forceExpanded = false,
    this.initiallyExpanded = false,
    this.antiCheatActive = false,
    this.getStatusFn,
    this.connectWebdavFn,
    this.oauthBeginFn,
    this.oauthFinishFn,
    this.disconnectFn,
    this.syncNowFn,
    this.openUrlFn,
  });

  @override
  State<CloudSyncCard> createState() => _CloudSyncCardState();
}

class _CloudSyncCardState extends State<CloudSyncCard> {
  final _urlCtrl = TextEditingController();
  final _userCtrl = TextEditingController();
  final _passCtrl = TextEditingController();
  sync_api.CloudStatusDto? _status;
  bool _busy = false;
  bool _waitingBrowser = false;
  bool _showWebdavForm = false;

  @override
  void initState() {
    super.initState();
    _refresh();
  }

  @override
  void didUpdateWidget(CloudSyncCard old) {
    super.didUpdateWidget(old);
    if (old.antiCheatActive != widget.antiCheatActive) _refresh();
  }

  @override
  void dispose() {
    _urlCtrl.dispose();
    _userCtrl.dispose();
    _passCtrl.dispose();
    super.dispose();
  }

  Future<void> _refresh() async {
    try {
      final s = await (widget.getStatusFn ?? sync_api.getCloudStatus)();
      if (mounted) setState(() => _status = s);
    } catch (_) {}
  }

  void _snack(String msg, bool ok) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(context.feedbackSnackBar(msg, ok: ok));
  }

  Future<void> _run(Future<ActionFeedback> Function() action) async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final res = await action();
      _snack(res.message, res.success);
      if (res.success) {
        _passCtrl.clear();
        _showWebdavForm = false;
      }
    } catch (e) {
      _snack(e.toString(), false);
    } finally {
      if (mounted) setState(() => _busy = false);
      await _refresh();
    }
  }

  Future<void> _connectWebdav() async {
    final url = _urlCtrl.text.trim();
    final user = _userCtrl.text.trim();
    final pass = _passCtrl.text;
    if (url.isEmpty || user.isEmpty || pass.isEmpty) {
      _snack(tr.nuvemCamposObrigatorios, false);
      return;
    }
    await _run(() => (widget.connectWebdavFn ??
        (u, us, p) => sync_api.cloudConnectWebdav(url: u, username: us, password: p))(url, user, pass));
  }

  Future<void> _connectOAuth(sync_api.CloudProviderDto p) async {
    if (!p.available) {
      _snack(tr.nuvemProvedorIndisponivel(p.name), false);
      return;
    }
    await _run(() async {
      final start = await (widget.oauthBeginFn ?? (id) => sync_api.cloudOauthBegin(provider: id))(p.id);
      if (start.error != null) {
        return ActionFeedback(success: false, message: start.error!);
      }
      await (widget.openUrlFn ?? PlatformServices.current.openUrl)(start.authUrl);
      if (mounted) setState(() => _waitingBrowser = true);
      try {
        return await (widget.oauthFinishFn ?? sync_api.cloudOauthFinish)();
      } finally {
        if (mounted) setState(() => _waitingBrowser = false);
      }
    });
  }

  Future<void> _disconnect() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(tr.nuvemDesconectar),
        content: Text(tr.nuvemConfirmarDesconectar),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(tr.cancelar)),
          FilledButton(
            key: const Key('cloud_disconnect_confirm'),
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(tr.nuvemDesconectar),
          ),
        ],
      ),
    );
    if (ok != true) return;
    await _run(widget.disconnectFn ?? sync_api.cloudDisconnect);
  }

  String _fmt(int utc) {
    if (utc <= 0) return tr.nuvemNunca;
    return formatLockedTs(utc, '%d/%m %H:%M');
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final s = _status;
    final connected = s?.connected ?? false;
    final muted = context.text.bodySmall?.copyWith(color: tokens.mutedText);

    final children = <Widget>[
      Text(tr.nuvemDescricao, style: context.text.bodyMedium?.copyWith(color: tokens.text)),
      SizedBox(height: context.space(3)),
    ];

    if (connected && s != null) {
      children.addAll([
        Text(tr.nuvemConectadaA(s.providerName, s.label),
            key: const Key('cloud_connected_label'),
            style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.w600)),
        SizedBox(height: context.space(1)),
        Text(tr.nuvemUltimaSync(_fmt(s.lastSyncUtc.toInt())), style: muted),
        if (s.lastError != null && s.lastError!.isNotEmpty)
          Text(tr.nuvemUltimoErro(s.lastError!), style: muted?.copyWith(color: tokens.danger)),
        if (s.lastWarnings.isNotEmpty)
          for (final w in s.lastWarnings)
            Text(tr.nuvemAviso(w), style: muted?.copyWith(color: tokens.warning)),
        if (s.tamperCount > 0)
          Text(tr.nuvemApagamentos(s.tamperCount), style: muted?.copyWith(color: tokens.warning)),
        if (s.managedByGuardian) Text(tr.nuvemGerenciadaPeloResponsavel, style: muted),
        SizedBox(height: context.space(3)),
        Wrap(
          spacing: context.space(2),
          runSpacing: context.space(2),
          children: [
            OutlinedButton.icon(
              key: const Key('cloud_sync_now'),
              icon: const Icon(Icons.sync, size: 16),
              label: Text(tr.nuvemSincronizarAgora),
              onPressed: _busy ? null : () => _run(widget.syncNowFn ?? sync_api.syncNow),
            ),
            if (!s.managedByGuardian)
              _maybeTooltip(
                message: s.disconnectBlockReason,
                child: OutlinedButton.icon(
                  key: const Key('cloud_disconnect'),
                  style: OutlinedButton.styleFrom(foregroundColor: tokens.danger),
                  icon: const Icon(Icons.cloud_off, size: 16),
                  label: Text(tr.nuvemDesconectar),
                  onPressed: (_busy || s.disconnectBlockReason != null) ? null : _disconnect,
                ),
              ),
          ],
        ),
        if (s.disconnectBlockReason != null && !s.managedByGuardian)
          Padding(
            padding: EdgeInsets.only(top: context.space(1)),
            child: Text(s.disconnectBlockReason!, style: muted),
          ),
      ]);
    } else {
      children.add(Text(tr.nuvemDesconectada, style: muted));
      if (s?.lastError != null && s!.lastError!.isNotEmpty) {
        children.addAll([
          SizedBox(height: context.space(1)),
          Text(s.lastError!, style: muted?.copyWith(color: tokens.danger)),
        ]);
      }
      if (s?.managedByGuardian ?? false) {
        children.add(Text(tr.nuvemGerenciadaPeloResponsavel, style: muted));
      } else {
        final oauth = (s?.providers ?? const <sync_api.CloudProviderDto>[])
            .where((p) => p.id != 'webdav')
            .toList();
        children.addAll([
          SizedBox(height: context.space(2)),
          Wrap(
            spacing: context.space(2),
            runSpacing: context.space(2),
            children: [
              FilledButton.icon(
                key: const Key('cloud_webdav_toggle'),
                icon: const Icon(Icons.dns_outlined, size: 16),
                label: Text(tr.nuvemConectarWebdav),
                onPressed: _busy ? null : () => setState(() => _showWebdavForm = !_showWebdavForm),
              ),
              for (final p in oauth)
                _maybeTooltip(
                  message: p.available ? null : tr.nuvemProvedorIndisponivel(p.name),
                  child: OutlinedButton(
                    key: Key('cloud_oauth_${p.id}'),
                    onPressed: (_busy || !p.available) ? null : () => _connectOAuth(p),
                    child: Text(tr.nuvemEntrarCom(p.name)),
                  ),
                ),
            ],
          ),
          if (_showWebdavForm) ...[
            SizedBox(height: context.space(3)),
            TextField(
              key: const Key('cloud_webdav_url'),
              controller: _urlCtrl,
              keyboardType: TextInputType.url,
              decoration: InputDecoration(labelText: tr.nuvemWebdavUrl),
            ),
            SizedBox(height: context.space(2)),
            TextField(
              key: const Key('cloud_webdav_user'),
              controller: _userCtrl,
              decoration: InputDecoration(labelText: tr.nuvemWebdavUsuario),
            ),
            SizedBox(height: context.space(2)),
            TextField(
              key: const Key('cloud_webdav_password'),
              controller: _passCtrl,
              obscureText: true,
              decoration: InputDecoration(labelText: tr.nuvemWebdavSenha),
            ),
            SizedBox(height: context.space(2)),
            FilledButton(
              key: const Key('cloud_webdav_connect'),
              onPressed: _busy ? null : _connectWebdav,
              child: Text(tr.nuvemConectar),
            ),
          ],
        ]);
      }
    }
    if (_waitingBrowser) {
      children.addAll([
        SizedBox(height: context.space(2)),
        Text(tr.nuvemAguardandoNavegador, style: muted),
      ]);
    }
    if (_busy) {
      children.addAll([SizedBox(height: context.space(2)), const LinearProgressIndicator()]);
    }

    return CollapsibleSection(
      id: 'cloud_sync',
      title: tr.nuvemTitulo,
      icon: Icons.cloud_sync_outlined,
      iconColor: tokens.info,
      summary: connected ? s!.providerName : tr.nuvemDesconectada,
      forceExpanded: widget.forceExpanded,
      initiallyExpanded: widget.initiallyExpanded,
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: children),
    );
  }

  Widget _maybeTooltip({required String? message, required Widget child}) {
    if (message == null || message.isEmpty) return child;
    return A11ySafeTooltip(message: message, child: child);
  }
}
