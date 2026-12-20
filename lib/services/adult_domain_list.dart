import 'dart:convert';
import 'dart:io';
import 'package:flutter/foundation.dart';

/// Service managing adult domain recognition and SafeSearch redirection.
/// Matches the rules and StevenBlack domain list used by the Chronos core.
class AdultDomainList {
  static const String listUrl =
      'https://raw.githubusercontent.com/StevenBlack/hosts/master/alternates/porn-only/hosts';

  /// Seed set of well-known adult domains so protection is active immediately,
  /// even offline or before the full 76k+ domain list is downloaded.
  static const Set<String> defaultSeedDomains = {
    'pornhub.com',
    'xvideos.com',
    'xnxx.com',
    'xhamster.com',
    'redtube.com',
    'youporn.com',
    'spankbang.com',
    'tube8.com',
    'tnaflix.com',
    'drtuber.com',
    'eporner.com',
    'chaturbate.com',
    'cam4.com',
    'bongacams.com',
    'stripchat.com',
    'onlyfans.com',
    'rule34.xxx',
    'gelbooru.com',
    'danbooru.donmai.us',
    'nhentai.net',
    'hentaihaven.xxx',
    'e-hentai.org',
    'exhentai.org',
    'beeg.com',
    'motherless.com',
    'hqporner.com',
    'brazzers.com',
    'fapello.com',
    'erome.com',
    'bdsmlr.com',
    'luscious.net',
    'coomer.party',
    'coomer.su',
    'kemono.party',
    'kemono.su',
    'heavy-r.com',
    'fuq.com',
    'daftsex.com',
    'txxx.com',
    'porn.com',
    'xporn.to',
  };

  /// ADULT-1: consulta à lista do núcleo (Rust: sementes + lista completa). Ligada no `main` depois do
  /// `RustLib.init`; null em testes/antes da inicialização (aí valem só as sementes).
  static bool Function(String host)? coreLookup;

  static final Set<String> _dynamicDomains = <String>{};
  static bool _downloadStarted = false;

  /// Returns all currently loaded domains (seed + dynamic).
  static Set<String> get loadedDomains {
    final set = Set<String>.from(defaultSeedDomains);
    set.addAll(_dynamicDomains);
    return set;
  }

  /// Total count of domains currently recognized.
  static int get domainCount => defaultSeedDomains.length + _dynamicDomains.length;

  /// Normalizes a host string (trims, lowercase, strips protocol, path, port, www).
  static String normalizeHost(String raw) {
    var host = raw.trim().toLowerCase();
    if (host.contains('://')) {
      try {
        final uri = Uri.parse(host);
        host = uri.host.toLowerCase();
      } catch (_) {
        host = host.split('://').last;
      }
    }
    final slashIdx = host.indexOf('/');
    if (slashIdx != -1) {
      host = host.substring(0, slashIdx);
    }
    final colonIdx = host.indexOf(':');
    if (colonIdx != -1) {
      host = host.substring(0, colonIdx);
    }
    host = host.trimRight();
    if (host.endsWith('.')) {
      host = host.substring(0, host.length - 1);
    }
    while (host.startsWith('www.')) {
      host = host.substring(4);
    }
    return host;
  }

  /// Parses StevenBlack hosts format (`0.0.0.0 domain`) or plain domain lines.
  static Set<String> parseDomainList(String text) {
    final out = <String>{};
    for (var line in const LineSplitter().convert(text)) {
      final commentIdx = line.indexOf('#');
      if (commentIdx != -1) {
        line = line.substring(0, commentIdx);
      }
      line = line.trim();
      if (line.isEmpty) continue;

      final parts = line.split(RegExp(r'\s+'));
      if (parts.isEmpty) continue;

      var dom = parts.first;
      if ((dom == '0.0.0.0' || dom == '127.0.0.1') && parts.length > 1) {
        dom = parts[1];
      }
      dom = normalizeHost(dom);
      if (dom.contains('.') && dom != 'localhost' && !dom.startsWith('0.0.0.0')) {
        out.add(dom);
      }
    }
    return out;
  }

  /// Checks if a domain/host matches the adult domain list.
  /// Subdomains match automatically (e.g. `cdn.pornhub.com` matches `pornhub.com`).
  static bool isAdultDomain(String raw) {
    final host = normalizeHost(raw);
    if (host.isEmpty || host == '127.0.0.1' || host == 'localhost') {
      return false;
    }
    if (defaultSeedDomains.contains(host) || _dynamicDomains.contains(host)) {
      return true;
    }
    var current = host;
    while (true) {
      final dot = current.indexOf('.');
      if (dot == -1) break;
      current = current.substring(dot + 1);
      if (!current.contains('.')) break;
      if (defaultSeedDomains.contains(current) || _dynamicDomains.contains(current)) {
        return true;
      }
    }
    final lookup = coreLookup;
    if (lookup != null) {
      try {
        return lookup(host);
      } catch (_) {}
    }
    return false;
  }

  /// Checks if a host is in the allowlist.
  static bool isAllowlisted(String raw, List<String> allowlist) {
    final host = normalizeHost(raw);
    if (host.isEmpty) return false;
    for (final rawAllowed in allowlist) {
      final allowed = normalizeHost(rawAllowed);
      if (allowed.isEmpty) continue;
      if (host == allowed || host.endsWith('.$allowed')) {
        return true;
      }
    }
    return false;
  }

  /// Adds domains dynamically to memory.
  static void addDomains(Iterable<String> domains) {
    for (final d in domains) {
      final norm = normalizeHost(d);
      if (norm.isNotEmpty) {
        _dynamicDomains.add(norm);
      }
    }
  }

  /// Clears dynamic domains (leaves seeds).
  static void clearDynamicDomains() {
    _dynamicDomains.clear();
  }

  /// Asynchronously loads cached domains from [cacheFile] and refreshes from [listUrl]
  /// if older than [ttl].
  static Future<void> ensureLoadedAsync({
    File? cacheFile,
    Duration ttl = const Duration(days: 7),
    HttpClient? httpClient,
  }) async {
    if (cacheFile != null && cacheFile.existsSync()) {
      try {
        final content = await cacheFile.readAsString();
        final parsed = parseDomainList(content);
        if (parsed.isNotEmpty) {
          _dynamicDomains.addAll(parsed);
        }
      } catch (e) {
        if (kDebugMode) debugPrint('Error reading adult domain cache: $e');
      }
    }

    if (_downloadStarted) return;
    _downloadStarted = true;

    try {
      final needsRefresh = cacheFile == null ||
          !cacheFile.existsSync() ||
          DateTime.now().difference(cacheFile.lastModifiedSync()) > ttl;
      if (needsRefresh) {
        final client = httpClient ?? HttpClient();
        client.connectionTimeout = const Duration(seconds: 15);
        final req = await client.getUrl(Uri.parse(listUrl));
        final resp = await req.close();
        if (resp.statusCode == 200) {
          final text = await resp.transform(utf8.decoder).join();
          final parsed = parseDomainList(text);
          if (parsed.length > 500) {
            _dynamicDomains.addAll(parsed);
            if (cacheFile != null) {
              await cacheFile.writeAsString(text);
            }
          }
        }
      }
    } catch (e) {
      if (kDebugMode) debugPrint('Error downloading adult domains: $e');
    } finally {
      _downloadStarted = false;
    }
  }

  /// Returns the SafeSearch redirect URL if [url] is a search engine without SafeSearch,
  /// or null if already safe or not a recognized search engine.
  /// Identical contract to `rust/src/adult.rs:safe_search_redirect`.
  static String? computeSafeSearchRedirect(String url) {
    final host = normalizeHost(url);
    final String param;
    final String value;

    if ((host.startsWith('google.') || host.contains('.google.')) && url.contains('/search')) {
      param = 'safe';
      value = 'active';
    } else if (host.endsWith('bing.com') && url.contains('/search')) {
      param = 'adlt';
      value = 'strict';
    } else if (host.endsWith('duckduckgo.com') && (url.contains('q=') || url.contains('/html'))) {
      param = 'kp';
      value = '1';
    } else if (host.endsWith('yahoo.com') && url.contains('/search')) {
      param = 'vm';
      value = 'r';
    } else {
      return null;
    }

    final fragParts = url.split('#');
    final base = fragParts[0];
    final frag = fragParts.length > 1 ? fragParts.sublist(1).join('#') : null;

    final qParts = base.split('?');
    final path = qParts[0];
    final query = qParts.length > 1 ? qParts.sublist(1).join('?') : '';

    final queryPairs = query.split('&').where((p) => p.isNotEmpty).toList();
    final alreadySafe = queryPairs.any((p) => p == '$param=$value');
    if (alreadySafe) {
      return null;
    }

    // Filter out previous competing param
    final filtered = queryPairs.where((p) => !p.startsWith('$param=')).toList();
    filtered.add('$param=$value');

    final outBuf = StringBuffer(path);
    outBuf.write('?');
    outBuf.write(filtered.join('&'));
    if (frag != null) {
      outBuf.write('#');
      outBuf.write(frag);
    }
    return outBuf.toString();
  }
}
