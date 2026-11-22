import 'dart:convert';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/api/youtube.dart';
import 'package:chronos_app/widgets/rules_view.dart';

const String kWhitelistMainGroupId = 'whitelist_main';
const String kWhitelistMainDisplayName = 'Lista Branca';

enum WhitelistItemType { app, site, keyword, ytType }

class WhitelistYtType {
  final String type;
  final String label;
  final int? cap;

  const WhitelistYtType({
    required this.type,
    required this.label,
    this.cap,
  });
}

class ParsedWhitelist {
  final List<RuleAppItem> apps;
  final List<String> sites;
  final List<String> keywords;
  final List<WhitelistYtType> ytTypes;

  const ParsedWhitelist({
    this.apps = const [],
    this.sites = const [],
    this.keywords = const [],
    this.ytTypes = const [],
  });

  int get totalCount => apps.length + sites.length + keywords.length + ytTypes.length;
  bool get isEmpty => totalCount == 0;
  bool get isNotEmpty => totalCount > 0;

  String toJsonString() {
    return jsonEncode({
      'apps': apps.map((a) => a.raw is Map ? a.raw : {'name': a.name, 'exec': a.raw.toString()}).toList(),
      'sites': sites,
      if (keywords.isNotEmpty) 'keywords': keywords,
      if (ytTypes.isNotEmpty)
        'yt_types': ytTypes.map((t) => {'type': t.type, if (t.cap != null) 'cap': t.cap}).toList(),
    });
  }
}

class WhitelistService {
  static String cleanAppName(dynamic item) {
    if (item == null) return '';
    if (item is Map) {
      final name = item['name']?.toString().trim() ?? '';
      if (name.isNotEmpty) return name;
      final exec = item['exec']?.toString().trim() ?? '';
      return cleanExecutableName(exec);
    }
    final str = item.toString().trim();
    if (str.startsWith('{') && str.endsWith('}')) {
      try {
        final map = jsonDecode(str);
        if (map is Map) {
          final name = map['name']?.toString().trim() ?? '';
          if (name.isNotEmpty) return name;
          final exec = map['exec']?.toString().trim() ?? '';
          return cleanExecutableName(exec);
        }
      } catch (_) {}
    }
    return cleanExecutableName(str);
  }

  static String cleanExecutableName(String raw) {
    var s = raw.replaceAll(r'\', '/');
    if (s.contains('/')) s = s.split('/').last;
    if (s.endsWith('.exe')) s = s.substring(0, s.length - 4);
    if (s.endsWith('.desktop')) s = s.substring(0, s.length - 8);
    return s.trim();
  }

  static String appIdentity(dynamic raw, String name) {
    if (raw is Map) {
      final exec = raw['exec']?.toString().trim() ?? '';
      if (exec.isNotEmpty) return exec.toLowerCase();
      final n = raw['name']?.toString().trim() ?? '';
      if (n.isNotEmpty) return n.toLowerCase();
    }
    final str = raw.toString().trim();
    if (str.isNotEmpty) return str.toLowerCase();
    return name.trim().toLowerCase();
  }

  static ParsedWhitelist parseGroup(WhitelistGroupDto group) {
    return parseItemsString(group.items);
  }

  static ParsedWhitelist parseItemsString(String rawItems) {
    final items = rawItems.trim();
    Map<String, String> ytLabels = const {};
    try {
      ytLabels = {for (final t in getYoutubeContentTypes()) t.id: t.label};
    } catch (_) {}

    if (items.startsWith('{')) {
      try {
        final decoded = jsonDecode(items);
        if (decoded is Map) {
          final rawApps = decoded['apps'] as List? ?? [];
          final apps = <RuleAppItem>[];
          final seenAppKeys = <String>{};
          for (final a in rawApps) {
            final clean = cleanAppName(a);
            final key = appIdentity(a, clean);
            if (clean.isNotEmpty && seenAppKeys.add(key)) {
              apps.add(RuleAppItem(a, clean));
            }
          }

          final rawSites = decoded['sites'] as List? ?? [];
          final sites = <String>[];
          final seenSites = <String>{};
          for (final s in rawSites) {
            final str = s.toString().trim();
            if (str.isNotEmpty && seenSites.add(str.toLowerCase())) {
              sites.add(str);
            }
          }

          final rawKw = decoded['keywords'] as List? ?? [];
          final keywords = <String>[];
          final seenKw = <String>{};
          for (final k in rawKw) {
            final str = k.toString().trim();
            if (str.isNotEmpty && seenKw.add(str.toLowerCase())) {
              keywords.add(str);
            }
          }

          final rawYt = decoded['yt_types'] as List? ?? [];
          final ytTypes = <WhitelistYtType>[];
          final seenYt = <String>{};
          for (final t in rawYt) {
            final typeStr = (t is Map ? t['type'] : t)?.toString().trim() ?? '';
            final capVal = t is Map && t['cap'] is num ? (t['cap'] as num).toInt() : null;
            if (typeStr.isNotEmpty && seenYt.add(typeStr.toLowerCase())) {
              ytTypes.add(WhitelistYtType(
                type: typeStr,
                label: ytLabels[typeStr] ?? typeStr,
                cap: capVal,
              ));
            }
          }

          return ParsedWhitelist(
            apps: apps,
            sites: sites,
            keywords: keywords,
            ytTypes: ytTypes,
          );
        }
      } catch (_) {}
    }

    final list = items.split(RegExp(r'[\n\r,]+')).map((s) => s.trim()).where((s) => s.isNotEmpty).toList();
    final apps = <RuleAppItem>[];
    final sites = <String>[];
    final seenAppKeys = <String>{};
    final seenSites = <String>{};

    for (final clean in list) {
      if (clean.contains('.') && !clean.endsWith('.exe')) {
        if (seenSites.add(clean.toLowerCase())) {
          sites.add(clean);
        }
      } else {
        final name = cleanAppName(clean);
        final key = appIdentity(clean, name);
        if (name.isNotEmpty && seenAppKeys.add(key)) {
          apps.add(RuleAppItem(clean, name));
        }
      }
    }

    return ParsedWhitelist(
      apps: apps,
      sites: sites,
    );
  }

  static ParsedWhitelist mergeParsedWhitelists(Iterable<ParsedWhitelist> list) {
    final apps = <RuleAppItem>[];
    final sites = <String>[];
    final keywords = <String>[];
    final ytTypes = <WhitelistYtType>[];

    final seenAppKeys = <String>{};
    final seenSites = <String>{};
    final seenKw = <String>{};
    final seenYt = <String>{};

    for (final p in list) {
      for (final a in p.apps) {
        final key = appIdentity(a.raw, a.name);
        if (seenAppKeys.add(key)) {
          apps.add(a);
        }
      }
      for (final s in p.sites) {
        if (seenSites.add(s.toLowerCase())) {
          sites.add(s);
        }
      }
      for (final k in p.keywords) {
        if (seenKw.add(k.toLowerCase())) {
          keywords.add(k);
        }
      }
      for (final y in p.ytTypes) {
        if (seenYt.add(y.type.toLowerCase())) {
          ytTypes.add(y);
        }
      }
    }

    return ParsedWhitelist(
      apps: apps,
      sites: sites,
      keywords: keywords,
      ytTypes: ytTypes,
    );
  }

  static ParsedWhitelist parseAllGroups(List<WhitelistGroupDto> groups) {
    return mergeParsedWhitelists(groups.map(parseGroup));
  }

  static Future<List<WhitelistGroupDto>> migrateIfNeeded(List<WhitelistGroupDto> groups) async {
    if (groups.isEmpty) {
      return const [];
    }

    final isAlreadyMigrated = groups.length == 1 && groups.first.groupId == kWhitelistMainGroupId;
    if (isAlreadyMigrated) {
      return groups;
    }

    final merged = parseAllGroups(groups);
    final mergedJson = merged.toJsonString();

    await saveWhitelistGroup(
      groupId: kWhitelistMainGroupId,
      displayName: kWhitelistMainDisplayName,
      items: mergedJson,
    );

    for (final g in List<WhitelistGroupDto>.of(groups)) {
      if (g.groupId != kWhitelistMainGroupId) {
        await deleteWhitelistGroup(groupId: g.groupId);
      }
    }

    return [
      WhitelistGroupDto(
        groupId: kWhitelistMainGroupId,
        displayName: kWhitelistMainDisplayName,
        items: mergedJson,
        createdAtUtc: groups.first.createdAtUtc,
      ),
    ];
  }

  static String removeItemFromJson(
    String rawJson, {
    required WhitelistItemType type,
    required dynamic identifier,
    String? displayName,
  }) {
    final parsed = parseItemsString(rawJson);
    final targetId = identifier?.toString().trim().toLowerCase() ?? '';
    final targetDisplay = displayName?.trim().toLowerCase() ?? '';

    final updatedApps = <RuleAppItem>[];
    if (type == WhitelistItemType.app) {
      for (final a in parsed.apps) {
        final key = appIdentity(a.raw, a.name);
        if (key == targetId || a.name.trim().toLowerCase() == targetDisplay) {
          continue;
        }
        if (identifier is Map && a.raw is Map && identifier['exec'] == a.raw['exec']) {
          continue;
        }
        updatedApps.add(a);
      }
    } else {
      updatedApps.addAll(parsed.apps);
    }

    final updatedSites = type == WhitelistItemType.site
        ? parsed.sites.where((s) => s.trim().toLowerCase() != targetId).toList()
        : parsed.sites;

    final updatedKeywords = type == WhitelistItemType.keyword
        ? parsed.keywords.where((k) => k.trim().toLowerCase() != targetId).toList()
        : parsed.keywords;

    final updatedYtTypes = type == WhitelistItemType.ytType
        ? parsed.ytTypes.where((y) => y.type.trim().toLowerCase() != targetId).toList()
        : parsed.ytTypes;

    return ParsedWhitelist(
      apps: updatedApps,
      sites: updatedSites,
      keywords: updatedKeywords,
      ytTypes: updatedYtTypes,
    ).toJsonString();
  }
}
