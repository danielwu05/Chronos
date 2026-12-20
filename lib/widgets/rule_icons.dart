import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../l10n/app_localizations.dart';
import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';

class RuleIconChoice {
  final String name;
  final String Function(AppLocalizations tr) labelBuilder;
  final String category;
  final IconData icon;

  const RuleIconChoice({
    required this.name,
    required this.labelBuilder,
    required this.category,
    required this.icon,
  });

  String localizedLabel(AppLocalizations tr) => labelBuilder(tr);

  Object iconForStyle([PhosphorIconsStyle style = PhosphorIconsStyle.regular]) =>
      styledPhosphorIcon(icon, style);

  Object Function(PhosphorIconsStyle style) get iconBuilder => iconForStyle;
}

/// Catalog of ~48 Phosphor icon choices for block rules and focus groups.
final List<RuleIconChoice> kRuleIconChoices = [
  // Jogos & Entretenimento
  RuleIconChoice(
    name: 'gameController',
    labelBuilder: (tr) => tr.iconeJogosConsole,
    category: 'Jogos',
    icon: PhosphorIcons.gameController,
  ),
  RuleIconChoice(
    name: 'alien',
    labelBuilder: (tr) => tr.iconeFliperamaSciFi,
    category: 'Jogos',
    icon: PhosphorIcons.alien,
  ),
  RuleIconChoice(
    name: 'diceSix',
    labelBuilder: (tr) => tr.iconeCassinoSorte,
    category: 'Jogos',
    icon: PhosphorIcons.diceSix,
  ),
  RuleIconChoice(
    name: 'robot',
    labelBuilder: (tr) => tr.iconeRobosIa,
    category: 'Jogos',
    icon: PhosphorIcons.robot,
  ),
  RuleIconChoice(
    name: 'puzzlePiece',
    labelBuilder: (tr) => tr.iconePuzzlePassatempo,
    category: 'Jogos',
    icon: PhosphorIcons.puzzlePiece,
  ),

  // Vídeo & Streaming
  RuleIconChoice(
    name: 'filmStrip',
    labelBuilder: (tr) => tr.iconeCinemaFilmes,
    category: 'Vídeo',
    icon: PhosphorIcons.filmStrip,
  ),
  RuleIconChoice(
    name: 'television',
    labelBuilder: (tr) => tr.iconeTvSeries,
    category: 'Vídeo',
    icon: PhosphorIcons.television,
  ),
  RuleIconChoice(
    name: 'playCircle',
    labelBuilder: (tr) => tr.iconeVideoPlayer,
    category: 'Vídeo',
    icon: PhosphorIcons.playCircle,
  ),
  RuleIconChoice(
    name: 'monitorPlay',
    labelBuilder: (tr) => tr.iconeStreamingAoVivo,
    category: 'Vídeo',
    icon: PhosphorIcons.monitorPlay,
  ),
  RuleIconChoice(
    name: 'youtubeLogo',
    labelBuilder: (tr) => tr.iconeYoutube,
    category: 'Vídeo',
    icon: PhosphorIcons.youtubeLogo,
  ),

  // Redes Sociais & Web
  RuleIconChoice(
    name: 'globe',
    labelBuilder: (tr) => tr.iconeWebNavegador,
    category: 'Social',
    icon: PhosphorIcons.globe,
  ),
  RuleIconChoice(
    name: 'shareNetwork',
    labelBuilder: (tr) => tr.iconeRedesSociais,
    category: 'Social',
    icon: PhosphorIcons.shareNetwork,
  ),
  RuleIconChoice(
    name: 'camera',
    labelBuilder: (tr) => tr.iconeFotosInstagram,
    category: 'Social',
    icon: PhosphorIcons.camera,
  ),
  RuleIconChoice(
    name: 'thumbsUp',
    labelBuilder: (tr) => tr.iconeCurtidasReacoes,
    category: 'Social',
    icon: PhosphorIcons.thumbsUp,
  ),
  RuleIconChoice(
    name: 'hash',
    labelBuilder: (tr) => tr.iconeHashtagTendencias,
    category: 'Social',
    icon: PhosphorIcons.hash,
  ),
  RuleIconChoice(
    name: 'at',
    labelBuilder: (tr) => tr.iconeMencioneUsuarios,
    category: 'Social',
    icon: PhosphorIcons.at,
  ),

  // Chat & Comunicação
  RuleIconChoice(
    name: 'chatCenteredText',
    labelBuilder: (tr) => tr.iconeChatMensagens,
    category: 'Mensagens',
    icon: PhosphorIcons.chatCenteredText,
  ),
  RuleIconChoice(
    name: 'chatsTeardrop',
    labelBuilder: (tr) => tr.iconeForunsConversas,
    category: 'Mensagens',
    icon: PhosphorIcons.chatsTeardrop,
  ),
  RuleIconChoice(
    name: 'envelope',
    labelBuilder: (tr) => tr.iconeEmailNotificacoes,
    category: 'Mensagens',
    icon: PhosphorIcons.envelope,
  ),
  RuleIconChoice(
    name: 'phone',
    labelBuilder: (tr) => tr.iconeChamadasVoz,
    category: 'Mensagens',
    icon: PhosphorIcons.phone,
  ),

  // Estudo & Pesquisa
  RuleIconChoice(
    name: 'graduationCap',
    labelBuilder: (tr) => tr.iconeAulasFaculdade,
    category: 'Estudo',
    icon: PhosphorIcons.graduationCap,
  ),
  RuleIconChoice(
    name: 'bookOpen',
    labelBuilder: (tr) => tr.iconeLeituraLivros,
    category: 'Estudo',
    icon: PhosphorIcons.bookOpen,
  ),
  RuleIconChoice(
    name: 'books',
    labelBuilder: (tr) => tr.iconeBiblioteca,
    category: 'Estudo',
    icon: PhosphorIcons.books,
  ),
  RuleIconChoice(
    name: 'brain',
    labelBuilder: (tr) => tr.iconePesquisaMente,
    category: 'Estudo',
    icon: PhosphorIcons.brain,
  ),
  RuleIconChoice(
    name: 'calculator',
    labelBuilder: (tr) => tr.iconeCalculoExatas,
    category: 'Estudo',
    icon: PhosphorIcons.calculator,
  ),

  // Trabalho & Produtividade
  RuleIconChoice(
    name: 'briefcase',
    labelBuilder: (tr) => tr.iconeTrabalhoNegocios,
    category: 'Trabalho',
    icon: PhosphorIcons.briefcase,
  ),
  RuleIconChoice(
    name: 'desktop',
    labelBuilder: (tr) => tr.iconeComputadorMonitor,
    category: 'Trabalho',
    icon: PhosphorIcons.desktop,
  ),
  RuleIconChoice(
    name: 'laptop',
    labelBuilder: (tr) => tr.iconeNotebook,
    category: 'Trabalho',
    icon: PhosphorIcons.laptop,
  ),
  RuleIconChoice(
    name: 'terminalWindow',
    labelBuilder: (tr) => tr.iconeTerminalCli,
    category: 'Trabalho',
    icon: PhosphorIcons.terminalWindow,
  ),
  RuleIconChoice(
    name: 'code',
    labelBuilder: (tr) => tr.iconeProgramacaoCodigo,
    category: 'Trabalho',
    icon: PhosphorIcons.code,
  ),
  RuleIconChoice(
    name: 'wrench',
    labelBuilder: (tr) => tr.iconeFerramentasSuporte,
    category: 'Trabalho',
    icon: PhosphorIcons.wrench,
  ),
  RuleIconChoice(
    name: 'notepad',
    labelBuilder: (tr) => tr.iconeNotasRedacao,
    category: 'Trabalho',
    icon: PhosphorIcons.notepad,
  ),

  // Música & Áudio
  RuleIconChoice(
    name: 'musicNotes',
    labelBuilder: (tr) => tr.iconeMusica,
    category: 'Áudio',
    icon: PhosphorIcons.musicNotes,
  ),
  RuleIconChoice(
    name: 'headphones',
    labelBuilder: (tr) => tr.iconeFonesAudio,
    category: 'Áudio',
    icon: PhosphorIcons.headphones,
  ),
  RuleIconChoice(
    name: 'radio',
    labelBuilder: (tr) => tr.iconeRadioNoticias,
    category: 'Áudio',
    icon: PhosphorIcons.radio,
  ),
  RuleIconChoice(
    name: 'broadcast',
    labelBuilder: (tr) => tr.iconePodcasts,
    category: 'Áudio',
    icon: PhosphorIcons.broadcast,
  ),
  RuleIconChoice(
    name: 'waveform',
    labelBuilder: (tr) => tr.iconeVozSom,
    category: 'Áudio',
    icon: PhosphorIcons.waveform,
  ),

  // Compras & Finanças
  RuleIconChoice(
    name: 'shoppingCart',
    labelBuilder: (tr) => tr.iconeCarrinhoEcommerce,
    category: 'Compras',
    icon: PhosphorIcons.shoppingCart,
  ),
  RuleIconChoice(
    name: 'shoppingBag',
    labelBuilder: (tr) => tr.iconeSacolaVarejo,
    category: 'Compras',
    icon: PhosphorIcons.shoppingBag,
  ),
  RuleIconChoice(
    name: 'storefront',
    labelBuilder: (tr) => tr.iconeLojasVitrine,
    category: 'Compras',
    icon: PhosphorIcons.storefront,
  ),
  RuleIconChoice(
    name: 'creditCard',
    labelBuilder: (tr) => tr.iconeCartaoFinancas,
    category: 'Compras',
    icon: PhosphorIcons.creditCard,
  ),

  // Notícias, Foco & Bem-Estar
  RuleIconChoice(
    name: 'newspaper',
    labelBuilder: (tr) => tr.iconeNoticiasImprensa,
    category: 'Vida',
    icon: PhosphorIcons.newspaper,
  ),
  RuleIconChoice(
    name: 'article',
    labelBuilder: (tr) => tr.iconeArtigosTextos,
    category: 'Vida',
    icon: PhosphorIcons.article,
  ),
  RuleIconChoice(
    name: 'timer',
    labelBuilder: (tr) => tr.iconeCronometroPomodoro,
    category: 'Vida',
    icon: PhosphorIcons.timer,
  ),
  RuleIconChoice(
    name: 'alarm',
    labelBuilder: (tr) => tr.iconeAlarmeDespertador,
    category: 'Vida',
    icon: PhosphorIcons.alarm,
  ),
  RuleIconChoice(
    name: 'palette',
    labelBuilder: (tr) => tr.iconeArteDesign,
    category: 'Vida',
    icon: PhosphorIcons.palette,
  ),
  RuleIconChoice(
    name: 'barbell',
    labelBuilder: (tr) => tr.iconeExerciciosTreino,
    category: 'Vida',
    icon: PhosphorIcons.barbell,
  ),
  RuleIconChoice(
    name: 'coffee',
    labelBuilder: (tr) => tr.iconeCafePausa,
    category: 'Vida',
    icon: PhosphorIcons.coffee,
  ),
  RuleIconChoice(
    name: 'forkKnife',
    labelBuilder: (tr) => tr.iconeComidaRestaurantes,
    category: 'Vida',
    icon: PhosphorIcons.forkKnife,
  ),
  RuleIconChoice(
    name: 'airplane',
    labelBuilder: (tr) => tr.iconeViagensVoos,
    category: 'Vida',
    icon: PhosphorIcons.airplane,
  ),
  RuleIconChoice(
    name: 'compass',
    labelBuilder: (tr) => tr.iconeExploracaoTurismo,
    category: 'Vida',
    icon: PhosphorIcons.compass,
  ),
  RuleIconChoice(
    name: 'heart',
    labelBuilder: (tr) => tr.iconeSaudeBemEstar,
    category: 'Vida',
    icon: PhosphorIcons.heart,
  ),
  RuleIconChoice(
    name: 'sparkle',
    labelBuilder: (tr) => tr.iconeCriatividadeDestaque,
    category: 'Vida',
    icon: PhosphorIcons.sparkle,
  ),
];

/// Map of legacy Material icon names to new Phosphor icon names.
/// Ensures previously saved rules continue to display seamlessly.
const Map<String, String> kLegacyRuleIconMap = {
  // Jogos
  'sports_esports': 'gameController',
  'videogame_asset': 'gameController',
  'casino': 'diceSix',
  'smart_toy': 'robot',
  'extension': 'puzzlePiece',

  // Vídeo
  'movie': 'filmStrip',
  'live_tv': 'television',
  'play_circle': 'playCircle',
  'smart_display': 'monitorPlay',
  'ondemand_video': 'monitorPlay',
  'subscriptions': 'youtubeLogo',

  // Redes Sociais
  'public': 'globe',
  'share': 'shareNetwork',
  'camera_alt': 'camera',
  'thumb_up': 'thumbsUp',
  'tag': 'hash',
  'alternate_email': 'at',

  // Chat
  'chat': 'chatCenteredText',
  'forum': 'chatsTeardrop',
  'message': 'chatCenteredText',
  'mail': 'envelope',
  'call': 'phone',

  // Estudo
  'school': 'graduationCap',
  'menu_book': 'bookOpen',
  'auto_stories': 'books',
  'psychology': 'brain',
  'calculate': 'calculator',

  // Trabalho
  'work': 'briefcase',
  'computer': 'desktop',
  'laptop': 'laptop',
  'terminal': 'terminalWindow',
  'code': 'code',
  'build': 'wrench',
  'edit_note': 'notepad',

  // Música
  'music_note': 'musicNotes',
  'headphones': 'headphones',
  'radio': 'radio',
  'podcasts': 'broadcast',
  'graphic_eq': 'waveform',

  // Compras
  'shopping_cart': 'shoppingCart',
  'shopping_bag': 'shoppingBag',
  'storefront': 'storefront',
  'credit_card': 'creditCard',

  // Vida & Foco
  'newspaper': 'newspaper',
  'article': 'article',
  'timer': 'timer',
  'alarm': 'alarm',
  'palette': 'palette',
  'fitness_center': 'barbell',
  'coffee': 'coffee',
  'restaurant': 'forkKnife',
  'flight': 'airplane',
  'explore': 'compass',
  'favorite': 'heart',
  'auto_awesome': 'sparkle',

  // Status & Fallbacks
  'gpp_bad': 'prohibit',
  'block': 'prohibit',
  'search': 'globe',
  'folder_special': 'stack',
};

final Map<String, RuleIconChoice> _choicesByName = {
  for (final choice in kRuleIconChoices) choice.name: choice,
};

/// Resolves an icon name to its Phosphor icon data (IconData or PhosphorDuotoneIconData),
/// mapping legacy names if needed.
Object? getRuleIconData(
  String? name, [
  PhosphorIconsStyle style = PhosphorIconsStyle.regular,
]) {
  if (name == null || name.trim().isEmpty) return null;
  final clean = name.trim();
  final canonical = kLegacyRuleIconMap[clean] ?? clean;
  if (canonical == 'prohibit') {
    return styledPhosphorIcon(PhosphorIcons.prohibit, style);
  }
  final choice = _choicesByName[canonical];
  if (choice != null) {
    return choice.iconForStyle(style);
  }
  return null;
}

/// Resolves rule icon name with fallback based on target type and block state.
Object resolveRuleIcon(
  String? iconName, {
  String targetType = 'APP',
  bool isBlocked = false,
  PhosphorIconsStyle style = PhosphorIconsStyle.regular,
}) {
  if (isBlocked) {
    return styledPhosphorIcon(PhosphorIcons.prohibit, style);
  }
  final custom = getRuleIconData(iconName, style);
  if (custom != null) {
    return custom;
  }
  switch (targetType.toUpperCase()) {
    case 'SITE':
    case 'SITE_GROUP':
      return styledPhosphorIcon(PhosphorIcons.globe, style);
    case 'KEYWORD':
      return styledPhosphorIcon(PhosphorIcons.magnifyingGlass, style);
    case 'GROUP':
      return styledPhosphorIcon(PhosphorIcons.stack, style);
    case 'APP':
    default:
      return styledPhosphorIcon(PhosphorIcons.gameController, style);
  }
}

/// Localized display name for a rule icon category key.
String getRuleIconCategoryLabel(String category, AppLocalizations tr) =>
    switch (category) {
      'Todas' => tr.todas,
      'Jogos' => tr.jogos,
      'Vídeo' => tr.categoriaIconeVideo,
      'Social' => tr.categoriaIconeSocial,
      'Mensagens' => tr.categoriaIconeMensagens,
      'Estudo' => tr.categoriaIconeEstudo,
      'Trabalho' => tr.categoriaIconeTrabalho,
      'Áudio' => tr.categoriaIconeAudio,
      'Compras' => tr.categoriaIconeCompras,
      'Vida' => tr.categoriaIconeVida,
      _ => category,
    };

/// Localized or descriptive label for a rule icon name.
String getRuleIconLabel(String? iconName, AppLocalizations tr) {
  if (iconName == null || iconName.trim().isEmpty) return tr.padrao;
  final clean = iconName.trim();
  final canonical = kLegacyRuleIconMap[clean] ?? clean;
  final choice = _choicesByName[canonical];
  return choice?.localizedLabel(tr) ?? canonical;
}

/// Widget that renders a rule's icon adaptively in the active theme's weight.
class RuleIconWidget extends StatelessWidget {
  final String? iconName;
  final String targetType;
  final bool isBlocked;
  final double? size;
  final Color? color;
  final PhosphorIconsStyle? style;

  const RuleIconWidget({
    super.key,
    required this.iconName,
    this.targetType = 'APP',
    this.isBlocked = false,
    this.size,
    this.color,
    this.style,
  });

  @override
  Widget build(BuildContext context) {
    final effectiveStyle = style ?? context.tokens.iconWeight;
    final iconData = resolveRuleIcon(
      iconName,
      targetType: targetType,
      isBlocked: isBlocked,
      style: effectiveStyle,
    );
    return PhosphorIcon(
      iconData,
      size: size,
      color: color,
    );
  }
}
