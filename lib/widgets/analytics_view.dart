import 'dart:io';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:flutter/material.dart';
import 'package:chronos_app/src/rust/api/history.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import '../theme/chronos_styles.dart';
import '../theme/chronos_icons.dart';
import 'chronos_card.dart';

class AnalyticsView extends StatefulWidget {
  const AnalyticsView({super.key});

  @override
  State<AnalyticsView> createState() => _AnalyticsViewState();
}

class _AnalyticsViewState extends State<AnalyticsView> {
  AnalyticsSummaryDto? _summary;
  AttemptsSummaryDto? _attemptsSummary;
  List<YtExemptTotalDto> _ytExemptToday = const [];
  List<YtExemptTotalDto> _ytExempt7d = const [];
  bool _loading = true;
  bool _exporting = false;

  @override
  void initState() {
    super.initState();
    _loadSummary();
  }

  Future<void> _handleExportCsv() async {
    if (_exporting) return;
    setState(() => _exporting = true);
    try {
      final res = await exportHistoryCsv(days: 30);
      if (mounted) {
        var msg = res.message;
        if (res.success && Platform.isAndroid) {
          final match = RegExp(r"'([^']+)'").firstMatch(res.message);
          final filePath = match?.group(1);
          if (filePath != null && filePath.isNotEmpty) {
            final tr = AppLocalizations.of(context);
            final savedTo = await AndroidPlatformServices().shareOrSaveExport(
              filePath: filePath,
              mimeType: 'text/csv',
              title: tr.exportarCsv,
            );
            if (savedTo != null && savedTo.isNotEmpty) {
              msg = '$msg\nSalvo em $savedTo';
            }
          }
        }
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          context.feedbackSnackBar(msg, ok: res.success),
        );
      }
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          context.feedbackSnackBar(e.toString(), ok: false),
        );
      }
    } finally {
      if (mounted) setState(() => _exporting = false);
    }
  }

  Future<void> _loadSummary() async {
    setState(() => _loading = true);
    try {
      final s = await getAnalyticsSummary();
      final ytToday = await getYoutubeExemptTotals(days: 1);
      final yt7d = await getYoutubeExemptTotals(days: 7);
      AttemptsSummaryDto? attempts;
      try {
        attempts = await getAttemptsSummary(days: 7);
      } catch (_) {}
      if (mounted) {
        setState(() {
          _summary = s;
          _attemptsSummary = attempts;
          _ytExemptToday = ytToday;
          _ytExempt7d = yt7d;
          _loading = false;
        });
      }
    } catch (_) {
      if (mounted) setState(() => _loading = false);
    }
  }

  String _formatDuration(int totalSeconds) {
    if (totalSeconds <= 0) return '0m';
    final hours = totalSeconds ~/ 3600;
    final minutes = (totalSeconds % 3600) ~/ 60;
    if (hours > 0 && minutes > 0) {
      return tr.p0HP1M(hours, minutes);
    } else if (hours > 0) {
      return '${hours}h';
    } else {
      return '${minutes}m';
    }
  }

  Object _getIconForType(String targetType, ChronosStyleTokens tokens) {
    switch (targetType.toUpperCase()) {
      case 'SITE':
      case 'SITE_GROUP':
        return styledPhosphorIcon(PhosphorIcons.globe, tokens.iconWeight);
      case 'GROUP':
        return styledPhosphorIcon(PhosphorIcons.gameController, tokens.iconWeight);
      case 'KEYWORD':
        return styledPhosphorIcon(PhosphorIcons.key, tokens.iconWeight);
      case 'APP':
      default:
        return styledPhosphorIcon(PhosphorIcons.appWindow, tokens.iconWeight);
    }
  }

  Color _getColorForType(String targetType, ChronosStyleTokens tokens) {
    switch (targetType.toUpperCase()) {
      case 'SITE':
      case 'SITE_GROUP':
        return tokens.info;
      case 'GROUP':
        return tokens.accent;
      case 'KEYWORD':
        return tokens.warning;
      case 'APP':
      default:
        return tokens.primary;
    }
  }

  /// Day labels shrink instead of wrapping letter by letter in the narrow bars.
  static Widget _oneLine(Text text) => FittedBox(fit: BoxFit.scaleDown, child: text);

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;

    if (_loading && _summary == null) {
      return const Center(child: CircularProgressIndicator());
    }

    final s = _summary;
    final totalToday = s?.totalConsumedTodaySeconds ?? 0;
    final total7d = s?.totalConsumed7DSeconds ?? 0;
    final avg7d = s?.dailyAverage7DSeconds ?? 0;
    final peakLabel =
        (s?.peakDayLabel.isNotEmpty ?? false) ? s!.peakDayLabel : tr.semDados;
    final peakSeconds = s?.peakDaySeconds ?? 0;
    final compPercent = s?.comparisonVsPrevWeekPercent ?? 0.0;
    final topEntities = s?.topEntities7D ?? [];
    final dailyBreakdown = s?.dailyBreakdown7D ?? [];

    return LayoutBuilder(
      builder: (context, constraints) {
        final isWide = constraints.maxWidth > 900;

        return RefreshIndicator(
          onRefresh: _loadSummary,
          child: SingleChildScrollView(
            physics: const AlwaysScrollableScrollPhysics(),
            padding: EdgeInsets.all(context.space(4)),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                // Header com Título e Botão de Atualizar
                LayoutBuilder(
                  builder: (context, constraints) {
                    final isNarrow = constraints.maxWidth < 620;
                    final textColumn = Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          tr.estatisticasDeTempoDeTela,
                          style: context.text.headlineSmall?.copyWith(
                            fontWeight: FontWeight.bold,
                            letterSpacing: -0.5,
                            color: tokens.text,
                          ),
                        ),
                        SizedBox(height: context.space(1)),
                        Text(
                          tr.consumoConsolidadoTendenciasSemanaisERanking,
                          style: context.text.bodyMedium?.copyWith(
                            color: tokens.mutedText,
                          ),
                        ),
                      ],
                    );

                    final exportButton = OutlinedButton.icon(
                      style: OutlinedButton.styleFrom(
                        padding: EdgeInsets.symmetric(
                          horizontal: context.space(3),
                          vertical: context.space(2),
                        ),
                      ),
                      icon: _exporting
                          ? SizedBox(
                              width: 16,
                              height: 16,
                              child: CircularProgressIndicator(
                                strokeWidth: 2,
                                color: tokens.primary,
                              ),
                            )
                          : const ChronosIcon(ChronosGlyph.arrowDown, size: 16),
                      label: Text(
                        tr.exportarCsv,
                        style: TextStyle(
                          fontSize: context.text.labelSmall?.fontSize,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                      onPressed: _exporting ? null : _handleExportCsv,
                    );

                    final refreshButton = FilledButton.tonalIcon(
                      style: FilledButton.styleFrom(
                        padding: EdgeInsets.symmetric(
                          horizontal: context.space(3),
                          vertical: context.space(2),
                        ),
                      ),
                      icon: const ChronosIcon(ChronosGlyph.refresh, size: 16),
                      label: Text(
                        tr.atualizar,
                        // No color here: the button's foreground must win (textTheme styles carry onSurface).
                        style: TextStyle(
                          fontSize: context.text.labelSmall?.fontSize,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                      onPressed: _loadSummary,
                    );

                    if (isNarrow) {
                      return Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          textColumn,
                          SizedBox(height: context.space(3)),
                          Wrap(
                            spacing: context.space(2),
                            runSpacing: context.space(2),
                            children: [
                              exportButton,
                              refreshButton,
                            ],
                          ),
                        ],
                      );
                    }

                    return Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Expanded(child: textColumn),
                        SizedBox(width: context.space(3)),
                        exportButton,
                        SizedBox(width: context.space(2)),
                        refreshButton,
                      ],
                    );
                  },
                ),
                SizedBox(height: context.space(4)),

                // 4 Cards de Métricas Principais (KPIs)
                if (isWide)
                  Row(
                    children: [
                      Expanded(
                        child: _MetricCard(
                          title: tr.consumoHoje,
                          value: _formatDuration(totalToday),
                          subtitle: tr.tempoEmAppsSitesMonitorados,
                          icon: styledPhosphorIcon(PhosphorIcons.calendar, tokens.iconWeight),
                          color: tokens.primary,
                        ),
                      ),
                      SizedBox(width: context.space(3)),
                      Expanded(
                        child: _MetricCard(
                          title: tr.mediaSemanal,
                          value: tr.cotaDiariaCurta(_formatDuration(avg7d)),
                          subtitle: tr.baseadoNosUltimos7Dias,
                          icon: styledPhosphorIcon(PhosphorIcons.clockCountdown, tokens.iconWeight),
                          color: tokens.info,
                        ),
                      ),
                      SizedBox(width: context.space(3)),
                      Expanded(
                        child: _MetricCard(
                          title: tr.diaDePico,
                          value: peakSeconds > 0
                              ? _formatDuration(peakSeconds)
                              : '0m',
                          subtitle: peakLabel,
                          icon: styledPhosphorIcon(PhosphorIcons.chartBar, tokens.iconWeight),
                          color: tokens.warning,
                        ),
                      ),
                      SizedBox(width: context.space(3)),
                      Expanded(
                        child: _MetricCard(
                          title: tr.tendenciaVsSemanaAnterior,
                          value: compPercent == 0.0
                              ? tr.estavel
                              : '${compPercent > 0 ? '+' : ''}${compPercent.toStringAsFixed(1)}%',
                          subtitle: compPercent > 0
                              ? tr.maisTempoDeTela
                              : tr.menosTempoDeTela,
                          icon: compPercent > 0
                              ? styledPhosphorIcon(PhosphorIcons.trendUp, tokens.iconWeight)
                              : styledPhosphorIcon(PhosphorIcons.trendDown, tokens.iconWeight),
                          color: compPercent > 0 ? tokens.danger : tokens.success,
                        ),
                      ),
                    ],
                  )
                else
                  Column(
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: _MetricCard(
                              title: tr.consumoHoje,
                              value: _formatDuration(totalToday),
                              subtitle: tr.appsSitesMonitorados,
                              icon: styledPhosphorIcon(PhosphorIcons.calendar, tokens.iconWeight),
                              color: tokens.primary,
                            ),
                          ),
                          SizedBox(width: context.space(3)),
                          Expanded(
                            child: _MetricCard(
                              title: tr.mediaDiaria,
                              value: tr.cotaDiariaCurta(_formatDuration(avg7d)),
                              subtitle: tr.ultimos7Dias,
                              icon: styledPhosphorIcon(PhosphorIcons.clockCountdown, tokens.iconWeight),
                              color: tokens.info,
                            ),
                          ),
                        ],
                      ),
                      SizedBox(height: context.space(3)),
                      Row(
                        children: [
                          Expanded(
                            child: _MetricCard(
                              title: tr.diaDePico,
                              value: peakSeconds > 0
                              ? _formatDuration(peakSeconds)
                              : '0m',
                              subtitle: peakLabel,
                              icon: styledPhosphorIcon(PhosphorIcons.chartBar, tokens.iconWeight),
                              color: tokens.warning,
                            ),
                          ),
                          SizedBox(width: context.space(3)),
                          Expanded(
                            child: _MetricCard(
                              title: tr.tendencia,
                              value: compPercent == 0.0
                                  ? tr.estavel
                                  : '${compPercent > 0 ? '+' : ''}${compPercent.toStringAsFixed(1)}%',
                              subtitle: compPercent > 0
                                  ? tr.maisTela
                                  : tr.menosTela,
                              icon: compPercent > 0
                                  ? styledPhosphorIcon(PhosphorIcons.trendUp, tokens.iconWeight)
                                  : styledPhosphorIcon(PhosphorIcons.trendDown, tokens.iconWeight),
                              color: compPercent > 0
                                  ? tokens.danger
                                  : tokens.success,
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                if (_ytExemptToday.isNotEmpty || _ytExempt7d.isNotEmpty) ...[
                  SizedBox(height: context.space(3)),
                  _MetricCard(
                    title: tr.tempoIsentoNoYoutubeListaBranca,
                    value: _formatDuration(_ytExemptToday.fold<int>(
                        0, (a, e) => a + e.seconds.toInt())),
                    subtitle: [
                      tr.hojeNaoDescontou,
                      for (final e in _ytExempt7d)
                        tr.p0P1Em7Dias(
                            e.label, _formatDuration(e.seconds.toInt())),
                    ].join('\n'),
                    icon: Icons.smart_display,
                    color: tokens.accent,
                  ),
                ],
                SizedBox(height: context.space(5)),

                // Gráfico de Barras dos Últimos 7 Dias
                ChronosCard(
                  child: Padding(
                    padding: EdgeInsets.all(context.space(4)),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        LayoutBuilder(
                          builder: (context, headerConstraints) {
                            final isCompact = headerConstraints.maxWidth < 520;
                            final titleWidget = Row(
                              children: [
                                Icon(
                                  Icons.bar_chart,
                                  color: tokens.primary,
                                  size: 22,
                                ),
                                SizedBox(width: context.space(2)),
                                Expanded(
                                  child: Text(
                                    tr.consumoDiarioNosUltimos7Dias,
                                    style: context.text.titleMedium?.copyWith(
                                      fontWeight: FontWeight.bold,
                                      color: tokens.text,
                                    ),
                                    overflow: TextOverflow.ellipsis,
                                  ),
                                ),
                              ],
                            );

                            final totalBadge = Text(
                              tr.totalP0(_formatDuration(total7d)),
                              style: context.text.bodyMedium?.copyWith(
                                fontWeight: FontWeight.bold,
                                color: tokens.primary,
                                fontFamily: tokens.fontMono,
                              ),
                            );

                            if (isCompact) {
                              return Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  titleWidget,
                                  SizedBox(height: context.space(1)),
                                  totalBadge,
                                ],
                              );
                            }

                            return Row(
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              children: [
                                Expanded(child: titleWidget),
                                SizedBox(width: context.space(2)),
                                totalBadge,
                              ],
                            );
                          },
                        ),
                        SizedBox(height: context.space(4)),
                        if (dailyBreakdown.isEmpty)
                          Padding(
                            padding: EdgeInsets.symmetric(
                                vertical: context.space(6)),
                            child: Center(
                              child: Text(
                                tr.nenhumDadoDiarioRegistrado,
                                style: context.text.bodyMedium?.copyWith(
                                  color: tokens.mutedText,
                                ),
                              ),
                            ),
                          )
                        else
                          SizedBox(
                            height: 190,
                            child: Row(
                              crossAxisAlignment: CrossAxisAlignment.end,
                              children: dailyBreakdown.map((item) {
                                final maxSeconds =
                                    peakSeconds > 0 ? peakSeconds : 1;
                                final fraction = (item.consumedSeconds /
                                        maxSeconds)
                                    .clamp(0.04, 1.0);

                                return Expanded(
                                  child: Padding(
                                    padding: EdgeInsets.symmetric(
                                        horizontal: context.space(1)),
                                    child: Column(
                                      mainAxisAlignment:
                                          MainAxisAlignment.end,
                                      children: [
                                        // Valor em tempo acima da barra
                                        Text(
                                          _formatDuration(item.consumedSeconds),
                                          style: context.text.labelSmall
                                              ?.copyWith(
                                            fontFamily: tokens.fontMono,
                                            fontWeight: item.isToday
                                                ? FontWeight.bold
                                                : FontWeight.normal,
                                            color: item.isToday
                                                ? tokens.primary
                                                : tokens.mutedText,
                                          ),
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                        ),
                                        SizedBox(height: context.space(1)),

                                        // Barra estilizada
                                        Flexible(
                                          child: FractionallySizedBox(
                                            heightFactor: fraction,
                                            child: Container(
                                              decoration: BoxDecoration(
                                                gradient: item.isToday
                                                    ? LinearGradient(
                                                        begin: Alignment
                                                            .bottomCenter,
                                                        end: Alignment.topCenter,
                                                        colors: [
                                                          tokens.primary
                                                              .withValues(
                                                                  alpha: 0.5),
                                                          tokens.primary,
                                                        ],
                                                      )
                                                    : (item.consumedSeconds > 0
                                                        ? LinearGradient(
                                                            begin: Alignment
                                                                .bottomCenter,
                                                            end: Alignment
                                                                .topCenter,
                                                            colors: [
                                                              tokens.accent
                                                                  .withValues(
                                                                      alpha:
                                                                          0.35),
                                                              tokens.accent,
                                                            ],
                                                          )
                                                        : null),
                                                color: item.consumedSeconds == 0
                                                    ? tokens.mutedBg
                                                    : null,
                                                borderRadius:
                                                    BorderRadius.circular(
                                                        tokens.radiusSm),
                                                border: Border.all(
                                                  color: item.isToday
                                                      ? tokens.primary
                                                      : tokens.border,
                                                  width: item.isToday
                                                      ? tokens.borderWidth * 1.5
                                                      : tokens.borderWidth,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ),
                                        SizedBox(height: context.space(2)),

                                        // Rótulo do Dia da Semana
                                        _oneLine(Text(
                                          item.dayLabel,
                                          style: context.text.labelSmall
                                              ?.copyWith(
                                            fontWeight: item.isToday
                                                ? FontWeight.bold
                                                : FontWeight.w600,
                                            color: item.isToday
                                                ? tokens.primary
                                                : tokens.text,
                                          ),
                                        )),
                                        if (item.dateStr.isNotEmpty)
                                          _oneLine(Text(
                                            item.dateStr,
                                            style: context.text.labelSmall
                                                ?.copyWith(
                                              color: tokens.mutedText,
                                              fontFamily: tokens.fontMono,
                                            ),
                                          )),
                                      ],
                                    ),
                                  ),
                                );
                              }).toList(),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
                SizedBox(height: context.space(5)),

                // Top 5 Apps & Sites Mais Consumidos
                ChronosCard(
                  child: Padding(
                    padding: EdgeInsets.all(context.space(4)),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Icon(
                              Icons.leaderboard,
                              color: tokens.accent,
                              size: 22,
                            ),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                tr.top5AppsSitesMaisConsumidos,
                                style: context.text.titleMedium?.copyWith(
                                  fontWeight: FontWeight.bold,
                                  color: tokens.text,
                                ),
                              ),
                            ),
                          ],
                        ),
                        SizedBox(height: context.space(3)),
                        if (topEntities.isEmpty)
                          Padding(
                            padding: EdgeInsets.symmetric(
                                vertical: context.space(5)),
                            child: Center(
                              child: Text(
                                tr.nenhumaAtividadeRegistradaNaSemanaAinda,
                                style: context.text.bodyMedium?.copyWith(
                                  color: tokens.mutedText,
                                ),
                              ),
                            ),
                          )
                        else
                          ListView.separated(
                            shrinkWrap: true,
                            physics: const NeverScrollableScrollPhysics(),
                            itemCount: topEntities.length,
                            separatorBuilder: (_, _) =>
                                SizedBox(height: context.space(3)),
                            itemBuilder: (context, index) {
                              final item = topEntities[index];
                              final color =
                                  _getColorForType(item.targetType, tokens);
                              final icon = _getIconForType(item.targetType, tokens);
                              final rank = index + 1;

                              return Container(
                                padding: EdgeInsets.all(context.space(3)),
                                decoration: BoxDecoration(
                                  color: tokens.mutedBg,
                                  borderRadius: BorderRadius.circular(
                                      tokens.radiusSm),
                                  border: Border.all(
                                    color: tokens.border,
                                    width: tokens.borderWidth,
                                  ),
                                ),
                                child: Column(
                                  children: [
                                    Row(
                                      children: [
                                        // Posição no ranking
                                        Container(
                                          width: 24,
                                          height: 24,
                                          alignment: Alignment.center,
                                          decoration: BoxDecoration(
                                            color: rank == 1
                                                ? tokens.warning.withValues(
                                                    alpha: 0.2)
                                                : tokens.cardBg,
                                            shape: BoxShape.circle,
                                            border: Border.all(
                                              color: rank == 1
                                                  ? tokens.warning
                                                  : tokens.border,
                                              width: tokens.borderWidth,
                                            ),
                                          ),
                                          child: Text(
                                            '$rank',
                                            style: context.text.labelSmall
                                                ?.copyWith(
                                              fontWeight: FontWeight.bold,
                                              fontFamily: tokens.fontMono,
                                              // Gold stays on border/tint; the digit must stay legible.
                                              color: tokens.text,
                                            ),
                                          ),
                                        ),
                                        SizedBox(width: context.space(2)),

                                        // Ícone
                                        PhosphorIcon(icon, size: 20, color: color),
                                        SizedBox(width: context.space(2)),

                                        // Nome do app/site
                                        Expanded(
                                          child: Column(
                                            crossAxisAlignment:
                                                CrossAxisAlignment.start,
                                            children: [
                                              Text(
                                                item.displayName,
                                                style: context.text.bodyMedium
                                                    ?.copyWith(
                                                  fontWeight: FontWeight.bold,
                                                  color: tokens.text,
                                                ),
                                                overflow:
                                                    TextOverflow.ellipsis,
                                              ),
                                              Text(
                                                item.targetType,
                                                style: context.text.labelSmall
                                                    ?.copyWith(
                                                  color: color,
                                                  fontWeight:
                                                      FontWeight.bold,
                                                ),
                                                overflow:
                                                    TextOverflow.ellipsis,
                                              ),
                                            ],
                                          ),
                                        ),
                                        SizedBox(width: context.space(2)),

                                        // Tempo e Porcentagem
                                        Flexible(
                                          child: Column(
                                            crossAxisAlignment:
                                                CrossAxisAlignment.end,
                                            children: [
                                              FittedBox(
                                                fit: BoxFit.scaleDown,
                                                alignment:
                                                    Alignment.centerRight,
                                                child: Text(
                                                  _formatDuration(
                                                      item.consumedSeconds),
                                                  style: context.text.bodyMedium
                                                      ?.copyWith(
                                                    fontWeight: FontWeight.bold,
                                                    fontFamily: tokens.fontMono,
                                                    color: tokens.text,
                                                  ),
                                                ),
                                              ),
                                              FittedBox(
                                                fit: BoxFit.scaleDown,
                                                alignment:
                                                    Alignment.centerRight,
                                                child: Text(
                                                  tr.p0DoTotal(item.percentage
                                                      .toStringAsFixed(1)),
                                                  style: context.text.labelSmall
                                                      ?.copyWith(
                                                    color: tokens.mutedText,
                                                    fontFamily: tokens.fontMono,
                                                  ),
                                                ),
                                              ),
                                            ],
                                          ),
                                        ),
                                      ],
                                    ),
                                    SizedBox(height: context.space(2)),

                                    // Barra horizontal de proporção
                                    ClipRRect(
                                      borderRadius: BorderRadius.circular(
                                          tokens.radiusSm),
                                      child: LinearProgressIndicator(
                                        value: (item.percentage / 100.0)
                                            .clamp(0.01, 1.0),
                                        minHeight: 6,
                                        backgroundColor: tokens.border,
                                        valueColor:
                                            AlwaysStoppedAnimation<Color>(
                                                color),
                                      ),
                                    ),
                                  ],
                                ),
                              );
                            },
                          ),
                      ],
                    ),
                  ),
                ),

                SizedBox(height: context.space(5)),

                _buildAttemptsSection(context, tokens),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildAttemptsSection(
    BuildContext context,
    ChronosStyleTokens tokens,
  ) {
    final att = _attemptsSummary;
    final totalToday = att?.totalToday.toInt() ?? 0;
    final gaveUpToday = att?.gaveUpToday.toInt() ?? 0;
    final total7d = att?.total7D.toInt() ?? 0;
    final gaveUp7d = att?.gaveUp7D.toInt() ?? 0;
    final daily = att?.dailyBreakdown7D ?? const <DailyAttemptsDto>[];
    final top = att?.topEntities7D ?? const <TopAttemptEntityDto>[];
    final maxDaily = daily.fold<int>(
      1,
      (prev, e) => e.totalCount.toInt() > prev ? e.totalCount.toInt() : prev,
    );

    return ChronosCard(
      key: const ValueKey('analytics_attempts_card'),
      child: Padding(
        padding: EdgeInsets.all(context.space(4)),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                PhosphorIcon(
                  styledPhosphorIcon(
                    PhosphorIcons.handPalm,
                    tokens.iconWeight,
                  ),
                  size: 18,
                  color: tokens.warning,
                ),
                SizedBox(width: context.space(2)),
                Expanded(
                  child: Text(
                    tr.metricasTentativasTitulo,
                    style: context.text.titleMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                      color: tokens.text,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ],
            ),
            SizedBox(height: context.space(3)),
            Wrap(
              spacing: context.space(3),
              runSpacing: context.space(2),
              children: [
                _AttemptStatChip(
                  label: tr.metricasTentativasHoje,
                  value: '$totalToday',
                  color: tokens.danger,
                ),
                _AttemptStatChip(
                  label: tr.metricasDesistenciasHoje,
                  value: '$gaveUpToday',
                  color: tokens.success,
                ),
                _AttemptStatChip(
                  label: tr.metricasTentativas7d,
                  value: '$total7d',
                  color: tokens.warning,
                ),
                _AttemptStatChip(
                  label: tr.metricasDesistencias7d,
                  value: '$gaveUp7d',
                  color: tokens.primary,
                ),
              ],
            ),
            if (total7d == 0 && top.isEmpty) ...[
              SizedBox(height: context.space(3)),
              Text(
                tr.metricasSemTentativas,
                style: context.text.bodySmall?.copyWith(color: tokens.mutedText),
              ),
            ] else ...[
              if (daily.isNotEmpty) ...[
                SizedBox(height: context.space(4)),
                Text(
                  tr.metricasTentativasPorDia,
                  style: context.text.labelMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.mutedText,
                  ),
                ),
                SizedBox(height: context.space(2)),
                SizedBox(
                  height: 92,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.end,
                    children: [
                      for (final d in daily)
                        Expanded(
                          child: Padding(
                            padding: const EdgeInsets.symmetric(horizontal: 4),
                            child: Column(
                              mainAxisAlignment: MainAxisAlignment.end,
                              children: [
                                Text(
                                  '${d.totalCount}',
                                  style: context.text.labelSmall?.copyWith(
                                    color: tokens.mutedText,
                                    fontFamily: tokens.fontMono,
                                  ),
                                ),
                                const SizedBox(height: 4),
                                Container(
                                  height: ((d.totalCount.toInt() / maxDaily) * 44)
                                      .clamp(4.0, 44.0),
                                  decoration: BoxDecoration(
                                    color: d.isToday
                                        ? tokens.warning
                                        : tokens.primary.withValues(alpha: 0.7),
                                    borderRadius: BorderRadius.circular(
                                      tokens.radiusSm,
                                    ),
                                  ),
                                ),
                                const SizedBox(height: 4),
                                Text(
                                  d.dayLabel,
                                  style: context.text.labelSmall?.copyWith(
                                    color: d.isToday
                                        ? tokens.text
                                        : tokens.mutedText,
                                    fontWeight: d.isToday
                                        ? FontWeight.bold
                                        : FontWeight.normal,
                                  ),
                                  overflow: TextOverflow.ellipsis,
                                ),
                              ],
                            ),
                          ),
                        ),
                    ],
                  ),
                ),
              ],
              if (top.isNotEmpty) ...[
                SizedBox(height: context.space(4)),
                Text(
                  tr.metricasTopEntidadesTentadas,
                  style: context.text.labelMedium?.copyWith(
                    fontWeight: FontWeight.bold,
                    color: tokens.mutedText,
                  ),
                ),
                SizedBox(height: context.space(2)),
                for (final item in top)
                  Padding(
                    padding: EdgeInsets.only(bottom: context.space(2)),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            PhosphorIcon(
                              _getIconForType(item.targetType, tokens),
                              size: 16,
                              color: _getColorForType(item.targetType, tokens),
                            ),
                            SizedBox(width: context.space(2)),
                            Expanded(
                              child: Text(
                                item.displayName,
                                style: context.text.bodyMedium?.copyWith(
                                  fontWeight: FontWeight.w600,
                                  color: tokens.text,
                                ),
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                            SizedBox(width: context.space(2)),
                            Text(
                              '${item.totalCount}×',
                              style: context.text.labelSmall?.copyWith(
                                color: tokens.text,
                                fontWeight: FontWeight.bold,
                                fontFamily: tokens.fontMono,
                              ),
                            ),
                          ],
                        ),
                        Padding(
                          padding: EdgeInsets.only(left: context.space(6), top: 2),
                          child: Text(
                            '${tr.metricasBloqueadasCount(item.blockedCount.toInt())} · ${tr.metricasDesistenciasCount(item.gaveUpCount.toInt())} · ${tr.metricasAbertasCount(item.openedCount.toInt())}',
                            style: context.text.labelSmall?.copyWith(
                              color: tokens.mutedText,
                              fontFamily: tokens.fontMono,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
              ],
            ],
          ],
        ),
      ),
    );
  }
}

class _AttemptStatChip extends StatelessWidget {
  final String label;
  final String value;
  final Color color;

  const _AttemptStatChip({
    required this.label,
    required this.value,
    required this.color,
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
        color: color.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(tokens.radiusSm),
        border: Border.all(color: color.withValues(alpha: 0.35)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            value,
            style: context.text.titleMedium?.copyWith(
              fontWeight: FontWeight.bold,
              color: color,
              fontFamily: tokens.fontMono,
            ),
          ),
          Text(
            label,
            style: context.text.labelSmall?.copyWith(color: tokens.mutedText),
          ),
        ],
      ),
    );
  }
}

class _MetricCard extends StatelessWidget {
  final String title;
  final String value;
  final String subtitle;
  final Object icon;
  final Color color;

  const _MetricCard({
    required this.title,
    required this.value,
    required this.subtitle,
    required this.icon,
    required this.color,
  });

  @override
  Widget build(BuildContext context) {
    final tokens = context.tokens;

    return ChronosCard(
      child: Padding(
        padding: EdgeInsets.symmetric(
          horizontal: context.space(3),
          vertical: context.space(3),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: [
                Flexible(
                  child: Text(
                    title,
                    style: context.text.labelMedium?.copyWith(
                      fontWeight: FontWeight.bold,
                      color: tokens.mutedText,
                    ),
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                Container(
                  padding: EdgeInsets.all(context.space(1)),
                  decoration: BoxDecoration(
                    color: color.withValues(alpha: 0.15),
                    borderRadius: BorderRadius.circular(tokens.radiusSm),
                  ),
                  child: PhosphorIcon(icon, size: 16, color: color),
                ),
              ],
            ),
            SizedBox(height: context.space(2)),
            FittedBox(
              fit: BoxFit.scaleDown,
              alignment: Alignment.centerLeft,
              child: Text(
                value,
                style: context.text.headlineSmall?.copyWith(
                  fontWeight: FontWeight.w900,
                  color: color,
                  fontFamily: tokens.fontMono,
                  letterSpacing: 0.5,
                ),
              ),
            ),
            SizedBox(height: context.space(1)),
            Text(
              subtitle,
              style: context.text.labelSmall?.copyWith(
                color: tokens.mutedText,
              ),
              overflow: TextOverflow.ellipsis,
            ),
          ],
        ),
      ),
    );
  }
}
