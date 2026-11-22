import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:flutter/material.dart';
import '../theme/theme_context.dart';

/// Displays the 3-stage offline browser protection pipeline:
/// 1. Bundled/generated package -> 2. Chronos Guard policy -> 3. Active in browsers.
class BrowserSetupFlowStepper extends StatelessWidget {
  final bool hasPackages;
  final ChronosGuardStatus? guardStatus;
  final List<DetectedBrowser> browsers;

  const BrowserSetupFlowStepper({
    super.key,
    required this.hasPackages,
    required this.guardStatus,
    required this.browsers,
  });

  @override
  Widget build(BuildContext context) {
    final guardActive = guardStatus?.isFullyActive == true;
    final guardOutdated = guardStatus?.isGuardOutdated == true;
    final allBrowsersReady = browsers.isNotEmpty &&
        browsers.every((b) => BrowserExtensionInstaller.describeBrowserStatus(b).installed);

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(context.tokens.radiusSm),
        border: Border.all(color: context.tokens.border, width: context.tokens.borderWidth),
      ),
      child: Wrap(
        spacing: 10,
        runSpacing: 6,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          _buildStepChip(context,
            step: '1',
            label: tr.pacoteEmbutido,
            done: hasPackages,
            warning: false,
          ),
          Icon(Icons.arrow_forward, size: 14, color: context.tokens.mutedText),
          _buildStepChip(context,
            step: '2',
            label: guardOutdated ? tr.atualizarGuard : tr.politicaGuard,
            done: guardActive,
            warning: guardOutdated || (guardStatus?.isInstalled == false),
          ),
          Icon(Icons.arrow_forward, size: 14, color: context.tokens.mutedText),
          _buildStepChip(context,
            step: '3',
            label: tr.ativoNosNavegadores,
            done: allBrowsersReady,
            warning: browsers.isNotEmpty && !allBrowsersReady,
          ),
        ],
      ),
    );
  }

  Widget _buildStepChip(BuildContext context, {
    required String step,
    required String label,
    required bool done,
    required bool warning,
  }) {
    final color = done
        ? context.tokens.success
        : (warning ? context.tokens.warning : context.tokens.mutedText);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(
          done ? Icons.check_circle : Icons.radio_button_unchecked,
          size: 14,
          color: color,
        ),
        const SizedBox(width: 5),
        Flexible(
          child: Text(
            '$step. $label',
            overflow: TextOverflow.ellipsis,
            style: context.text.labelSmall?.copyWith(fontWeight: done ? FontWeight.bold : FontWeight.w500, color: color),
          ),
        ),
      ],
    );
  }
}

/// Shared status chip wrap displaying truthful per-browser status.
class BrowserStatusChipsWrap extends StatelessWidget {
  final List<DetectedBrowser> browsers;
  final void Function(String message, bool ok)? onFeedback;
  final VoidCallback? onShowChromeGuide;
  final VoidCallback? onShowFirefoxGuide;
  final Future<void> Function(DetectedBrowser browser)? onRequestRelaunch;

  const BrowserStatusChipsWrap({
    super.key,
    required this.browsers,
    this.onFeedback,
    this.onShowChromeGuide,
    this.onShowFirefoxGuide,
    this.onRequestRelaunch,
  });

  @override
  Widget build(BuildContext context) {
    if (browsers.isEmpty) {
      return Text(
        tr.nenhumNavegadorSuportadoDetectado,
        style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText),
      );
    }

    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: browsers.map((b) {
        final st = BrowserExtensionInstaller.describeBrowserStatus(b);
        final isChrome =
            b.executable.contains('google-chrome') || b.id.contains('google-chrome');
        final isFirefox = b.family == 'firefox';

        final chip = ActionChip(
          avatar: Icon(
            st.installed
                ? Icons.check_circle
                : (st.pendingMessage != null
                    ? Icons.restart_alt
                    : ((isChrome || isFirefox)
                        ? Icons.help_outline
                        : Icons.warning_amber_rounded)),
            size: 16,
            color: st.installed ? context.tokens.success : context.tokens.warning,
          ),
          label: Text(
            '${b.name} (${st.statusLabel})',
            style: context.text.bodySmall?.copyWith(color: context.tokens.text),
          ),
          backgroundColor: (st.installed ? context.tokens.success : context.tokens.warning)
              .withValues(alpha: 0.15),
          side: BorderSide(
            color: st.installed ? context.tokens.success : context.tokens.warning,
            width: context.tokens.borderWidth,
          ),
          onPressed: st.installed
              ? null
              : () async {
                  if (st.pendingMessage != null) {
                    if (b.family == 'chromium' &&
                        BrowserExtensionInstaller.isBrowserProcessRunning(b) &&
                        onRequestRelaunch != null) {
                      await onRequestRelaunch!(b);
                      return;
                    }
                    onFeedback?.call(st.pendingMessage!, false);
                  } else if (isChrome) {
                    onShowChromeGuide?.call();
                  } else if (isFirefox) {
                    onShowFirefoxGuide?.call();
                  }
                },
        );
        final tooltipMsg = st.pendingMessage ??
            (isFirefox && st.installed
                ? tr.protegidoPeloProxySeletivoLocal127
                : null);
        return tooltipMsg != null ? Tooltip(message: tooltipMsg, child: chip) : chip;
      }).toList(),
    );
  }
}

/// Collapsed advanced/manual fallback controls kept out of the primary 1-click flow.
class ManualBrowserFallbackTile extends StatelessWidget {
  final List<DetectedBrowser> browsers;
  final void Function(String message, bool ok) onFeedback;
  final VoidCallback? onShowChromeGuide;
  final VoidCallback? onShowFirefoxGuide;
  final VoidCallback? onShowGuardTerminal;

  const ManualBrowserFallbackTile({
    super.key,
    required this.browsers,
    required this.onFeedback,
    this.onShowChromeGuide,
    this.onShowFirefoxGuide,
    this.onShowGuardTerminal,
  });

  @override
  Widget build(BuildContext context) {
    final hasChrome = browsers.any(
      (b) => b.executable.contains('google-chrome') || b.id.contains('google-chrome'),
    );
    final hasFirefox = browsers.any((b) => b.family == 'firefox');

    return Theme(
      data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
      child: ExpansionTile(
        initiallyExpanded: false,
        tilePadding: EdgeInsets.zero,
        childrenPadding: const EdgeInsets.only(top: 6, bottom: 4),
        iconColor: context.tokens.mutedText,
        collapsedIconColor: context.tokens.mutedText,
        title: Text(
          tr.instalacaoManualFallbackAvancado,
          style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText, fontWeight: FontWeight.w600),
        ),
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(foregroundColor: context.tokens.mutedText),
                  icon: const Icon(Icons.download, size: 15),
                  label: Text(tr.baixarChromeZip, style: context.text.bodySmall),
                  onPressed: () async {
                    final zip = await BrowserExtensionInstaller.exportExtensionZipToDownloads();
                    onFeedback(
                      zip != null ? tr.extensaoSalvaEmP0(zip) : tr.erroAoSalvarZipEmDownloads,
                      zip != null,
                    );
                  },
                ),
                OutlinedButton.icon(
                  style: OutlinedButton.styleFrom(foregroundColor: context.tokens.mutedText),
                  icon: const Icon(Icons.download, size: 15),
                  label: Text(tr.baixarFirefoxXpi, style: context.text.bodySmall),
                  onPressed: () async {
                    final xpi =
                        await BrowserExtensionInstaller.exportFirefoxExtensionZipToDownloads();
                    onFeedback(
                      xpi != null ? tr.extensaoSalvaEmP0(xpi) : tr.erroAoSalvarXpiEmDownloads,
                      xpi != null,
                    );
                  },
                ),
                if (hasChrome && onShowChromeGuide != null)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      foregroundColor: context.tokens.success,
                      side: BorderSide(color: context.tokens.success),
                    ),
                    icon: Icon(Icons.open_in_browser, size: 15),
                    label: Text(tr.ativarNoChromeManual, style: context.text.bodySmall),
                    onPressed: onShowChromeGuide,
                  ),
                if (hasFirefox && onShowFirefoxGuide != null)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(
                      foregroundColor: context.tokens.warning,
                      side: BorderSide(color: context.tokens.warning),
                    ),
                    icon: Icon(Icons.open_in_browser, size: 15),
                    label: Text(tr.ativarNoFirefoxManual, style: context.text.bodySmall),
                    onPressed: onShowFirefoxGuide,
                  ),
                if (onShowGuardTerminal != null)
                  OutlinedButton.icon(
                    style: OutlinedButton.styleFrom(foregroundColor: context.tokens.mutedText),
                    icon: const Icon(Icons.terminal, size: 15),
                    label: Text(tr.comandoTerminalGuard, style: context.text.bodySmall),
                    onPressed: onShowGuardTerminal,
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Asks explicit confirmation from the user before closing and relaunching
/// open Chromium-family browsers so no active tabs are killed silently.
Future<void> showConfirmRelaunchBrowsersDialog(
  BuildContext context,
  List<DetectedBrowser> pendingBrowsers, {
  Future<void> Function()? onCompleted,
  void Function(String message, bool ok)? onFeedback,
}) async {
  if (pendingBrowsers.isEmpty || !context.mounted) return;
  final names = pendingBrowsers.map((b) => '• ${b.name}').join('\n');

  final confirmed = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Row(
        children: [
          Icon(Icons.restart_alt, color: context.tokens.warning),
          SizedBox(width: 8),
          Expanded(
            child: Text(
              tr.reiniciarNavegadoresParaAtivar,
              style: context.text.titleMedium?.copyWith(color: context.tokens.text),
            ),
          ),
        ],
      ),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: Text(
          tr.osSeguintesNavegadoresJaEstaoAbertos(names),
          style: context.text.bodyMedium?.copyWith(color: context.tokens.mutedText, height: 1.45),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx, false),
          child: Text(tr.agoraNao),
        ),
        FilledButton.icon(
          style: FilledButton.styleFrom(backgroundColor: context.tokens.success),
          icon: const Icon(Icons.restart_alt, size: 16),
          label: Text(tr.fecharEReabrirAgora),
          onPressed: () => Navigator.pop(ctx, true),
        ),
      ],
    ),
  );

  if (confirmed == true) {
    for (final browser in pendingBrowsers) {
      await BrowserExtensionInstaller.relaunchBrowser(browser);
    }
    await Future.delayed(const Duration(milliseconds: 900));
    await onCompleted?.call();
    onFeedback?.call(
      tr.navegadoresReiniciadosP0(pendingBrowsers.map((b) => b.name).join(', ')),
      true,
    );
  }
}

/// Runs the full 1-click setup workflow and coordinates optional confirmed restart.
Future<UnifiedBrowserSetupResult> runUnifiedBrowserSetupFlow(
  BuildContext context, {
  required bool isAntiCheatActive,
  required Future<void> Function() onRefresh,
  required void Function(String message, bool ok) onFeedback,
  VoidCallback? onPolkitFallback,
}) async {
  final result = await ChronosGuardService.installAndProtectAllBrowsers(
    isAntiCheatActive: isAntiCheatActive,
  );
  await onRefresh();
  onFeedback(result.message, result.success);

  if (result.polkitUnavailableOrCancelled && onPolkitFallback != null && context.mounted) {
    onPolkitFallback();
  }

  if (result.openPendingChromiumBrowsers.isNotEmpty && context.mounted) {
    await showConfirmRelaunchBrowsersDialog(
      context,
      result.openPendingChromiumBrowsers,
      onCompleted: onRefresh,
      onFeedback: onFeedback,
    );
  }
  return result;
}
