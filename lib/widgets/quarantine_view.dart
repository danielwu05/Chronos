import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';
import 'package:chronos_app/src/rust/api/simple.dart';

class QuarantineView extends StatefulWidget {
  const QuarantineView({super.key});

  @override
  State<QuarantineView> createState() => _QuarantineViewState();
}

class _QuarantineViewState extends State<QuarantineView> {
  List<QuarantineItemDto> _items = [];
  bool _loading = true;
  bool _scanning = false;

  @override
  void initState() {
    super.initState();
    _loadItems();
  }

  void _sortQuarantineList(List<QuarantineItemDto> list) {
    list.sort((a, b) {
      final aPending = a.status == 'QUARANTINED' ? 0 : 1;
      final bPending = b.status == 'QUARANTINED' ? 0 : 1;
      if (aPending != bPending) return aPending.compareTo(bPending);
      return b.requestedAtUtc.compareTo(a.requestedAtUtc);
    });
  }

  Future<void> _loadItems() async {
    setState(() => _loading = true);
    try {
      final list = await getQuarantineItems();
      _sortQuarantineList(list);
      if (mounted) {
        setState(() {
          _items = list;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _scanSystem() async {
    setState(() => _scanning = true);
    try {
      final res = await scanSystemProcesses();
      _sortQuarantineList(res);
      if (mounted) {
        setState(() {
          _items = res;
          _scanning = false;
        });
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(tr.varreduraConcluidaP0ProcessosAuditadosQuarentena(res.length)),
            backgroundColor: context.tokens.success,
          ),
        );
      }
    } catch (_) {
      if (mounted) setState(() => _scanning = false);
    }
  }

  Future<void> _reviewItem(String reqId, bool approve) async {
    final res = await reviewQuarantineItem(requestId: reqId, approved: approve);
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(res.message),
        backgroundColor: res.success ? context.tokens.success : context.tokens.danger,
      ),
    );
    await _loadItems();
  }

  Color _getStatusColor(String status) {
    switch (status.toUpperCase()) {
      case 'APPROVED':
        return context.tokens.success;
      case 'REJECTED':
        return context.tokens.danger;
      case 'QUARANTINED':
      default:
        return context.tokens.warning;
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final screen = MediaQuery.sizeOf(context);
    final narrow = screen.width < 600;
    final scrolls = narrow || screen.height < 500;
    final scanButton = FilledButton.icon(
      icon: _scanning
          ? const SizedBox(
              width: 16,
              height: 16,
              child: CircularProgressIndicator(strokeWidth: 2),
            )
          : Icon(Icons.radar, size: 18),
      label: Text(tr.escanearProcessos),
      onPressed: _scanning ? null : _scanSystem,
    );

    // Small screens scroll as a whole: with large fonts the header alone may be taller than the screen.
    Widget fill(Widget w) => scrolls ? w : Expanded(child: w);

    final content = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.shield_outlined, color: context.tokens.info, size: 28),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      tr.inspecaoDeBinariosQuarentena,
                      style: theme.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                    ),
                    Text(
                      tr.protecaoContraBinariosNaoEmpacotadosPelo,
                      style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
                    ),
                  ],
                ),
              ),
              if (!narrow) scanButton,
            ],
          ),
          if (narrow) ...[const SizedBox(height: 12), scanButton],
          const SizedBox(height: 16),
          if (_loading)
            fill(const Center(child: CircularProgressIndicator()))
          else if (_items.isEmpty)
            fill(
              Center(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Icon(Icons.check_circle_outline, size: 64, color: context.tokens.success),
                    const SizedBox(height: 16),
                    Text(
                      tr.nenhumProcessoNaoConfiavelEmQuarentena,
                      style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      tr.cliqueEmEscanearProcessosParaAuditar,
                      style: TextStyle(color: context.tokens.mutedText),
                      textAlign: TextAlign.center,
                    ),
                  ],
                ),
              ),
            )
          else
            fill(
              ListView.separated(
                shrinkWrap: scrolls,
                physics: scrolls ? const NeverScrollableScrollPhysics() : null,
                itemCount: _items.length,
                separatorBuilder: (_, _) => const SizedBox(height: 8),
                itemBuilder: (context, index) {
                  final item = _items[index];
                  final statusColor = _getStatusColor(item.status);

                  return Card(
                    color: context.tokens.cardBg,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                      side: BorderSide(color: statusColor.withValues(alpha: 0.3)),
                    ),
                    child: Padding(
                      padding: const EdgeInsets.all(14),
                      child: Row(
                        children: [
                          Icon(Icons.terminal, color: statusColor, size: 32),
                          const SizedBox(width: 14),
                          Expanded(
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Row(
                                  children: [
                                    Flexible(
                                      child: Text(
                                        item.displayName,
                                        style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold),
                                        overflow: TextOverflow.ellipsis,
                                      ),
                                    ),
                                    const SizedBox(width: 8),
                                    Container(
                                      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                                      decoration: BoxDecoration(
                                        color: statusColor.withValues(alpha: 0.2),
                                        borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                                        border: Border.all(color: statusColor, width: 0.8),
                                      ),
                                      child: Text(
                                        item.status,
                                        style: context.text.bodyMedium?.copyWith(color: statusColor, fontWeight: FontWeight.bold),
                                      ),
                                    ),
                                  ],
                                ),
                                const SizedBox(height: 4),
                                Text(
                                  item.appIdentifier,
                                  style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText, fontFamily: 'monospace'),
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ],
                            ),
                          ),
                          if (item.status == 'QUARANTINED') ...[
                            A11ySafeTooltip(
                              message: tr.aprovarBinario,
                              child: IconButton(
                                icon: Icon(Icons.check, color: context.tokens.success),
                                onPressed: () => _reviewItem(item.requestId, true),
                              ),
                            ),
                            A11ySafeTooltip(
                              message: tr.rejeitarBloquear,
                              child: IconButton(
                                icon: Icon(Icons.close, color: context.tokens.danger),
                                onPressed: () => _reviewItem(item.requestId, false),
                              ),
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
    );
    const padding = EdgeInsets.all(16);
    return scrolls
        ? SingleChildScrollView(padding: padding, child: content)
        : Padding(padding: padding, child: content);
  }
}
