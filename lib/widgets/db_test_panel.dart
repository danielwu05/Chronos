import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import '../theme/theme_context.dart';
import 'package:chronos_app/src/rust/api/simple.dart';

class DbTestPanel extends StatefulWidget {
  final String activeEntityId;
  final VoidCallback onDbChanged;
  final VoidCallback? onResetOnboarding;
  final ValueListenable<LiveEngineTick?>? tickListenable;
  final ValueListenable<int>? activeTabListenable;
  final int? devTabIndex;
  final int refreshSignal;

  const DbTestPanel({
    super.key,
    required this.activeEntityId,
    required this.onDbChanged,
    this.onResetOnboarding,
    this.tickListenable,
    this.activeTabListenable,
    this.devTabIndex,
    this.refreshSignal = 0,
  });

  @override
  State<DbTestPanel> createState() => _DbTestPanelState();
}

class _DbTestPanelState extends State<DbTestPanel> {
  DatabaseStatsDto? _stats;
  bool _loading = false;

  @override
  void initState() {
    super.initState();
    widget.tickListenable?.addListener(_onTickChanged);
    widget.activeTabListenable?.addListener(_onTabChanged);
    _refreshStats();
  }

  @override
  void didUpdateWidget(covariant DbTestPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.tickListenable != widget.tickListenable) {
      oldWidget.tickListenable?.removeListener(_onTickChanged);
      widget.tickListenable?.addListener(_onTickChanged);
    }
    if (oldWidget.activeTabListenable != widget.activeTabListenable) {
      oldWidget.activeTabListenable?.removeListener(_onTabChanged);
      widget.activeTabListenable?.addListener(_onTabChanged);
    }
    if (oldWidget.refreshSignal != widget.refreshSignal && !_loading) {
      _refreshStats();
    }
  }

  @override
  void dispose() {
    widget.tickListenable?.removeListener(_onTickChanged);
    widget.activeTabListenable?.removeListener(_onTabChanged);
    super.dispose();
  }

  void _onTickChanged() {
    final tick = widget.tickListenable?.value;
    if (tick == null || _loading) return;
    if (_stats == null ||
        tick.emergencyTokensRemaining.toInt() != _stats!.emergencyTokens) {
      _refreshStats();
    }
  }

  void _onTabChanged() {
    if (widget.devTabIndex == null || _loading) return;
    if (widget.activeTabListenable?.value == widget.devTabIndex) {
      _refreshStats();
    }
  }

  Future<void> _refreshStats() async {
    setState(() => _loading = true);
    try {
      final s = await getDatabaseStats();
      if (mounted) {
        setState(() {
          _stats = s;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _showFeedback(ActionFeedback fb) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(fb.message),
        backgroundColor: fb.success ? context.tokens.success : context.tokens.danger,
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  Future<void> _handleResetFull() async {
    final confirm = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Row(
          children: [
            Icon(Icons.warning_amber_rounded, color: context.tokens.danger),
            const SizedBox(width: 8),
            Text('Reiniciar Banco de Dados?'),
          ],
        ),
        content: const Text(
          'Esta ação irá apagar todos os intervalos de consumo gravados, '
          'remover itens de quarentena, redefinir regras para o estado padrão '
          'e restaurar todos os tokens de emergência.\n\n'
          'Deseja prosseguir com o reset completo?',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: const Text('Cancelar'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: context.tokens.danger),
            onPressed: () => Navigator.pop(ctx, true),
            child: const Text('Sim, Resetar Tudo'),
          ),
        ],
      ),
    );

    if (confirm != true) return;

    final res = await resetDatabaseFull();
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  Future<void> _handleResetDaily() async {
    final res = await resetDailyUsage();
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  Future<void> _handleUnlockRatchet() async {
    final res = await debugUnlockRatchet(entityId: widget.activeEntityId);
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  Future<void> _handleRefillTokens() async {
    final res = await refillEmergencyTokens();
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  Future<void> _handleAdvanceDay() async {
    final res = await devAdvanceDay();
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  Future<void> _handleResetClock() async {
    final res = await devResetClock();
    _showFeedback(res);
    await _refreshStats();
    widget.onDbChanged();
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);

    return Card(
      elevation: 2,
      margin: const EdgeInsets.symmetric(vertical: 8),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(context.tokens.radiusLg),
        side: BorderSide(color: context.tokens.warning.withValues(alpha: 0.4), width: 1),
      ),
      color: context.tokens.warning.withValues(alpha: 0.12),
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Icon(Icons.build_circle_outlined, color: context.tokens.warning, size: 28),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        'Painel de Testes & Manutenção do SQLite',
                        style: theme.textTheme.titleMedium?.copyWith(
                          fontWeight: FontWeight.bold,
                          color: context.tokens.warning,
                        ),
                      ),
                      Text(
                        'Ferramentas de depuração de tempo de tela, catraca e persistência WAL',
                        style: theme.textTheme.bodySmall?.copyWith(color: context.tokens.mutedText),
                      ),
                    ],
                  ),
                ),
                A11ySafeTooltip(
                  message: 'Atualizar estatísticas do banco',
                  child: IconButton(
                    icon: _loading
                        ? const SizedBox(
                            width: 18,
                            height: 18,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : Icon(Icons.refresh),
                    onPressed: _refreshStats,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 16),
            if (_stats != null)
              Container(
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: context.tokens.mutedBg,
                  borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                  border: Border.all(color: context.tokens.border),
                ),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.spaceAround,
                  children: [
                    _StatBadge(
                      label: 'Regras',
                      value: '${_stats!.totalRules}',
                      icon: Icons.rule,
                    ),
                    _StatBadge(
                      label: 'Intervalos SQLite',
                      value: '${_stats!.totalIntervals}',
                      icon: Icons.timer,
                    ),
                    _StatBadge(
                      label: 'Quarentena',
                      value: '${_stats!.totalQuarantineItems}',
                      icon: Icons.security,
                    ),
                    _StatBadge(
                      label: 'Tokens Mês',
                      value: '${_stats!.emergencyTokens}/2',
                      icon: Icons.vpn_key,
                    ),
                  ],
                ),
              ),
            const SizedBox(height: 18),
            Wrap(
              spacing: 10,
              runSpacing: 10,
              children: [
                FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: context.tokens.danger,
                    foregroundColor: context.onColor(context.tokens.danger),
                  ),
                  icon: Icon(Icons.restore, size: 18),
                  label: const Text('Reiniciar Banco Completo'),
                  onPressed: _handleResetFull,
                ),
                ElevatedButton.icon(
                  style: ElevatedButton.styleFrom(
                    backgroundColor: context.tokens.mutedBg,
                    foregroundColor: context.onColor(context.tokens.mutedBg),
                  ),
                  icon: Icon(Icons.history_toggle_off, size: 18),
                  label: const Text('Zerar Consumo Diário'),
                  onPressed: _handleResetDaily,
                ),
                ElevatedButton.icon(
                  style: ElevatedButton.styleFrom(
                    backgroundColor: context.tokens.warning,
                    foregroundColor: context.onColor(context.tokens.warning),
                  ),
                  icon: Icon(Icons.lock_open, size: 18),
                  label: Text('Destravar Catraca (${widget.activeEntityId})'),
                  onPressed: _handleUnlockRatchet,
                ),
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: context.tokens.accent,
                    side: BorderSide(color: context.tokens.accent),
                  ),
                  icon: Icon(Icons.token, size: 18),
                  label: const Text('Recarregar Tokens (+2)'),
                  onPressed: _handleRefillTokens,
                ),
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: context.tokens.accent,
                    side: BorderSide(color: context.tokens.accent),
                  ),
                  icon: const Icon(Icons.fast_forward, size: 18),
                  label: const Text('Avançar Dia (Meia-noite)'),
                  onPressed: _handleAdvanceDay,
                ),
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(
                    foregroundColor: context.tokens.mutedText,
                    side: BorderSide(color: context.tokens.border),
                  ),
                  icon: const Icon(Icons.schedule, size: 18),
                  label: const Text('Voltar ao relógio real'),
                  onPressed: _handleResetClock,
                ),
                if (widget.onResetOnboarding != null)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      foregroundColor: context.tokens.success,
                      side: BorderSide(color: context.tokens.success),
                    ),
                    icon: const Icon(Icons.restart_alt, size: 18),
                    label: const Text('Refazer Cadastro / Trocar Modo'),
                    onPressed: () async {
                      final res = await resetOnboardingState();
                      _showFeedback(res);
                      widget.onResetOnboarding!();
                    },
                  ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _StatBadge extends StatelessWidget {
  final String label;
  final String value;
  final IconData icon;

  const _StatBadge({
    required this.label,
    required this.value,
    required this.icon,
  });

  @override
  Widget build(BuildContext context) {
    return Column(
      children: [
        Icon(icon, size: 18, color: context.tokens.warning),
        const SizedBox(height: 4),
        Text(
          value,
          style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold, fontFamily: 'monospace'),
        ),
        Text(
          label,
          style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText),
        ),
      ],
    );
  }
}
