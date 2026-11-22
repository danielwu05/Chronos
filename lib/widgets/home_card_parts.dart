import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../services/app_locale.dart';
import '../theme/theme_context.dart';

/// Shared building blocks of the Início cards (detected group / live monitor and Pomodoro),
/// so both cards line up: same header, same big time, same progress bar.

/// Outer padding of every Início card.
double homeCardPadding(BuildContext context) => context.space(5);

/// Icon + title (ellipsized) + status badge on the right.
class HomeCardHeader extends StatelessWidget {
  final Object? icon;
  final Widget? leading;
  final Color iconColor;
  final String title;
  final String badgeLabel;
  final Color badgeColor;

  const HomeCardHeader({
    super.key,
    this.icon,
    this.leading,
    required this.iconColor,
    required this.title,
    required this.badgeLabel,
    required this.badgeColor,
  }) : assert(icon != null || leading != null, 'Provide either icon or leading');

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Row(
      children: [
        leading ?? PhosphorIcon(icon!, color: iconColor, size: 26),
        SizedBox(width: context.space(2)),
        Expanded(
          child: Text(
            title,
            overflow: TextOverflow.ellipsis,
            style: context.text.titleMedium?.copyWith(fontWeight: FontWeight.bold, color: tokens.text),
          ),
        ),
        SizedBox(width: context.space(2)),
        // The badge may shrink (ellipsis) so long labels never push the row past its width.
        Flexible(
          child: Container(
          padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1)),
          decoration: BoxDecoration(
            color: badgeColor,
            borderRadius: BorderRadius.circular(tokens.radiusLg),
          ),
          child: Text(
            badgeLabel,
            overflow: TextOverflow.ellipsis,
            maxLines: 1,
            style: context.text.labelSmall?.copyWith(
              fontWeight: FontWeight.bold,
              color: context.onColor(badgeColor),
            ),
          ),
        ),
        ),
      ],
    );
  }
}

/// The big centered time (HH:MM:SS or MM:SS), identical in both cards.
class HomeHeroTime extends StatelessWidget {
  final String text;
  final Color color;

  const HomeHeroTime({super.key, required this.text, required this.color});

  @override
  Widget build(BuildContext context) {
    return FittedBox(
      fit: BoxFit.scaleDown,
      child: Text(
        text,
        style: context.text.displayLarge?.copyWith(
          fontWeight: FontWeight.w900,
          fontFamily: context.tokens.fontMono,
          letterSpacing: 2,
          color: color,
        ),
      ),
    );
  }
}

/// Thin rounded progress bar under the big time.
class HomeProgressBar extends StatelessWidget {
  final double value;
  final Color color;

  const HomeProgressBar({super.key, required this.value, required this.color});

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return ClipRRect(
      borderRadius: BorderRadius.circular(tokens.radiusSm),
      child: LinearProgressIndicator(
        value: value.clamp(0.0, 1.0),
        minHeight: 8,
        backgroundColor: tokens.mutedBg,
        valueColor: AlwaysStoppedAnimation<Color>(color),
      ),
    );
  }
}

/// 3-part metrics row under the progress bar: Consumido hoje, Cota diária, Reinício.
class HomeMetricsRow extends StatelessWidget {
  final String consumed;
  final String quota;
  final String? quotaPercent;
  final String resetTime;

  const HomeMetricsRow({
    super.key,
    required this.consumed,
    required this.quota,
    this.quotaPercent,
    this.resetTime = '00:00',
  });

  Widget _metricCol(BuildContext context, IconData icon, String label, String value) {
    final tokens = context.tokens;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.center,
      children: [
        Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(icon, size: 12, color: tokens.mutedText),
            SizedBox(width: context.space(1)),
            Flexible(
              child: Text(
                label,
                style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ],
        ),
        SizedBox(height: context.space(1)),
        Text(
          value,
          style: context.text.labelMedium?.copyWith(
            fontWeight: FontWeight.bold,
            fontFamily: tokens.fontMono,
            color: tokens.text,
          ),
          overflow: TextOverflow.ellipsis,
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    final quotaLabel = quotaPercent != null ? '$quota ($quotaPercent)' : quota;

    return Container(
      padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(2)),
      decoration: BoxDecoration(
        color: tokens.mutedBg.withValues(alpha: 0.5),
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        border: Border.all(color: tokens.border.withValues(alpha: 0.4), width: tokens.borderWidth),
      ),
      child: Row(
        children: [
          Expanded(
            child: _metricCol(
              context,
              Icons.timelapse,
              tr.homeConsumido,
              consumed,
            ),
          ),
          Container(width: 1, height: 26, color: tokens.border.withValues(alpha: 0.5)),
          Expanded(
            child: _metricCol(
              context,
              Icons.flag_outlined,
              tr.homeCotaDiaria,
              quotaLabel,
            ),
          ),
          Container(width: 1, height: 26, color: tokens.border.withValues(alpha: 0.5)),
          Expanded(
            child: _metricCol(
              context,
              Icons.schedule,
              tr.homeReinicio,
              resetTime,
            ),
          ),
        ],
      ),
    );
  }
}

/// Aligned bottom activity bar for the time card (matches Pomodoro's bottom button line).
class HomeActivityBar extends StatelessWidget {
  final IconData icon;
  final Color iconColor;
  final String label;
  final String? statusBadge;
  final Color? statusBadgeColor;
  final List<Widget> extraBadges;

  const HomeActivityBar({
    super.key,
    required this.icon,
    required this.iconColor,
    required this.label,
    this.statusBadge,
    this.statusBadgeColor,
    this.extraBadges = const [],
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;
    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: context.space(3),
        vertical: context.space(2),
      ),
      decoration: BoxDecoration(
        color: tokens.mutedBg,
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        border: Border.all(color: tokens.border.withValues(alpha: 0.5), width: tokens.borderWidth),
      ),
      child: Row(
        children: [
          Icon(icon, size: 16, color: iconColor),
          SizedBox(width: context.space(2)),
          Expanded(
            child: Text(
              label,
              style: context.text.bodySmall?.copyWith(
                color: tokens.text,
                fontWeight: FontWeight.w600,
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (statusBadge != null) ...[
            SizedBox(width: context.space(2)),
            Container(
              padding: EdgeInsets.symmetric(horizontal: context.space(2), vertical: context.space(1)),
              decoration: BoxDecoration(
                color: (statusBadgeColor ?? tokens.primary).withValues(alpha: 0.14),
                borderRadius: BorderRadius.circular(tokens.radiusSm),
              ),
              child: Text(
                statusBadge!,
                style: context.text.labelSmall?.copyWith(
                  color: statusBadgeColor ?? tokens.primary,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ],
          ...extraBadges,
        ],
      ),
    );
  }
}
