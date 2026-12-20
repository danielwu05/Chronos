// CHANGELOG-TAB: "Novidades" — mensagens de commit por versão, geradas no build (`scripts/gen-changelog.py`)
// e embutidas como asset (`assets/changelog.json`): funciona offline e igual em Linux/Windows/Android.
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart' show rootBundle;

const String changelogAsset = 'assets/changelog.json';

class ChangelogCommit {
  const ChangelogCommit(this.subject, this.body);
  final String subject;
  final String body;
}

class ChangelogVersion {
  const ChangelogVersion(this.version, this.date, this.commits);
  final String version;
  final String date;
  final List<ChangelogCommit> commits;
  bool get isDev => version.endsWith('-dev');
}

final RegExp _releaseSubject = RegExp(r'^Release v\d+\.\d+\.\d+(?:-rc\.\d+)?\s*$');
final RegExp _coAuthor = RegExp(r'^\s*co-authored-by:', caseSensitive: false);

/// Partes numéricas de "X.Y.Z" (null se não for semver simples).
List<int>? _semver(String v) {
  final m = RegExp(r'^(\d+)\.(\d+)\.(\d+)').firstMatch(v);
  if (m == null) return null;
  return [int.parse(m[1]!), int.parse(m[2]!), int.parse(m[3]!)];
}

int? _rcNumber(String v) {
  final m = RegExp(r'-rc\.(\d+)$').firstMatch(v.trim());
  return m != null ? int.tryParse(m[1]!) : null;
}

/// Compara versões semver; `-dev` é a mais nova e `-rc.N` ordena abaixo da versão final.
int compareChangelogVersions(String a, String b) {
  final ad = a.endsWith('-dev'), bd = b.endsWith('-dev');
  if (ad != bd) return ad ? 1 : -1;
  final pa = _semver(a), pb = _semver(b);
  if (pa == null || pb == null) return a.compareTo(b);
  for (var i = 0; i < 3; i++) {
    if (pa[i] != pb[i]) return pa[i].compareTo(pb[i]);
  }
  final ra = _rcNumber(a), rb = _rcNumber(b);
  if (ra == null && rb == null) return 0;
  if (ra == null) return 1;
  if (rb == null) return -1;
  return ra.compareTo(rb);
}

String _cleanBody(String body) => body
    .split('\n')
    .where((l) => !_coAuthor.hasMatch(l))
    .map((l) => l.trimRight())
    .join('\n')
    .trim();

/// Lê o JSON do changelog; nunca lança. Ausente/corrompido → lista vazia; itens inválidos são pulados.
List<ChangelogVersion> parseChangelog(String? raw) {
  if (raw == null || raw.trim().isEmpty) return const [];
  Object? decoded;
  try {
    decoded = jsonDecode(raw);
  } catch (_) {
    return const [];
  }
  if (decoded is! Map || decoded['versions'] is! List) return const [];
  final out = <ChangelogVersion>[];
  for (final v in decoded['versions'] as List) {
    if (v is! Map || v['version'] is! String) continue;
    final commits = <ChangelogCommit>[];
    final rawCommits = v['commits'];
    if (rawCommits is List) {
      for (final c in rawCommits) {
        if (c is! Map || c['subject'] is! String) continue;
        final subject = (c['subject'] as String).trim();
        if (subject.isEmpty || _releaseSubject.hasMatch(subject)) continue;
        final body = c['body'] is String ? _cleanBody(c['body'] as String) : '';
        commits.add(ChangelogCommit(subject, body));
      }
    }
    if (commits.isEmpty) continue;
    out.add(ChangelogVersion(v['version'] as String, v['date'] is String ? v['date'] as String : '', commits));
  }
  out.sort((a, b) => compareChangelogVersions(b.version, a.version));
  return out;
}

Future<List<ChangelogVersion>> loadChangelog() async {
  try {
    return parseChangelog(await rootBundle.loadString(changelogAsset));
  } catch (_) {
    return const [];
  }
}

/// Marca da última versão cujas Novidades o usuário viu (aviso pós-atualização, 1×).
class ChangelogSeenStore {
  ChangelogSeenStore(this.dir);
  final Directory dir;
  static const String fileName = 'changelog_seen.txt';

  File get _file => File('${dir.path}${Platform.pathSeparator}$fileName');

  Future<String?> _read() async {
    try {
      final s = (await _file.readAsString()).trim();
      return _semver(s) == null ? null : s;
    } catch (_) {
      return null;
    }
  }

  /// Instalação nova grava a versão atual sem avisar; build dev nunca avisa.
  Future<bool> shouldNotify(String current) async {
    if (current.endsWith('-dev') || _semver(current) == null) return false;
    final seen = await _read();
    if (seen == null) {
      await markSeen(current);
      return false;
    }
    return compareChangelogVersions(current, seen) > 0;
  }

  Future<void> markSeen(String version) async {
    if (version.endsWith('-dev')) return;
    try {
      await dir.create(recursive: true);
      await _file.writeAsString(version);
    } catch (_) {}
  }
}
