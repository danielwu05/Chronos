import 'package:chronos_app/platform/windows_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/app_profile.dart';
import 'package:chronos_app/services/browser_extension_guard.dart';
import 'package:chronos_app/services/browser_extension_installer.dart';
import 'package:chronos_app/services/chronos_guard_service.dart';
import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/widgets/a11y_safe_tooltip.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import '../theme/theme_context.dart';

Widget _buildStepItem(BuildContext context, String number, String text) {
  final tokens = context.tokens;
  return Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Container(
        width: 20,
        height: 20,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color: tokens.primary.withValues(alpha: 0.15),
          shape: BoxShape.circle,
        ),
        child: Text(
          number,
          style: context.text.labelSmall?.copyWith(
            fontWeight: FontWeight.bold,
            color: tokens.primary,
          ),
        ),
      ),
      const SizedBox(width: 8),
      Expanded(
        child: Text(
          text,
          style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.3),
        ),
      ),
    ],
  );
}

/// Guide dialog for activating the Chronos extension in Google Chrome or Microsoft Edge.
Future<void> showChromeGuideDialog(
  BuildContext context, {
  DetectedBrowser? browser,
  bool isEdge = false,
  WindowsPlatformServices? windowsServices,
}) async {
  final path = BrowserExtensionInstaller.getChromeExtensionDir();
  final tokens = context.tokens;
  final effectiveIsEdge = isEdge ||
      (browser != null &&
          (browser.id.contains('edge') || browser.name.toLowerCase().contains('edge')));
  final titleText = effectiveIsEdge ? tr.ativarNoMicrosoftEdge : tr.ativarNoGoogleChrome;
  final openLabel = effectiveIsEdge ? tr.abrirEdge : tr.abrirChrome;
  final step1Text = effectiveIsEdge ? tr.passoModoDevEdge : tr.noChromeAtiveAChaveModo;
  final feedbackOpen =
      effectiveIsEdge ? tr.edgeAbertoCaminhoCopiado : tr.chromeAbertoCaminhoCopiadoParaA;

  BrowserExtensionGuard.markGuideOpened();
  try {
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
      title: Row(
        children: [
          Icon(Icons.extension, color: effectiveIsEdge ? tokens.info : tokens.success),
          const SizedBox(width: 8),
          Expanded(child: Text(titleText)),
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
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: (effectiveIsEdge ? tokens.info : tokens.success).withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(
                    color: (effectiveIsEdge ? tokens.info : tokens.success).withValues(alpha: 0.35),
                    width: tokens.borderWidth,
                  ),
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(
                      Icons.info_outline,
                      color: effectiveIsEdge ? tokens.info : tokens.success,
                      size: 20,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        tr.winExtensaoNaoPublicadaAviso,
                        style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.4),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 16),
              Text(
                tr.passoAPassoRapido,
                style: context.text.bodyMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
              ),
              const SizedBox(height: 8),
              _buildStepItem(ctx, '1', step1Text),
              const SizedBox(height: 8),
              _buildStepItem(ctx, '2', tr.cliqueNoBotaoCarregarSemCompactacao),
              const SizedBox(height: 8),
              _buildStepItem(ctx, '3', tr.pressioneCtrlVOuSelecioneA),
              const SizedBox(height: 12),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                decoration: BoxDecoration(
                  color: tokens.mutedBg,
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(color: tokens.border, width: tokens.borderWidth),
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: SelectableText(
                        path,
                        style: context.text.labelSmall?.copyWith(
                          fontFamily: tokens.fontMono,
                          color: tokens.text,
                        ),
                      ),
                    ),
                    A11ySafeTooltip(
                      message: tr.copiarCaminho,
                      child: IconButton(
                        icon: Icon(Icons.copy, size: 16, color: tokens.primary),
                        onPressed: () {
                          Clipboard.setData(ClipboardData(text: path));
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text(tr.caminhoCopiadoParaAAreaDe)),
                          );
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
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(tr.fechar),
        ),
        OutlinedButton.icon(
          icon: const Icon(Icons.download, size: 16),
          label: Text(tr.baixarZip),
          onPressed: () async {
            final zip = await BrowserExtensionInstaller.exportExtensionZipToDownloads();
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(
                  content: Text(
                    zip != null ? tr.arquivoSalvoEmP0(zip) : tr.erroAoGerarZipParaDownloads,
                  ),
                ),
              );
            }
          },
        ),
        FilledButton.icon(
          icon: const Icon(Icons.open_in_browser, size: 16),
          label: Text(openLabel),
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: path));
            await BrowserExtensionInstaller.launchGoogleChromeWithExtensionGuide(
              browser: browser,
              isEdge: effectiveIsEdge,
              windowsServices: windowsServices,
            );
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(content: Text(feedbackOpen)),
              );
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

/// Guide dialog for activating the Chronos extension in Mozilla Firefox.
Future<void> showFirefoxGuideDialog(
  BuildContext context, {
  DetectedBrowser? browser,
  WindowsPlatformServices? windowsServices,
}) async {
  final path = BrowserExtensionInstaller.getFirefoxExtensionDir();
  final manifestPath = BrowserExtensionInstaller.normalizePathForPlatform('$path/manifest.json');
  final tokens = context.tokens;

  await showDialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Row(
        children: [
          Icon(Icons.extension, color: tokens.warning),
          const SizedBox(width: 8),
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
                style: context.text.bodyMedium?.copyWith(color: tokens.mutedText, height: 1.4),
              ),
              const SizedBox(height: 12),
              _buildStepItem(ctx, '1', tr.cliqueNoBotaoAbrirFirefoxAbaixo),
              const SizedBox(height: 8),
              _buildStepItem(ctx, '2', tr.cliqueNoBotaoCarregarExtensaoTemporaria),
              const SizedBox(height: 8),
              _buildStepItem(ctx, '3', tr.selecioneOArquivoManifestJsonNa),
              const SizedBox(height: 12),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                decoration: BoxDecoration(
                  color: tokens.mutedBg,
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(color: tokens.border, width: tokens.borderWidth),
                ),
                child: Row(
                  children: [
                    Expanded(
                      child: SelectableText(
                        manifestPath,
                        style: context.text.labelSmall?.copyWith(
                          fontFamily: tokens.fontMono,
                          color: tokens.text,
                        ),
                      ),
                    ),
                    A11ySafeTooltip(
                      message: tr.copiarCaminho,
                      child: IconButton(
                        icon: Icon(Icons.copy, size: 16, color: tokens.warning),
                        onPressed: () {
                          Clipboard.setData(ClipboardData(text: manifestPath));
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(content: Text(tr.caminhoDoManifestJsonCopiado)),
                          );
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
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(
                  content: Text(
                    xpi != null ? tr.arquivoSalvoEmP0(xpi) : tr.erroAoGerarXpiParaDownloads,
                  ),
                ),
              );
            }
          },
        ),
        FilledButton.icon(
          icon: const Icon(Icons.open_in_browser, size: 16),
          label: Text(tr.abrirFirefox),
          onPressed: () async {
            await Clipboard.setData(ClipboardData(text: manifestPath));
            await BrowserExtensionInstaller.launchFirefoxWithExtensionGuide(
              browser: browser,
              windowsServices: windowsServices,
            );
            if (context.mounted) {
              ScaffoldMessenger.of(context).showSnackBar(
                SnackBar(content: Text(tr.firefoxAbertoCaminhoCopiadoParaA)),
              );
            }
          },
        ),
      ],
    ),
  );
}

/// Banner displaying truthful Windows protection status across Guard Service, policies, and local extension connection.
class WindowsStatusSummaryBanner extends StatelessWidget {
  final ChronosGuardStatus? guardStatus;
  final bool? isWindowsOverride;

  const WindowsStatusSummaryBanner({
    super.key,
    required this.guardStatus,
    this.isWindowsOverride,
  });

  @override
  Widget build(BuildContext context) {
    final isWindows = isWindowsOverride ?? ChronosGuardService.isWindows;
    if (!isWindows) return const SizedBox.shrink();

    final hasGuard = guardStatus?.isRunning == true;
    final hasPolicy = guardStatus?.isChromeProtected == true ||
        guardStatus?.isEdgeProtected == true ||
        (guardStatus?.firefoxPoliciesApplied.isNotEmpty == true);
    final isConnected = WebBlockServer.isExtensionConnected;

    final tokens = context.tokens;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        border: Border.all(color: tokens.border, width: tokens.borderWidth),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.desktop_windows, size: 15, color: tokens.primary),
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  'Windows — Estado da Proteção',
                  style: context.text.labelSmall?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.text,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Wrap(
            spacing: 12,
            runSpacing: 4,
            children: [
              _statusItem(
                context,
                label: tr.winEstadoServicoGuard,
                value: hasGuard ? 'Ativo' : (guardStatus?.isInstalled == true ? 'Parado' : 'Ausente (dev)'),
                isOk: hasGuard,
                isWarning: guardStatus?.isInstalled == true && !hasGuard,
              ),
              _statusItem(
                context,
                label: tr.winEstadoPoliticas,
                value: hasPolicy ? tr.winPoliticasConfiguradasOk : tr.winPoliticasNaoConfiguradas,
                isOk: hasPolicy,
                isWarning: !hasPolicy,
              ),
              _statusItem(
                context,
                label: tr.winEstadoConexaoExtensao,
                value: isConnected
                    ? tr.winExtensaoConectadaViaLocal.replaceAll(
                        ':4545',
                        ':${WebBlockServer.isRunning ? WebBlockServer.port : ChronosProfile.apiPort}',
                      )
                    : tr.winExtensaoNaoConectada,
                isOk: isConnected,
                isWarning: !isConnected,
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _statusItem(BuildContext context, {
    required String label,
    required String value,
    required bool isOk,
    required bool isWarning,
  }) {
    final color = isOk
        ? context.tokens.success
        : (isWarning ? context.tokens.warning : context.tokens.mutedText);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(
          isOk ? Icons.check_circle : (isWarning ? Icons.info_outline : Icons.radio_button_unchecked),
          size: 13,
          color: color,
        ),
        const SizedBox(width: 4),
        Flexible(
          child: Text.rich(
            TextSpan(
              children: [
                TextSpan(
                  text: '$label: ',
                  style: context.text.labelSmall?.copyWith(color: context.tokens.mutedText),
                ),
                TextSpan(
                  text: value,
                  style: context.text.labelSmall?.copyWith(fontWeight: FontWeight.w600, color: color),
                ),
              ],
            ),
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
  }
}

/// Displays the 3-stage offline browser protection pipeline:
/// 1. Bundled/generated package -> 2. Chronos Guard policy -> 3. Active in browsers.
class BrowserSetupFlowStepper extends StatelessWidget {
  final bool hasPackages;
  final ChronosGuardStatus? guardStatus;
  final List<DetectedBrowser> browsers;
  final bool? isWindowsOverride;

  const BrowserSetupFlowStepper({
    super.key,
    required this.hasPackages,
    required this.guardStatus,
    required this.browsers,
    this.isWindowsOverride,
  });

  @override
  Widget build(BuildContext context) {
    final isWindows = isWindowsOverride ?? ChronosGuardService.isWindows;
    final guardActive = guardStatus?.isFullyActive == true;
    final guardOutdated = guardStatus?.isGuardOutdated == true;
    final allBrowsersReady = browsers.isNotEmpty &&
        browsers.every((b) => BrowserExtensionInstaller.describeBrowserStatus(
              b,
              isWindowsOverride: isWindows,
              guardStatus: guardStatus,
            ).installed);

    final step1Label = isWindows ? tr.winLojasOuPacote : tr.pacoteEmbutido;
    final step1Done = hasPackages ||
        (isWindows &&
            (guardStatus?.isChromeProtected == true || guardStatus?.isEdgeProtected == true));

    final String step2Label;
    if (isWindows) {
      if (guardStatus?.isInstalled == false) {
        step2Label = tr.winServicoGuardAusente;
      } else {
        step2Label = tr.winServicoGuardPoliticas;
      }
    } else {
      step2Label = guardOutdated ? tr.atualizarGuard : tr.politicaGuard;
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (isWindows) ...[
          WindowsStatusSummaryBanner(
            guardStatus: guardStatus,
            isWindowsOverride: isWindows,
          ),
          const SizedBox(height: 8),
        ],
        Container(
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
                label: step1Label,
                done: step1Done,
                warning: false,
              ),
              Icon(Icons.arrow_forward, size: 14, color: context.tokens.mutedText),
              _buildStepChip(context,
                step: '2',
                label: step2Label,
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
        ),
      ],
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
  final ChronosGuardStatus? guardStatus;
  final void Function(String message, bool ok)? onFeedback;
  final VoidCallback? onShowChromeGuide;
  final VoidCallback? onShowEdgeGuide;
  final VoidCallback? onShowFirefoxGuide;
  final Future<void> Function(DetectedBrowser browser)? onRequestRelaunch;
  final bool? isWindowsOverride;
  final bool? hasSignedFirefoxXpiOverride;

  const BrowserStatusChipsWrap({
    super.key,
    required this.browsers,
    this.guardStatus,
    this.onFeedback,
    this.onShowChromeGuide,
    this.onShowEdgeGuide,
    this.onShowFirefoxGuide,
    this.onRequestRelaunch,
    this.isWindowsOverride,
    this.hasSignedFirefoxXpiOverride,
  });

  @override
  Widget build(BuildContext context) {
    final isWindows =
        isWindowsOverride ?? ChronosGuardService.isWindows;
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
        final st = BrowserExtensionInstaller.describeBrowserStatus(
          b,
          isWindowsOverride: isWindows,
          guardStatus: guardStatus,
          hasSignedFirefoxXpiOverride: hasSignedFirefoxXpiOverride,
        );
        final isChrome =
            b.id.contains('chrome') ||
            b.executable.contains('google-chrome') ||
            b.id.contains('google-chrome');
        final isEdge = b.id.contains('edge') || b.name.toLowerCase().contains('edge');
        final isFirefox = b.family == 'firefox';

        final chip = ActionChip(
          avatar: Icon(
            st.installed
                ? Icons.check_circle
                : (st.pendingMessage != null
                    ? Icons.restart_alt
                    : ((isChrome || isFirefox || isEdge)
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
                    if (onShowChromeGuide != null) {
                      onShowChromeGuide!.call();
                    } else {
                      showChromeGuideDialog(context, browser: b, isEdge: false);
                    }
                  } else if (isEdge) {
                    if (onShowEdgeGuide != null) {
                      onShowEdgeGuide!.call();
                    } else if (onShowChromeGuide != null) {
                      onShowChromeGuide!.call();
                    } else {
                      showChromeGuideDialog(context, browser: b, isEdge: true);
                    }
                  } else if (isFirefox) {
                    if (onShowFirefoxGuide != null) {
                      onShowFirefoxGuide!.call();
                    } else {
                      showFirefoxGuideDialog(context, browser: b);
                    }
                  }
                },
        );
        final tooltipMsg = st.pendingMessage ??
            (isFirefox && st.installed
                ? (isWindows
                    ? tr.winProtegidoPorPoliticaFirefox
                    : tr.protegidoPeloProxySeletivoLocal127)
                : (st.installed ? tr.extensaoConectadaEAtiva : tr.cliqueParaVerInstrucoesAtivacao));
        return A11ySafeTooltip(message: tooltipMsg, child: chip);
      }).toList(),
    );
  }
}

/// Collapsed advanced/manual fallback controls kept out of the primary 1-click flow.
class ManualBrowserFallbackTile extends StatelessWidget {
  final List<DetectedBrowser> browsers;
  final ChronosGuardStatus? guardStatus;
  final void Function(String message, bool ok) onFeedback;
  final VoidCallback? onShowChromeGuide;
  final VoidCallback? onShowEdgeGuide;
  final VoidCallback? onShowFirefoxGuide;
  final VoidCallback? onShowGuardTerminal;
  final VoidCallback? onApplyWindowsPolicies;
  final bool? isWindowsOverride;

  const ManualBrowserFallbackTile({
    super.key,
    required this.browsers,
    this.guardStatus,
    required this.onFeedback,
    this.onShowChromeGuide,
    this.onShowEdgeGuide,
    this.onShowFirefoxGuide,
    this.onShowGuardTerminal,
    this.onApplyWindowsPolicies,
    this.isWindowsOverride,
  });

  @override
  Widget build(BuildContext context) {
    final isWindows =
        isWindowsOverride ?? ChronosGuardService.isWindows;
    final hasChrome = browsers.any(
      (b) =>
          b.id.contains('chrome') ||
          b.executable.contains('google-chrome') ||
          b.id.contains('google-chrome'),
    );
    final hasEdge = browsers.any(
      (b) => b.id.contains('edge') || b.name.toLowerCase().contains('edge'),
    );
    final hasFirefox = browsers.any((b) => b.family == 'firefox');
    final hasGuardService = guardStatus == null || guardStatus?.isRunning == true || guardStatus?.isInstalled == true;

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
          if (isWindows) ...[
            Align(
              alignment: Alignment.centerLeft,
              child: Text(
                hasGuardService
                    ? tr.winPoliticasAplicadasPeloServico
                    : tr.winServicoGuardNaoDetectadoModoManual,
                style: context.text.bodySmall?.copyWith(color: context.tokens.mutedText, height: 1.4),
              ),
            ),
            const SizedBox(height: 8),
          ],
          Align(
            alignment: Alignment.centerLeft,
            child: Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                if (isWindows) ...[
                  if (hasGuardService)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(foregroundColor: context.tokens.mutedText),
                      icon: const Icon(Icons.security_update_good, size: 15),
                      label: Text(tr.winReaplicarPoliticasServico, style: context.text.bodySmall),
                      onPressed: onApplyWindowsPolicies ??
                          () async {
                            final res = await ChronosGuardService.applyPoliciesIfInstalledWithResult();
                            onFeedback(
                              res.success
                                  ? tr.winNavegadoresConfiguradosGuard
                                  : (res.message.isNotEmpty
                                      ? res.message
                                      : tr.winContratoAdminGuardAusente),
                              res.success,
                            );
                          },
                    ),
                  if (hasChrome)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: context.tokens.success,
                        side: BorderSide(color: context.tokens.success),
                      ),
                      icon: const Icon(Icons.open_in_browser, size: 15),
                      label: Text(tr.winAtivarNoChromeManualLoja, style: context.text.bodySmall),
                      onPressed: () {
                        if (onShowChromeGuide != null) {
                          onShowChromeGuide!();
                        } else {
                          showChromeGuideDialog(context, isEdge: false);
                        }
                      },
                    ),
                  if (hasEdge)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: context.tokens.info,
                        side: BorderSide(color: context.tokens.info),
                      ),
                      icon: const Icon(Icons.open_in_browser, size: 15),
                      label: Text(tr.winAtivarNoEdgeManual, style: context.text.bodySmall),
                      onPressed: () {
                        if (onShowEdgeGuide != null) {
                          onShowEdgeGuide!();
                        } else if (onShowChromeGuide != null) {
                          onShowChromeGuide!();
                        } else {
                          showChromeGuideDialog(context, isEdge: true);
                        }
                      },
                    ),
                  if (hasFirefox)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: context.tokens.warning,
                        side: BorderSide(color: context.tokens.warning),
                      ),
                      icon: const Icon(Icons.open_in_browser, size: 15),
                      label: Text(tr.winAtivarNoFirefoxManualXpi, style: context.text.bodySmall),
                      onPressed: () {
                        if (onShowFirefoxGuide != null) {
                          onShowFirefoxGuide!();
                        } else {
                          showFirefoxGuideDialog(context);
                        }
                      },
                    ),
                ],
                if (!isWindows) ...[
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
                      icon: const Icon(Icons.open_in_browser, size: 15),
                      label: Text(tr.ativarNoChromeManual, style: context.text.bodySmall),
                      onPressed: onShowChromeGuide,
                    ),
                  if (hasFirefox && onShowFirefoxGuide != null)
                    OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        foregroundColor: context.tokens.warning,
                        side: BorderSide(color: context.tokens.warning),
                      ),
                      icon: const Icon(Icons.open_in_browser, size: 15),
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
          const SizedBox(width: 8),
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

/// Detailed manual setup dialog shown on Windows in dev mode or when guard service is unavailable.
Future<void> showWindowsManualSetupDialog(
  BuildContext context, {
  ChronosGuardStatus? guardStatus,
  List<DetectedBrowser> browsers = const [],
  WindowsPlatformServices? windowsServices,
}) async {
  final tokens = context.tokens;

  await showDialog<void>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Row(
        children: [
          Icon(Icons.extension, color: tokens.primary),
          const SizedBox(width: 8),
          Expanded(child: Text(tr.winConfiguracaoManualTitulo)),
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
                padding: const EdgeInsets.all(12),
                decoration: BoxDecoration(
                  color: tokens.warning.withValues(alpha: 0.12),
                  borderRadius: BorderRadius.circular(tokens.radiusSm),
                  border: Border.all(
                    color: tokens.warning.withValues(alpha: 0.35),
                    width: tokens.borderWidth,
                  ),
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(Icons.info_outline, color: tokens.warning, size: 20),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        tr.winModoDevInstaleManualmente,
                        style: context.text.bodySmall?.copyWith(color: tokens.text, height: 1.4),
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              WindowsStatusSummaryBanner(
                guardStatus: guardStatus,
                isWindowsOverride: true,
              ),
              const SizedBox(height: 14),
              Text(
                tr.winInstrucoesModoDev,
                style: context.text.bodyMedium?.copyWith(
                  fontWeight: FontWeight.bold,
                  color: tokens.text,
                ),
              ),
              const SizedBox(height: 6),
              Text(
                tr.winExtensaoNaoPublicadaAviso,
                style: context.text.bodySmall?.copyWith(
                  color: tokens.mutedText,
                  height: 1.4,
                ),
              ),
              const SizedBox(height: 14),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: tokens.success,
                      foregroundColor: ctx.onColor(tokens.success),
                    ),
                    icon: const Icon(Icons.code, size: 15),
                    label: Text(
                      tr.winAtivarNoChromeManualLoja,
                      style: context.text.bodySmall?.copyWith(color: ctx.onColor(tokens.success)),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      showChromeGuideDialog(context, isEdge: false, windowsServices: windowsServices);
                    },
                  ),
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: tokens.info,
                      foregroundColor: ctx.onColor(tokens.info),
                    ),
                    icon: const Icon(Icons.code, size: 15),
                    label: Text(
                      tr.winAtivarNoEdgeManual,
                      style: context.text.bodySmall?.copyWith(color: ctx.onColor(tokens.info)),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      showChromeGuideDialog(context, isEdge: true, windowsServices: windowsServices);
                    },
                  ),
                  FilledButton.icon(
                    style: FilledButton.styleFrom(
                      backgroundColor: tokens.warning,
                      foregroundColor: ctx.onColor(tokens.warning),
                    ),
                    icon: const Icon(Icons.extension, size: 15),
                    label: Text(
                      tr.winAtivarNoFirefoxManualXpi,
                      style: context.text.bodySmall?.copyWith(color: ctx.onColor(tokens.warning)),
                    ),
                    onPressed: () {
                      Navigator.pop(ctx);
                      showFirefoxGuideDialog(context, windowsServices: windowsServices);
                    },
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(tr.fechar),
        ),
      ],
    ),
  );
}

/// Runs the full 1-click setup workflow and coordinates optional confirmed restart.
Future<UnifiedBrowserSetupResult> runUnifiedBrowserSetupFlow(
  BuildContext context, {
  required bool isAntiCheatActive,
  required Future<void> Function() onRefresh,
  required void Function(String message, bool ok) onFeedback,
  VoidCallback? onPolkitFallback,
  @visibleForTesting bool? isWindowsOverride,
  @visibleForTesting WindowsPlatformServices? windowsServicesOverride,
}) async {
  final isWindows =
      isWindowsOverride ?? (windowsServicesOverride != null) || ChronosGuardService.isWindows;
  final result = await ChronosGuardService.installAndProtectAllBrowsers(
    isAntiCheatActive: isAntiCheatActive,
    windowsServices: windowsServicesOverride,
    isWindowsOverride: isWindows,
  );
  await onRefresh();
  onFeedback(result.message, result.success);

  if (!isWindows && result.polkitUnavailableOrCancelled && onPolkitFallback != null && context.mounted) {
    onPolkitFallback();
  }

  if (isWindows && !result.success && context.mounted) {
    await showWindowsManualSetupDialog(
      context,
      guardStatus: result.guardStatus,
      browsers: result.installReport.browsers,
      windowsServices: windowsServicesOverride,
    );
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
