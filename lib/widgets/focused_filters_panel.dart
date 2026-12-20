import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/theme/theme_context.dart';
import 'package:flutter/material.dart';

/// FB-4: pílula flutuante (arrastável) dentro do Navegador focado que expande um painel com os
/// filtros de conteúdo de todos os serviços. Grava pela mesma função do app (`set_focus_filters`),
/// então a regra do Anti-Burla ("só endurecer") é a do núcleo: se ele recusar, o valor não muda e
/// a mensagem aparece no painel. Deve ficar dentro de um `Stack`.
class FocusedFiltersPanel extends StatefulWidget {
  final Future<FocusFiltersDto> Function() loadFilters;
  final Future<ActionFeedback> Function(FocusFiltersDto next) saveFilters;
  final VoidCallback? onSaved;

  const FocusedFiltersPanel({
    super.key,
    required this.loadFilters,
    required this.saveFilters,
    this.onSaved,
  });

  @override
  State<FocusedFiltersPanel> createState() => _FocusedFiltersPanelState();
}

class _FilterItem {
  final String field;
  final String label;
  const _FilterItem(this.field, this.label);
}

class _FilterGroup {
  final String id;
  final String title;
  final List<_FilterItem> items;
  const _FilterGroup(this.id, this.title, this.items);
}

const double _pillSize = 52;
const double _margin = 8;

bool _valueOf(FocusFiltersDto f, String field) {
  switch (field) {
    case 'ytBlockShorts':
      return f.ytBlockShorts;
    case 'ytBlockPlayables':
      return f.ytBlockPlayables;
    case 'ytEducationalMode':
      return f.ytEducationalMode;
    case 'ytBlockSidebar':
      return f.ytBlockSidebar;
    case 'ytBlockComments':
      return f.ytBlockComments;
    case 'ytShowOnlyEnabled':
      return f.ytShowOnlyEnabled;
    case 'igBlockReels':
      return f.igBlockReels;
    case 'igBlockFeed':
      return f.igBlockFeed;
    case 'igBlockComments':
      return f.igBlockComments;
    case 'ttBlockFeed':
      return f.ttBlockFeed;
    case 'rdBlockFeed':
      return f.rdBlockFeed;
    case 'rdBlockComments':
      return f.rdBlockComments;
    case 'rdBlockNsfw':
      return f.rdBlockNsfw;
    case 'twBlockFeed':
      return f.twBlockFeed;
    case 'twBlockTrends':
      return f.twBlockTrends;
    case 'twBlockSensitive':
      return f.twBlockSensitive;
    case 'liBlockFeed':
      return f.liBlockFeed;
  }
  return false;
}

/// Copia `f` trocando só o campo `field`.
FocusFiltersDto focusFiltersWithField(FocusFiltersDto f, String field, bool v) {
  bool pick(String name, bool current) => name == field ? v : current;
  return FocusFiltersDto(
    blockShorts: f.blockShorts,
    grayscaleMode: f.grayscaleMode,
    educationalOnly: f.educationalOnly,
    blockFeed: f.blockFeed,
    blockComments: f.blockComments,
    blockNotifications: f.blockNotifications,
    ytBlockShorts: pick('ytBlockShorts', f.ytBlockShorts),
    ytBlockPlayables: pick('ytBlockPlayables', f.ytBlockPlayables),
    ytEducationalMode: pick('ytEducationalMode', f.ytEducationalMode),
    ytBlockSidebar: pick('ytBlockSidebar', f.ytBlockSidebar),
    ytBlockComments: pick('ytBlockComments', f.ytBlockComments),
    ytShowOnlyEnabled: pick('ytShowOnlyEnabled', f.ytShowOnlyEnabled),
    ytShowOnlyTypes: f.ytShowOnlyTypes,
    igBlockReels: pick('igBlockReels', f.igBlockReels),
    igBlockFeed: pick('igBlockFeed', f.igBlockFeed),
    igBlockComments: pick('igBlockComments', f.igBlockComments),
    ttBlockFeed: pick('ttBlockFeed', f.ttBlockFeed),
    rdBlockFeed: pick('rdBlockFeed', f.rdBlockFeed),
    rdBlockComments: pick('rdBlockComments', f.rdBlockComments),
    rdBlockNsfw: pick('rdBlockNsfw', f.rdBlockNsfw),
    twBlockFeed: pick('twBlockFeed', f.twBlockFeed),
    twBlockTrends: pick('twBlockTrends', f.twBlockTrends),
    twBlockSensitive: pick('twBlockSensitive', f.twBlockSensitive),
    liBlockFeed: pick('liBlockFeed', f.liBlockFeed),
    globalGrayscale: f.globalGrayscale,
    globalBlockNotifications: f.globalBlockNotifications,
    hudAlpha: f.hudAlpha,
    hudHideToEye: f.hudHideToEye,
    hudScale: f.hudScale,
    launcherFilterEnabled: f.launcherFilterEnabled,
    launcherBlockedTags: f.launcherBlockedTags,
    launcherBlockedNames: f.launcherBlockedNames,
  );
}

List<_FilterGroup> _groups(AppLocalizations tr) => [
  _FilterGroup('youtube', tr.youtubeFocus, [
    _FilterItem('ytBlockShorts', tr.bloquearYoutubeShorts),
    _FilterItem('ytBlockPlayables', tr.bloquearYoutubePlayables),
    _FilterItem('ytEducationalMode', tr.ocultarFeedDaHome),
    _FilterItem('ytBlockSidebar', tr.ocultarVideosRelacionadosBarraLateral),
    _FilterItem('ytBlockComments', tr.ocultarComentariosDoYoutube),
    _FilterItem('ytShowOnlyEnabled', tr.mostrarApenasVideosDestesTipos),
  ]),
  _FilterGroup('instagram', tr.instagramFocus, [
    _FilterItem('igBlockReels', tr.bloquearInstagramReels),
    _FilterItem('igBlockFeed', tr.ocultarFeedPrincipalExplore),
    _FilterItem('igBlockComments', tr.ocultarComentariosDoInstagram),
  ]),
  _FilterGroup('tiktok', tr.tiktokFocus, [
    _FilterItem('ttBlockFeed', tr.bloquearFeedDeVideosRecomendados),
  ]),
  _FilterGroup('reddit', tr.redditFocus, [
    _FilterItem('rdBlockFeed', tr.bloquearFeedPrincipalPopular),
    _FilterItem('rdBlockComments', tr.ocultarSecoesDeComentarios),
    _FilterItem('rdBlockNsfw', tr.bloquearConteudo18Nsfw),
  ]),
  _FilterGroup('x', tr.xTwitterFocus, [
    _FilterItem('twBlockFeed', tr.bloquearTimelineFeedPrincipal),
    _FilterItem('twBlockTrends', tr.ocultarAssuntosDoMomentoTrending),
    _FilterItem('twBlockSensitive', tr.bloquearConteudo18Sensivel),
  ]),
  _FilterGroup('linkedin', tr.linkedinFocus, [
    _FilterItem('liBlockFeed', tr.bloquearFeedDeNoticiasDoLinkedin),
  ]),
];

class _FocusedFiltersPanelState extends State<FocusedFiltersPanel> {
  FocusFiltersDto? _filters;
  bool _expanded = false;
  bool _busy = false;
  String? _error;
  Offset? _pos;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  Future<void> _reload() async {
    try {
      final f = await widget.loadFilters();
      if (mounted) setState(() => _filters = f);
    } catch (_) {}
  }

  Future<void> _toggle(String field, bool v) async {
    final current = _filters;
    if (current == null || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final next = focusFiltersWithField(current, field, v);
    ActionFeedback res;
    try {
      res = await widget.saveFilters(next);
    } catch (e) {
      res = ActionFeedback(success: false, message: '$e');
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (res.success) {
        _filters = next;
      } else {
        _error = res.message;
      }
    });
    if (res.success) widget.onSaved?.call();
  }

  Offset _clamp(Offset p, Size area) => Offset(
    p.dx.clamp(
      _margin,
      (area.width - _pillSize - _margin).clamp(_margin, double.infinity),
    ),
    p.dy.clamp(
      _margin,
      (area.height - _pillSize - _margin).clamp(_margin, double.infinity),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final tr = AppLocalizations.of(context);
    final scheme = Theme.of(context).colorScheme;
    return Positioned.fill(
      child: LayoutBuilder(
        builder: (context, constraints) {
          final area = constraints.biggest;
          final pos = _clamp(
            _pos ??
                Offset(
                  area.width - _pillSize - 12,
                  area.height - _pillSize - 96,
                ),
            area,
          );
          return Stack(
            children: [
              if (_expanded)
                Positioned.fill(
                  child: GestureDetector(
                    key: const ValueKey('focused_filters_barrier'),
                    behavior: HitTestBehavior.opaque,
                    onTap: () => setState(() => _expanded = false),
                    child: ColoredBox(color: context.tokens.background.withValues(alpha: 0.4)),
                  ),
                ),
              if (_expanded)
                Positioned.fill(
                  child: Padding(
                    padding: const EdgeInsets.all(_margin),
                    child: Center(
                      child: ConstrainedBox(
                        constraints: BoxConstraints(
                          maxWidth: (area.width - 2 * _margin).clamp(0, 380),
                          maxHeight: area.height - 2 * _margin,
                        ),
                        child: _buildPanel(context, tr, scheme),
                      ),
                    ),
                  ),
                )
              else
                Positioned(
                  left: pos.dx,
                  top: pos.dy,
                  child: GestureDetector(
                    key: const ValueKey('focused_filters_pill'),
                    onTap: () {
                      setState(() => _expanded = true);
                      _reload();
                    },
                    onPanUpdate: (d) =>
                        setState(() => _pos = _clamp(pos + d.delta, area)),
                    onPanEnd: (_) => setState(() {
                      final p = _pos ?? pos;
                      final leftEdge = p.dx + _pillSize / 2 < area.width / 2;
                      _pos = _clamp(
                        Offset(leftEdge ? _margin : area.width, p.dy),
                        area,
                      );
                    }),
                    child: Semantics(
                      button: true,
                      label: tr.painelFiltrosAbrir,
                      child: Material(
                        color: scheme.surfaceContainerHighest.withValues(
                          alpha: 0.92,
                        ),
                        shape: const StadiumBorder(),
                        elevation: 4,
                        child: SizedBox(
                          width: _pillSize,
                          height: _pillSize,
                          child: Icon(
                            Icons.tune_rounded,
                            color: scheme.primary,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildPanel(
    BuildContext context,
    AppLocalizations tr,
    ColorScheme scheme,
  ) {
    final f = _filters;
    return Material(
      key: const ValueKey('focused_filters_panel'),
      color: scheme.surface,
      elevation: 8,
      borderRadius: BorderRadius.circular(context.tokens.radiusLg),
      clipBehavior: Clip.antiAlias,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 12, 8, 4),
            child: Row(
              children: [
                Icon(Icons.tune_rounded, color: scheme.primary, size: 20),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    tr.painelFiltrosTitulo,
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                ),
                IconButton(
                  icon: const Icon(Icons.close_rounded),
                  onPressed: () => setState(() => _expanded = false),
                ),
              ],
            ),
          ),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
              child: Text(
                _error!,
                key: const ValueKey('focused_filters_error'),
                style: TextStyle(color: scheme.error),
              ),
            ),
          Flexible(
            child: f == null
                ? const Padding(
                    padding: EdgeInsets.all(24),
                    child: CircularProgressIndicator(),
                  )
                : SingleChildScrollView(
                    padding: const EdgeInsets.only(bottom: 8),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final g in _groups(tr)) ...[
                          Padding(
                            key: ValueKey('ff_group_${g.id}'),
                            padding: const EdgeInsets.fromLTRB(16, 8, 16, 2),
                            child: Text(
                              g.title,
                              style: Theme.of(context).textTheme.labelLarge
                                  ?.copyWith(color: scheme.primary),
                            ),
                          ),
                          for (final it in g.items)
                            Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 16,
                              ),
                              child: Row(
                                children: [
                                  Expanded(
                                    child: Text(
                                      it.label,
                                      maxLines: 2,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                  Switch(
                                    key: ValueKey('ff_switch_${it.field}'),
                                    value: _valueOf(f, it.field),
                                    onChanged: _busy
                                        ? null
                                        : (v) => _toggle(it.field, v),
                                  ),
                                ],
                              ),
                            ),
                        ],
                      ],
                    ),
                  ),
          ),
        ],
      ),
    );
  }
}
