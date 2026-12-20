import 'dart:io' show Platform;

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/services/focused_browser_policy.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:flutter/material.dart';

/// Prompt exhibited inside Chronos or in Flutter overlays when a social service
/// is blocked by FILTER-GUARD because its HTML/CSS filters cannot be injected
/// outside a supported browser.
class FilterGuardBlockPrompt extends StatelessWidget {
  final String serviceId;
  final String serviceName;
  final List<String> activeServiceIds;
  final ValueChanged<String> onOpenFocusedBrowser;
  final VoidCallback? onDismiss;
  final bool? isAndroidOverride;

  const FilterGuardBlockPrompt({
    super.key,
    required this.serviceId,
    required this.serviceName,
    this.activeServiceIds = const <String>[],
    required this.onOpenFocusedBrowser,
    this.onDismiss,
    this.isAndroidOverride,
  });

  bool get _isAndroid => isAndroidOverride ?? Platform.isAndroid;

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final theme = Theme.of(context);
    final cs = theme.colorScheme;
    final tokens = context.tokens;
    final resolvedSpec = FocusedBrowserPolicy.serviceById(serviceId);
    final display = serviceName.trim().isNotEmpty
        ? serviceName.trim()
        : (resolvedSpec?.displayName ?? serviceId);
    final targetServiceId = resolvedSpec?.id ?? serviceId.trim().toLowerCase();

    return Scaffold(
      backgroundColor: theme.scaffoldBackgroundColor,
      body: SafeArea(
        child: Center(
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
                    color: cs.outlineVariant.withValues(alpha: 0.45),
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
                          color: cs.primaryContainer.withValues(alpha: 0.7),
                          shape: const StadiumBorder(),
                        ),
                        child: Text(
                          tr.filtroSemSuporteBadge,
                          style: theme.textTheme.labelSmall?.copyWith(
                            color: cs.onPrimaryContainer,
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
                            color: cs.primary.withValues(alpha: 0.14),
                            borderRadius: BorderRadius.circular(tokens.radiusMd),
                          ),
                          child: Icon(
                            Icons.filter_alt_rounded,
                            color: cs.primary,
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Text(
                            display,
                            style: theme.textTheme.headlineSmall?.copyWith(
                              fontWeight: FontWeight.w800,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 14),
                    Text(
                      _isAndroid
                          ? tr.filtroSemSuporteAndroid(display)
                          : tr.filtroSemSuporteDesktop(display),
                      style: theme.textTheme.bodyMedium?.copyWith(
                        color: cs.onSurfaceVariant,
                        height: 1.45,
                      ),
                    ),
                    if (_isAndroid) ...[
                      const SizedBox(height: 22),
                      FilledButton.icon(
                        key: const ValueKey('filter_guard_open_focused_browser'),
                        onPressed: () => onOpenFocusedBrowser(targetServiceId),
                        icon: const Icon(Icons.public_rounded),
                        label: Text(tr.abrirNoNavegadorFocado),
                      ),
                    ],
                    if (onDismiss != null) ...[
                      SizedBox(height: _isAndroid ? 10 : 22),
                      OutlinedButton(
                        onPressed: onDismiss,
                        child: Text(tr.voltarParaInicio),
                      ),
                    ],
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
