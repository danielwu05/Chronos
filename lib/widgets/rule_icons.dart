import 'package:flutter/material.dart';
import 'package:phosphoricons_flutter/phosphoricons_flutter.dart';

import '../theme/chronos_icons.dart';
import '../theme/theme_context.dart';

class RuleIconChoice {
  final String name;
  final String label;
  final String category;
  final IconData icon;

  const RuleIconChoice({
    required this.name,
    required this.label,
    required this.category,
    required this.icon,
  });

  Object iconForStyle([PhosphorIconsStyle style = PhosphorIconsStyle.regular]) =>
      styledPhosphorIcon(icon, style);

  Object Function(PhosphorIconsStyle style) get iconBuilder => iconForStyle;
}

/// Catalog of ~48 Phosphor icon choices for block rules and focus groups.
final List<RuleIconChoice> kRuleIconChoices = [
  // Jogos & Entretenimento
  RuleIconChoice(
    name: 'gameController',
    label: 'Jogos / Console',
    category: 'Jogos',
    icon: PhosphorIcons.gameController,
  ),
  RuleIconChoice(
    name: 'alien',
    label: 'Fliperama / Sci-Fi',
    category: 'Jogos',
    icon: PhosphorIcons.alien,
  ),
  RuleIconChoice(
    name: 'diceSix',
    label: 'Cassino / Sorte',
    category: 'Jogos',
    icon: PhosphorIcons.diceSix,
  ),
  RuleIconChoice(
    name: 'robot',
    label: 'Robôs / IA',
    category: 'Jogos',
    icon: PhosphorIcons.robot,
  ),
  RuleIconChoice(
    name: 'puzzlePiece',
    label: 'Puzzle / Passatempo',
    category: 'Jogos',
    icon: PhosphorIcons.puzzlePiece,
  ),

  // Vídeo & Streaming
  RuleIconChoice(
    name: 'filmStrip',
    label: 'Cinema / Filmes',
    category: 'Vídeo',
    icon: PhosphorIcons.filmStrip,
  ),
  RuleIconChoice(
    name: 'television',
    label: 'TV / Séries',
    category: 'Vídeo',
    icon: PhosphorIcons.television,
  ),
  RuleIconChoice(
    name: 'playCircle',
    label: 'Vídeo / Player',
    category: 'Vídeo',
    icon: PhosphorIcons.playCircle,
  ),
  RuleIconChoice(
    name: 'monitorPlay',
    label: 'Streaming ao vivo',
    category: 'Vídeo',
    icon: PhosphorIcons.monitorPlay,
  ),
  RuleIconChoice(
    name: 'youtubeLogo',
    label: 'YouTube',
    category: 'Vídeo',
    icon: PhosphorIcons.youtubeLogo,
  ),

  // Redes Sociais & Web
  RuleIconChoice(
    name: 'globe',
    label: 'Web / Navegador',
    category: 'Social',
    icon: PhosphorIcons.globe,
  ),
  RuleIconChoice(
    name: 'shareNetwork',
    label: 'Redes Sociais',
    category: 'Social',
    icon: PhosphorIcons.shareNetwork,
  ),
  RuleIconChoice(
    name: 'camera',
    label: 'Fotos / Instagram',
    category: 'Social',
    icon: PhosphorIcons.camera,
  ),
  RuleIconChoice(
    name: 'thumbsUp',
    label: 'Curtidas / Reações',
    category: 'Social',
    icon: PhosphorIcons.thumbsUp,
  ),
  RuleIconChoice(
    name: 'hash',
    label: 'Hashtag / Tendências',
    category: 'Social',
    icon: PhosphorIcons.hash,
  ),
  RuleIconChoice(
    name: 'at',
    label: 'Mencione / Usuários',
    category: 'Social',
    icon: PhosphorIcons.at,
  ),

  // Chat & Comunicação
  RuleIconChoice(
    name: 'chatCenteredText',
    label: 'Chat / Mensagens',
    category: 'Mensagens',
    icon: PhosphorIcons.chatCenteredText,
  ),
  RuleIconChoice(
    name: 'chatsTeardrop',
    label: 'Fóruns / Conversas',
    category: 'Mensagens',
    icon: PhosphorIcons.chatsTeardrop,
  ),
  RuleIconChoice(
    name: 'envelope',
    label: 'E-mail / Notificações',
    category: 'Mensagens',
    icon: PhosphorIcons.envelope,
  ),
  RuleIconChoice(
    name: 'phone',
    label: 'Chamadas / Voz',
    category: 'Mensagens',
    icon: PhosphorIcons.phone,
  ),

  // Estudo & Pesquisa
  RuleIconChoice(
    name: 'graduationCap',
    label: 'Aulas / Faculdade',
    category: 'Estudo',
    icon: PhosphorIcons.graduationCap,
  ),
  RuleIconChoice(
    name: 'bookOpen',
    label: 'Leitura / Livros',
    category: 'Estudo',
    icon: PhosphorIcons.bookOpen,
  ),
  RuleIconChoice(
    name: 'books',
    label: 'Biblioteca',
    category: 'Estudo',
    icon: PhosphorIcons.books,
  ),
  RuleIconChoice(
    name: 'brain',
    label: 'Pesquisa / Mente',
    category: 'Estudo',
    icon: PhosphorIcons.brain,
  ),
  RuleIconChoice(
    name: 'calculator',
    label: 'Cálculo / Exatas',
    category: 'Estudo',
    icon: PhosphorIcons.calculator,
  ),

  // Trabalho & Produtividade
  RuleIconChoice(
    name: 'briefcase',
    label: 'Trabalho / Negócios',
    category: 'Trabalho',
    icon: PhosphorIcons.briefcase,
  ),
  RuleIconChoice(
    name: 'desktop',
    label: 'Computador / Monitor',
    category: 'Trabalho',
    icon: PhosphorIcons.desktop,
  ),
  RuleIconChoice(
    name: 'laptop',
    label: 'Notebook',
    category: 'Trabalho',
    icon: PhosphorIcons.laptop,
  ),
  RuleIconChoice(
    name: 'terminalWindow',
    label: 'Terminal / CLI',
    category: 'Trabalho',
    icon: PhosphorIcons.terminalWindow,
  ),
  RuleIconChoice(
    name: 'code',
    label: 'Programação / Código',
    category: 'Trabalho',
    icon: PhosphorIcons.code,
  ),
  RuleIconChoice(
    name: 'wrench',
    label: 'Ferramentas / Suporte',
    category: 'Trabalho',
    icon: PhosphorIcons.wrench,
  ),
  RuleIconChoice(
    name: 'notepad',
    label: 'Notas / Redação',
    category: 'Trabalho',
    icon: PhosphorIcons.notepad,
  ),

  // Música & Áudio
  RuleIconChoice(
    name: 'musicNotes',
    label: 'Música',
    category: 'Áudio',
    icon: PhosphorIcons.musicNotes,
  ),
  RuleIconChoice(
    name: 'headphones',
    label: 'Fones / Áudio',
    category: 'Áudio',
    icon: PhosphorIcons.headphones,
  ),
  RuleIconChoice(
    name: 'radio',
    label: 'Rádio / Notícias',
    category: 'Áudio',
    icon: PhosphorIcons.radio,
  ),
  RuleIconChoice(
    name: 'broadcast',
    label: 'Podcasts',
    category: 'Áudio',
    icon: PhosphorIcons.broadcast,
  ),
  RuleIconChoice(
    name: 'waveform',
    label: 'Voz / Som',
    category: 'Áudio',
    icon: PhosphorIcons.waveform,
  ),

  // Compras & Finanças
  RuleIconChoice(
    name: 'shoppingCart',
    label: 'Carrinho / E-commerce',
    category: 'Compras',
    icon: PhosphorIcons.shoppingCart,
  ),
  RuleIconChoice(
    name: 'shoppingBag',
    label: 'Sacola / Varejo',
    category: 'Compras',
    icon: PhosphorIcons.shoppingBag,
  ),
  RuleIconChoice(
    name: 'storefront',
    label: 'Lojas / Vitrine',
    category: 'Compras',
    icon: PhosphorIcons.storefront,
  ),
  RuleIconChoice(
    name: 'creditCard',
    label: 'Cartão / Finanças',
    category: 'Compras',
    icon: PhosphorIcons.creditCard,
  ),

  // Notícias, Foco & Bem-Estar
  RuleIconChoice(
    name: 'newspaper',
    label: 'Notícias / Imprensa',
    category: 'Vida',
    icon: PhosphorIcons.newspaper,
  ),
  RuleIconChoice(
    name: 'article',
    label: 'Artigos / Textos',
    category: 'Vida',
    icon: PhosphorIcons.article,
  ),
  RuleIconChoice(
    name: 'timer',
    label: 'Cronômetro / Pomodoro',
    category: 'Vida',
    icon: PhosphorIcons.timer,
  ),
  RuleIconChoice(
    name: 'alarm',
    label: 'Alarme / Despertador',
    category: 'Vida',
    icon: PhosphorIcons.alarm,
  ),
  RuleIconChoice(
    name: 'palette',
    label: 'Arte / Design',
    category: 'Vida',
    icon: PhosphorIcons.palette,
  ),
  RuleIconChoice(
    name: 'barbell',
    label: 'Exercícios / Treino',
    category: 'Vida',
    icon: PhosphorIcons.barbell,
  ),
  RuleIconChoice(
    name: 'coffee',
    label: 'Café / Pausa',
    category: 'Vida',
    icon: PhosphorIcons.coffee,
  ),
  RuleIconChoice(
    name: 'forkKnife',
    label: 'Comida / Restaurantes',
    category: 'Vida',
    icon: PhosphorIcons.forkKnife,
  ),
  RuleIconChoice(
    name: 'airplane',
    label: 'Viagens / Voos',
    category: 'Vida',
    icon: PhosphorIcons.airplane,
  ),
  RuleIconChoice(
    name: 'compass',
    label: 'Exploração / Turismo',
    category: 'Vida',
    icon: PhosphorIcons.compass,
  ),
  RuleIconChoice(
    name: 'heart',
    label: 'Saúde / Bem-Estar',
    category: 'Vida',
    icon: PhosphorIcons.heart,
  ),
  RuleIconChoice(
    name: 'sparkle',
    label: 'Criatividade / Destaque',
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

/// Localized or descriptive label for a rule icon name.
String getRuleIconLabel(String? iconName) {
  if (iconName == null || iconName.trim().isEmpty) return 'Padrão';
  final clean = iconName.trim();
  final canonical = kLegacyRuleIconMap[clean] ?? clean;
  final choice = _choicesByName[canonical];
  return choice?.label ?? canonical;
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
