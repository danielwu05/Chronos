// MULTI M3-4: convite da Família por link + código (spec 2026-12-16-multi-m3-familia.md).
// Pai: gera o convite (link/QR + código ditado à parte) e aprova o pedido. Filho: cola o link, digita o
// código e espera a aprovação. Sem servidor: tudo passa pela nuvem do responsável.
import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:qr_flutter/qr_flutter.dart';

import '../services/app_locale.dart';
import '../src/rust/api/people.dart';
import '../theme/theme_context.dart';
import 'my_devices_view.dart' show deviceKindLabel, platformLabel;
import 'qr_scanner_dialog.dart';

const Duration kFamilyInvitePollInterval = Duration(seconds: 4);

int _nowSecs() => DateTime.now().millisecondsSinceEpoch ~/ 1000;

String _hhmm(int utcSecs) {
  final t = DateTime.fromMillisecondsSinceEpoch(utcSecs * 1000).toLocal();
  return '${t.hour.toString().padLeft(2, '0')}:${t.minute.toString().padLeft(2, '0')}';
}

String _formatCode(String code) => code.length == 8 ? '${code.substring(0, 4)} ${code.substring(4)}' : code;

String _requestText(FamilyJoinRequestDto r) => r.role == 'RESPONSAVEL'
    ? tr.convitePedidoResponsavel(_requestDeviceLabel(r))
    : tr.convitePedidoDe(_requestDeviceLabel(r), r.personName);

String _requestDeviceLabel(FamilyJoinRequestDto r) {
  final kind = deviceKindLabel(r.kind);
  final plat = platformLabel(r.platform);
  final what = [if (kind.isNotEmpty) kind, if (plat.isNotEmpty) plat].join(' · ');
  final name = r.displayName.trim();
  if (name.isEmpty) return what;
  return what.isEmpty ? name : '$name ($what)';
}

/// Pedido para entrar: nome editável + Aprovar / Recusar. `onDone(true)` = aprovado.
class FamilyJoinRequestPanel extends StatefulWidget {
  const FamilyJoinRequestPanel({super.key, required this.request, required this.onDone});
  final FamilyJoinRequestDto request;
  final void Function(bool approved) onDone;

  @override
  State<FamilyJoinRequestPanel> createState() => _FamilyJoinRequestPanelState();
}

class _FamilyJoinRequestPanelState extends State<FamilyJoinRequestPanel> {
  late final TextEditingController _name = TextEditingController(text: widget.request.displayName);
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _answer(bool approve) async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final res = await answerFamilyJoinRequest(
      inviteId: widget.request.inviteId,
      approve: approve,
      name: _name.text.trim(),
    );
    if (!mounted) return;
    if (res.success) {
      widget.onDone(approve);
    } else {
      setState(() {
        _busy = false;
        _error = res.message;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final r = widget.request;
    return Column(
      key: Key('family_join_request_${r.inviteId}'),
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(tr.convitePedidoTitulo, style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold)),
        SizedBox(height: context.space(2)),
        Text(_requestText(r)),
        SizedBox(height: context.space(3)),
        TextField(
          key: const Key('family_join_name_field'),
          controller: _name,
          enabled: !_busy,
          maxLength: 60,
          decoration: InputDecoration(labelText: tr.conviteNomeDoAparelho, errorText: _error),
        ),
        SizedBox(height: context.space(2)),
        Wrap(
          alignment: WrapAlignment.end,
          spacing: context.space(2),
          runSpacing: context.space(2),
          children: [
            OutlinedButton(
              key: const Key('family_join_reject_btn'),
              onPressed: _busy ? null : () => _answer(false),
              child: Text(tr.recusar),
            ),
            FilledButton(
              key: const Key('family_join_approve_btn'),
              onPressed: _busy ? null : () => _answer(true),
              child: Text(tr.aprovar),
            ),
          ],
        ),
      ],
    );
  }
}

/// Abre um pedido que já chegou (aviso da tela Família). Devolve `true` se aprovou.
Future<bool?> showFamilyJoinRequestDialog(BuildContext context, FamilyJoinRequestDto request) {
  return showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      content: SizedBox(
        width: 440,
        child: FamilyJoinRequestPanel(request: request, onDone: (ok) => Navigator.of(ctx).pop(ok)),
      ),
      actions: [TextButton(onPressed: () => Navigator.of(ctx).pop(), child: Text(tr.cancelar))],
    ),
  );
}

/// Aviso "N pedidos para entrar na família" no topo da Família.
class FamilyJoinRequestsBanner extends StatelessWidget {
  const FamilyJoinRequestsBanner({super.key, required this.requests, required this.onOpen});
  final List<FamilyJoinRequestDto> requests;
  final void Function(FamilyJoinRequestDto) onOpen;

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Container(
      key: const Key('family_join_banner'),
      padding: EdgeInsets.all(context.space(3)),
      decoration: BoxDecoration(
        color: tokens.accent.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(tokens.radiusMd),
        border: Border.all(color: tokens.accent.withValues(alpha: 0.4)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(children: [
            Icon(Icons.person_add_alt_1, color: tokens.accent),
            SizedBox(width: context.space(2)),
            Expanded(
              child: Text(tr.pedidosParaEntrar(requests.length),
                  style: context.text.titleSmall?.copyWith(fontWeight: FontWeight.bold)),
            ),
          ]),
          for (final r in requests)
            Padding(
              padding: EdgeInsets.only(top: context.space(2)),
              child: Row(children: [
                Expanded(child: Text(_requestText(r))),
                SizedBox(width: context.space(2)),
                FilledButton.tonal(
                  key: Key('family_join_open_${r.inviteId}'),
                  onPressed: () => onOpen(r),
                  child: Text(tr.verPedido),
                ),
              ]),
            ),
        ],
      ),
    );
  }
}

/// Pai: gerar convite e esperar o pedido. Devolve `true` se aprovou um aparelho.
class FamilyInviteDialog extends StatefulWidget {
  const FamilyInviteDialog({
    super.key,
    required this.dependents,
    this.initialPersonId,
    this.onPairLocal,
  });

  final List<({String id, String name})> dependents;
  final String? initialPersonId;
  final VoidCallback? onPairLocal;

  static Future<bool?> show(
    BuildContext context, {
    required List<({String id, String name})> dependents,
    String? initialPersonId,
    VoidCallback? onPairLocal,
  }) {
    return showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (_) => FamilyInviteDialog(
        dependents: dependents,
        initialPersonId: initialPersonId,
        onPairLocal: onPairLocal,
      ),
    );
  }

  @override
  State<FamilyInviteDialog> createState() => _FamilyInviteDialogState();
}

class _FamilyInviteDialogState extends State<FamilyInviteDialog> {
  String? _personId;
  /// M3-5b: convite "Outro responsável" (sem pessoa).
  bool _asGuardian = false;
  FamilyInviteDto? _invite;
  FamilyJoinRequestDto? _request;
  bool _needsPassword = false;
  bool _busy = false;
  bool _expired = false;
  String? _error;
  Timer? _poll;
  final _password = TextEditingController();

  @override
  void initState() {
    super.initState();
    final ids = widget.dependents.map((d) => d.id).toList();
    _personId = ids.contains(widget.initialPersonId) ? widget.initialPersonId : (ids.isEmpty ? null : ids.first);
  }

  @override
  void dispose() {
    _poll?.cancel();
    _password.dispose();
    super.dispose();
  }

  Future<void> _generate() async {
    final pid = _asGuardian ? '' : _personId;
    if (pid == null) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final res = await createFamilyInvite(
      personId: pid,
      role: _asGuardian ? 'RESPONSAVEL' : 'DEPENDENTE',
      guardianPassword: _password.text,
    );
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (res.success) {
        _invite = res;
        _needsPassword = false;
        _expired = false;
        _request = null;
      } else {
        _needsPassword = res.needsGuardianPassword;
        _error = res.message;
      }
    });
    if (res.success) {
      _poll?.cancel();
      _poll = Timer.periodic(kFamilyInvitePollInterval, (_) => _checkRequests());
    }
  }

  Future<void> _checkRequests() async {
    final inv = _invite;
    if (inv == null || _request != null) return;
    if (_nowSecs() > inv.expiresAtUtc.toInt()) {
      _poll?.cancel();
      if (mounted) setState(() => _expired = true);
      return;
    }
    final list = await getFamilyJoinRequests();
    if (!mounted || _invite?.inviteId != inv.inviteId) return;
    final mine = list.where((r) => r.inviteId == inv.inviteId);
    if (mine.isNotEmpty) {
      _poll?.cancel();
      setState(() => _request = mine.first);
    }
  }

  Widget _personPicker(BuildContext context) {
    final guardianChip = ChoiceChip(
      key: const Key('family_invite_guardian'),
      avatar: const Icon(Icons.shield_outlined, size: 18),
      label: Text(tr.conviteOutroResponsavel),
      selected: _asGuardian,
      onSelected: _busy ? null : (_) => setState(() => _asGuardian = true),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(tr.conviteParaQuem, style: context.text.titleSmall),
        SizedBox(height: context.space(2)),
        if (widget.dependents.isEmpty) ...[
          Text(tr.conviteSemDependentes, key: const Key('family_invite_no_people')),
          SizedBox(height: context.space(2)),
        ],
        Wrap(
          spacing: context.space(2),
          runSpacing: context.space(2),
          children: [
            for (final d in widget.dependents)
              ChoiceChip(
                key: Key('family_invite_person_${d.id}'),
                label: Text(d.name),
                selected: !_asGuardian && _personId == d.id,
                onSelected: _busy
                    ? null
                    : (_) => setState(() {
                          _personId = d.id;
                          _asGuardian = false;
                        }),
              ),
            guardianChip,
          ],
        ),
        if (_asGuardian) ...[
          SizedBox(height: context.space(2)),
          Text(tr.conviteResponsavelAviso,
              key: const Key('family_invite_guardian_note'),
              style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText)),
        ],
        if (_needsPassword) ...[
          SizedBox(height: context.space(3)),
          TextField(
            key: const Key('family_invite_password_field'),
            controller: _password,
            obscureText: true,
            decoration: InputDecoration(labelText: tr.definirSenhaResponsavelTitulo),
          ),
        ],
      ],
    );
  }

  Widget _invitePanel(BuildContext context, FamilyInviteDto inv) {
    final tokens = context.tokens;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final qrBg = isDark ? tokens.text : tokens.cardBg;
    final qrFg = isDark ? tokens.background : tokens.text;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_asGuardian) ...[
          Row(key: const Key('family_invite_guardian_banner'), children: [
            Icon(Icons.shield_outlined, size: 18, color: tokens.accent),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.conviteResponsavelAviso, style: context.text.bodySmall)),
          ]),
          SizedBox(height: context.space(3)),
        ],
        Text(tr.conviteComoUsar, style: context.text.bodyMedium?.copyWith(color: tokens.mutedText)),
        SizedBox(height: context.space(3)),
        Center(
          child: Container(
            key: const Key('family_invite_qr'),
            color: qrBg,
            padding: EdgeInsets.all(context.space(2)),
            child: QrImageView(
              data: inv.link,
              size: 220,
              errorCorrectionLevel: QrErrorCorrectLevel.L,
              backgroundColor: qrBg,
              eyeStyle: QrEyeStyle(eyeShape: QrEyeShape.square, color: qrFg),
              dataModuleStyle: QrDataModuleStyle(dataModuleShape: QrDataModuleShape.square, color: qrFg),
              errorStateBuilder: (_, _) => SizedBox(
                width: 220,
                child: Text(tr.conviteCopiarLink, textAlign: TextAlign.center, style: TextStyle(color: qrFg)),
              ),
            ),
          ),
        ),
        SizedBox(height: context.space(3)),
        Row(children: [
          Expanded(
            child: SelectableText(
              inv.link,
              key: const Key('family_invite_link_text'),
              maxLines: 2,
              style: context.text.bodySmall?.copyWith(fontFamily: 'monospace'),
            ),
          ),
          SizedBox(width: context.space(2)),
          OutlinedButton.icon(
            key: const Key('family_invite_copy_btn'),
            icon: const Icon(Icons.copy, size: 18),
            label: Text(tr.conviteCopiarLink),
            onPressed: () async {
              await Clipboard.setData(ClipboardData(text: inv.link));
              if (!context.mounted) return;
              ScaffoldMessenger.maybeOf(context)?.showSnackBar(SnackBar(content: Text(tr.conviteLinkCopiado)));
            },
          ),
        ]),
        SizedBox(height: context.space(4)),
        Text(tr.conviteCodigoTitulo, style: context.text.labelLarge?.copyWith(color: tokens.mutedText)),
        SizedBox(height: context.space(1)),
        Text(
          _formatCode(inv.code),
          key: const Key('family_invite_code_text'),
          textAlign: TextAlign.center,
          style: context.text.headlineMedium?.copyWith(fontWeight: FontWeight.bold, letterSpacing: 4),
        ),
        SizedBox(height: context.space(1)),
        Text(tr.conviteValeAte(_hhmm(inv.expiresAtUtc.toInt())),
            textAlign: TextAlign.center, style: context.text.bodySmall?.copyWith(color: tokens.mutedText)),
        SizedBox(height: context.space(3)),
        if (_expired)
          Row(key: const Key('family_invite_expired'), children: [
            Icon(Icons.timer_off_outlined, color: tokens.danger),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.conviteVencido, style: TextStyle(color: tokens.danger))),
          ])
        else
          Row(key: const Key('family_invite_waiting'), children: [
            Icon(Icons.hourglass_top, size: 18, color: context.tokens.mutedText),
            SizedBox(width: context.space(2)),
            Expanded(child: Text(tr.conviteAguardandoPedido)),
          ]),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final inv = _invite;
    final req = _request;
    final Widget body;
    if (req != null) {
      body = FamilyJoinRequestPanel(request: req, onDone: (ok) => Navigator.of(context).pop(ok));
    } else if (inv != null && !_expired) {
      body = _invitePanel(context, inv);
    } else {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (inv != null) ...[_invitePanel(context, inv), SizedBox(height: context.space(3))],
          _personPicker(context),
        ],
      );
    }
    final showGenerate = req == null && (inv == null || _expired);
    return AlertDialog(
      key: const Key('family_invite_dialog'),
      title: Text(tr.convidarParaFamilia),
      content: SizedBox(
        width: 480,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              body,
              if (_error != null) ...[
                SizedBox(height: context.space(3)),
                Text(_error!, key: const Key('family_invite_error'), style: TextStyle(color: context.tokens.danger)),
              ],
              if (widget.onPairLocal != null && req == null) ...[
                SizedBox(height: context.space(3)),
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    key: const Key('family_invite_local_btn'),
                    icon: const Icon(Icons.wifi, size: 18),
                    label: Text(tr.conviteParearPelaRede),
                    onPressed: () {
                      Navigator.of(context).pop(false);
                      widget.onPairLocal!();
                    },
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          key: const Key('family_invite_close_btn'),
          onPressed: () => Navigator.of(context).pop(false),
          child: Text(tr.fechar),
        ),
        if (showGenerate)
          FilledButton(
            key: const Key('family_invite_generate_btn'),
            onPressed: _busy || (!_asGuardian && _personId == null) ? null : _generate,
            child: Text(tr.conviteGerar),
          ),
      ],
    );
  }
}

/// Filho: entrar na família com o convite. Devolve `true` se entrou.
class FamilyAcceptInviteDialog extends StatefulWidget {
  const FamilyAcceptInviteDialog({super.key, this.isAndroid = false});
  final bool isAndroid;

  static Future<bool?> show(BuildContext context, {bool isAndroid = false}) {
    return showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (_) => FamilyAcceptInviteDialog(isAndroid: isAndroid),
    );
  }

  @override
  State<FamilyAcceptInviteDialog> createState() => _FamilyAcceptInviteDialogState();
}

class _FamilyAcceptInviteDialogState extends State<FamilyAcceptInviteDialog> {
  final _link = TextEditingController();
  final _code = TextEditingController();
  /// M3-5b: convite de responsável — a senha PRÓPRIA de quem entra.
  final _ownPassword = TextEditingController();
  bool _needsOwnPassword = false;
  FamilyInviteStatusDto? _status;
  bool _busy = false;
  bool _rejected = false;
  String? _error;
  Timer? _poll;

  @override
  void initState() {
    super.initState();
    _link.addListener(_changed);
    _code.addListener(_changed);
    _ownPassword.addListener(_changed);
    _refresh(initial: true);
  }

  void _changed() => setState(() {});

  @override
  void dispose() {
    _poll?.cancel();
    _link.dispose();
    _code.dispose();
    _ownPassword.dispose();
    super.dispose();
  }

  void _startPolling() {
    _poll?.cancel();
    _poll = Timer.periodic(kFamilyInvitePollInterval, (_) => _refresh());
  }

  Future<void> _refresh({bool initial = false}) async {
    final s = await getFamilyInviteStatus();
    if (!mounted) return;
    setState(() {
      switch (s.state) {
        case 'waiting':
        case 'joined':
          _status = s;
          _rejected = false;
        case 'rejected':
          _status = null;
          _rejected = true;
        default:
          if (!initial) _status = null;
      }
    });
    if (s.state == 'waiting' && (initial || _poll == null)) _startPolling();
    if (s.state != 'waiting') {
      _poll?.cancel();
      _poll = null;
    }
  }

  Future<void> _send() async {
    setState(() {
      _busy = true;
      _error = null;
      _rejected = false;
    });
    final pwd = _needsOwnPassword ? _ownPassword.text : '';
    final s = await acceptFamilyInvite(link: _link.text.trim(), code: _code.text.trim(), guardianPassword: pwd);
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (s.state == 'waiting') {
        _status = s;
      } else if (s.needsOwnPassword && !_needsOwnPassword) {
        // Primeira vez: só mostra o campo da senha própria (com a explicação), sem erro.
        _needsOwnPassword = true;
      } else {
        _error = s.message.isEmpty ? tr.conviteFoiRecusado : s.message;
      }
    });
    if (s.state == 'waiting') _startPolling();
  }

  Future<void> _cancel() async {
    _poll?.cancel();
    _poll = null;
    await cancelFamilyInvite();
    if (!mounted) return;
    setState(() => _status = null);
  }

  Widget _form(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_rejected) ...[
          Text(tr.conviteFoiRecusado,
              key: const Key('family_accept_rejected'), style: TextStyle(color: context.tokens.danger)),
          SizedBox(height: context.space(3)),
        ],
        if (widget.isAndroid) ...[
          OutlinedButton.icon(
            key: const Key('family_accept_scan_btn'),
            icon: const Icon(Icons.qr_code_scanner),
            label: Text(tr.conviteLerQr),
            onPressed: _busy
                ? null
                : () async {
                    final scanned = await QrScannerDialog.show(context);
                    if (scanned != null && scanned.isNotEmpty) _link.text = scanned;
                  },
          ),
          SizedBox(height: context.space(3)),
        ],
        TextField(
          key: const Key('family_accept_link_field'),
          controller: _link,
          enabled: !_busy,
          minLines: 1,
          maxLines: 3,
          decoration: InputDecoration(labelText: tr.conviteLinkCampo, hintText: tr.conviteLinkHint),
        ),
        SizedBox(height: context.space(3)),
        TextField(
          key: const Key('family_accept_code_field'),
          controller: _code,
          enabled: !_busy,
          keyboardType: TextInputType.number,
          decoration: InputDecoration(labelText: tr.conviteCodigoCampo, errorText: _needsOwnPassword ? null : _error),
        ),
        if (_needsOwnPassword) ...[
          SizedBox(height: context.space(4)),
          Text(tr.conviteSenhaPropriaDesc,
              key: const Key('family_accept_own_password_desc'), style: context.text.bodyMedium),
          SizedBox(height: context.space(2)),
          TextField(
            key: const Key('family_accept_own_password_field'),
            controller: _ownPassword,
            enabled: !_busy,
            obscureText: true,
            decoration: InputDecoration(labelText: tr.conviteSenhaPropria, errorText: _error),
          ),
        ],
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final s = _status;
    final joined = s?.state == 'joined';
    final waiting = s?.state == 'waiting';
    final canSend = !_busy &&
        _link.text.trim().isNotEmpty &&
        _code.text.trim().isNotEmpty &&
        (!_needsOwnPassword || _ownPassword.text.trim().isNotEmpty);
    final Widget body;
    if (joined) {
      body = Row(key: const Key('family_accept_joined'), children: [
        Icon(Icons.check_circle, color: context.tokens.success),
        SizedBox(width: context.space(2)),
        Expanded(child: Text(s!.personName.isEmpty ? tr.conviteEntrou : tr.conviteEntrouDe(s.personName))),
      ]);
    } else if (waiting) {
      body = Row(key: const Key('family_accept_waiting'), children: [
        Icon(Icons.hourglass_top, size: 18, color: context.tokens.mutedText),
        SizedBox(width: context.space(3)),
        Expanded(child: Text(tr.conviteAguardandoAprovacao(s!.parentDisplayName))),
      ]);
    } else {
      body = _form(context);
    }
    return AlertDialog(
      key: const Key('family_accept_dialog'),
      title: Text(tr.entrarComConvite),
      content: SizedBox(width: 460, child: SingleChildScrollView(child: body)),
      actions: [
        if (joined)
          FilledButton(
            key: const Key('family_accept_close_btn'),
            onPressed: () => Navigator.of(context).pop(true),
            child: Text(tr.fechar),
          )
        else ...[
          if (waiting)
            TextButton(
              key: const Key('family_accept_cancel_btn'),
              onPressed: _cancel,
              child: Text(tr.cancelarPedido),
            ),
          TextButton(
            key: const Key('family_accept_close_btn'),
            onPressed: () => Navigator.of(context).pop(false),
            child: Text(tr.fechar),
          ),
          if (!waiting)
            FilledButton(
              key: const Key('family_accept_send_btn'),
              onPressed: canSend ? _send : null,
              child: Text(tr.enviarPedido),
            ),
        ],
      ],
    );
  }
}
