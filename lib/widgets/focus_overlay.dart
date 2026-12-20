import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';
import 'package:chronos_app/src/rust/api/simple.dart';

class FocusOverlay extends StatelessWidget {
  final LiveEngineTick tick;
  final VoidCallback onEmergencyTokenUsed;
  final bool isGuardianManaged;

  const FocusOverlay({
    super.key,
    required this.tick,
    required this.onEmergencyTokenUsed,
    this.isGuardianManaged = false,
  });

  @override
  Widget build(BuildContext context) {
    return Container(
      color: context.tokens.background.withValues(alpha: 0.94),
      padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 24),
      child: Center(
        child: SingleChildScrollView(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 580),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Container(
                padding: const EdgeInsets.all(20),
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: context.tokens.danger.withValues(alpha: 0.15),
                  border: Border.all(color: context.tokens.danger, width: 2),
                ),
                child: ChronosIcon(ChronosGlyph.shieldWarning, size: 72, color: context.tokens.danger),
              ),
              const SizedBox(height: 24),
              Text(
                tr.acessoBloqueadoPeloChronos,
                style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                      color: context.tokens.danger,
                      fontWeight: FontWeight.bold,
                      letterSpacing: 1.5,
                    ),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 12),
              Text(
                tr.oTempoDeTelaDiarioPara(tick.displayName),
                style: context.text.titleMedium?.copyWith(color: context.tokens.mutedText),
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 16),
              Container(
                padding: const EdgeInsets.all(14),
                decoration: BoxDecoration(
                  color: context.tokens.mutedBg,
                  borderRadius: BorderRadius.circular(context.tokens.radiusMd),
                  border: Border.all(color: context.tokens.border),
                ),
                child: Column(
                  children: [
                    Row(
                      children: [
                        Icon(Icons.pause_circle_filled, color: context.tokens.warning, size: 20),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            tr.reproducaoMprisPausadaAutomaticamente,
                            style: context.text.bodyMedium?.copyWith(color: context.tokens.warning),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Row(
                      children: [
                        Icon(Icons.screen_lock_rotation, color: context.tokens.warning, size: 20),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            tr.janelaSobrepostaAtivaEnquantoOApp,
                            style: context.text.bodyMedium?.copyWith(color: context.tokens.warning),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 24),
              if (isGuardianManaged) ...[
                Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: context.tokens.danger.withValues(alpha: 0.15),
                    borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                  ),
                  child: Text(
                    tr.regrasDoResponsavelNaoAceitamToken,
                    style: context.text.bodySmall?.copyWith(color: context.tokens.text),
                    textAlign: TextAlign.center,
                  ),
                ),
              ] else if (tick.emergencyTokensRemaining.toInt() > 0) ...[
                FilledButton.icon(
                  style: FilledButton.styleFrom(
                    backgroundColor: context.tokens.warning,
                    foregroundColor: context.onColor(context.tokens.warning),
                    padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 14),
                  ),
                  icon: const Icon(Icons.emergency_share),
                  label: Text(tr.usarTokenDeEmergencia1hP0(tick.emergencyTokensRemaining)),
                  onPressed: () async {
                    final res = await consumeEmergencyToken(entityId: tick.entityId);
                    if (context.mounted) {
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(
                          content: Text(res.message),
                          backgroundColor: res.success ? context.tokens.success : context.tokens.danger,
                        ),
                      );
                    }
                    onEmergencyTokenUsed();
                  },
                ),
                const SizedBox(height: 8),
                Text(
                  tr.avisoConsumirUmTokenDeEmergencia,
                  style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText),
                  textAlign: TextAlign.center,
                ),
              ] else ...[
                Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(
                    color: context.tokens.danger.withValues(alpha: 0.15),
                    borderRadius: BorderRadius.circular(context.tokens.radiusSm),
                  ),
                  child: Text(
                    tr.nenhumTokenDeEmergenciaRestantePara,
                    style: context.text.bodySmall?.copyWith(color: context.tokens.text),
                    textAlign: TextAlign.center,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
      ),
    );
  }
}
