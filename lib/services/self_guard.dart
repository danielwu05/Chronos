import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';

/// Espelho exato de `rust/src/self_guard.rs` com chamada prioritária ao núcleo Rust via FRB.
///
/// Mantém os mesmos conjuntos exatos (nunca substring) para uso síncrono na UI e como
/// fallback seguro quando `RustLib` não está inicializado (ex.: testes unitários do
/// servidor HTTP local ou mocks parciais).
class SelfGuard {
  SelfGuard._();

  static const Set<int> chronosPorts = {4545, 4546, 4548, 5545, 5546, 5548};

  static const Set<String> _exactNames = {
    'chronos',
    'chronos_app',
    'chronos-app',
    'chronos_app.dev',
    'chronos_proxy',
    'chronos-proxy',
    'chronos_vault',
    'chronos-vault',
    'chronos_guard_win',
    'chronos-guard',
    'chronos_guard',
    'chronos-launcher-env',
    'chronos-setup',
    'chronos_setup',
    'chronos_uninstall',
    'chronos-uninstall',
    'com.example.chronos_app',
    'com.example.chronos_app.dev',
    'io.github.danielwu05.chronos',
    'io.github.danielwu05.chronos.dev',
  };

  static bool _isVersionedChronosSetup(String stem) {
    if (!stem.startsWith('chronos-setup-')) return false;
    final ver = stem.substring('chronos-setup-'.length);
    if (ver.isEmpty || !ver.contains('.')) return false;
    if (ver.startsWith('.') || ver.endsWith('.') || ver.contains('..')) {
      return false;
    }
    return RegExp(r'^[0-9.]+$').hasMatch(ver);
  }

  static bool _isChronosUninstallerPath(String raw, String stem) {
    if (!RegExp(r'^unins[0-9]+$').hasMatch(stem)) return false;
    final norm = _stripSurroundingQuotes(raw).replaceAll(r'\', '/').toLowerCase();
    return norm.contains('/chronos/unins');
  }

  static const Set<String> _extensionPages = {
    'breath.html',
    'classifier.html',
    'popup.html',
  };

  static const Set<String> _ownPageFiles = {
    'breath.html',
    'classifier.html',
    'blocked.html',
    'popup.html',
  };

  static String _stripSurroundingQuotes(String s) {
    var cur = s.trim();
    while (cur.length >= 2 &&
        ((cur.startsWith('"') && cur.endsWith('"')) ||
            (cur.startsWith("'") && cur.endsWith("'")))) {
      cur = cur.substring(1, cur.length - 1).trim();
    }
    return cur;
  }

  static String _appStem(String raw) {
    final s = _stripSurroundingQuotes(raw);
    if (s.isEmpty || s.contains('://')) return '';
    final lower = s.toLowerCase().replaceAll(RegExp(r'[/\\]+$'), '');
    final slashIdx = lower.lastIndexOf('/');
    final backIdx = lower.lastIndexOf(r'\');
    final sepIdx = slashIdx > backIdx ? slashIdx : backIdx;
    final last = (sepIdx >= 0 ? lower.substring(sepIdx + 1) : lower).trim();
    if (last.isEmpty) return '';

    final tokens = last.split(RegExp(r'\s+')).where((t) => t.isNotEmpty).toList();
    final first = tokens.isEmpty ? '' : tokens.first;
    final restAreFlags = tokens.skip(1).every((t) => t.startsWith('-') || t.startsWith('%'));
    var name = _stripSurroundingQuotes(restAreFlags ? first : last);
    if (name.endsWith('.exe')) {
      name = name.substring(0, name.length - 4);
    }
    return name;
  }

  static bool isChronosAppTarget(String raw) {
    final stem = _appStem(raw);
    if (stem.isEmpty) return false;
    return _exactNames.contains(stem) ||
        _isVersionedChronosSetup(stem) ||
        _isChronosUninstallerPath(raw, stem);
  }

  static bool isLoopbackHost(String host) {
    return host == '127.0.0.1' ||
        host == 'localhost' ||
        host == '::1' ||
        host == '0.0.0.0';
  }

  static _ParsedAddr? _parseAddr(String raw) {
    final s = _stripSurroundingQuotes(raw).toLowerCase();
    if (s.isEmpty) return null;
    final schemeIdx = s.indexOf('://');
    final scheme = schemeIdx >= 0 ? s.substring(0, schemeIdx) : '';
    final rest = schemeIdx >= 0 ? s.substring(schemeIdx + 3) : s;

    var authEnd = rest.length;
    for (final sep in ['/', '?', '#']) {
      final idx = rest.indexOf(sep);
      if (idx >= 0 && idx < authEnd) authEnd = idx;
    }
    var authority = rest.substring(0, authEnd);
    final rawPath = rest.substring(authEnd);

    final atIdx = authority.lastIndexOf('@');
    if (atIdx >= 0) {
      authority = authority.substring(atIdx + 1);
    }

    String host;
    int? port;
    if (authority.startsWith('[')) {
      final endBracket = authority.indexOf(']');
      if (endBracket < 0) return null;
      host = authority.substring(1, endBracket);
      final tail = authority.substring(endBracket + 1);
      if (tail.startsWith(':')) {
        port = int.tryParse(tail.substring(1));
      }
    } else {
      final colonIdx = authority.lastIndexOf(':');
      if (colonIdx >= 0) {
        final maybePort = int.tryParse(authority.substring(colonIdx + 1));
        if (maybePort != null && maybePort >= 0 && maybePort <= 65535) {
          host = authority.substring(0, colonIdx);
          port = maybePort;
        } else {
          host = authority;
        }
      } else {
        host = authority;
      }
    }

    host = host.replaceAll(RegExp(r'\.+$'), '');
    if (host.isEmpty) return null;
    final path = rawPath.split(RegExp(r'[?#]')).first;
    return _ParsedAddr(scheme: scheme, host: host, port: port, path: path);
  }

  static bool _isExtensionScheme(String scheme) {
    return scheme == 'chrome-extension' ||
        scheme == 'moz-extension' ||
        scheme == 'edge-extension';
  }

  static String _lastSegment(String path) {
    final trimmed = path.replaceAll(RegExp(r'/+$'), '');
    final idx = trimmed.lastIndexOf('/');
    return idx >= 0 ? trimmed.substring(idx + 1) : trimmed;
  }

  static bool isChronosWebUrl(String raw) {
    final p = _parseAddr(raw);
    if (p == null) return false;
    if (_isExtensionScheme(p.scheme)) {
      return _extensionPages.contains(_lastSegment(p.path));
    }
    return isLoopbackHost(p.host) && p.port != null && chronosPorts.contains(p.port);
  }

  static bool isChronosWebPattern(String raw) {
    final trimmed = _stripSurroundingQuotes(raw).toLowerCase();
    if (trimmed == '/blocked' ||
        trimmed == '/blocked.html' ||
        trimmed == 'blocked.html' ||
        trimmed == 'breath.html' ||
        trimmed == 'classifier.html' ||
        trimmed == 'popup.html' ||
        trimmed == '/api' ||
        trimmed == '/api/' ||
        trimmed.startsWith('/api/')) {
      return true;
    }
    final p = _parseAddr(raw);
    if (p == null) return false;
    if (_isExtensionScheme(p.scheme)) return true;
    if (isLoopbackHost(p.host)) {
      return p.port == null || chronosPorts.contains(p.port);
    }
    final last = _lastSegment(p.path);
    return (p.path.isEmpty && _ownPageFiles.contains(p.host)) ||
        (_ownPageFiles.contains(last) && isLoopbackHost(p.host));
  }

  static bool isChronosTarget(String raw) {
    return isChronosAppTarget(raw) || isChronosWebPattern(raw) || isChronosWebUrl(raw);
  }

  /// Consulta o núcleo Rust via FRB quando inicializado; caso contrário usa o espelho Dart 1:1.
  static bool isChronosTargetSafe(String raw) {
    try {
      if (RustLib.instance.initialized) {
        return isChronosSelfTarget(raw: raw);
      }
    } catch (_) {}
    return isChronosTarget(raw);
  }

  static bool isChronosApp(String name, String exec) {
    return isChronosTargetSafe(exec) || isChronosTargetSafe(name);
  }
}

class _ParsedAddr {
  final String scheme;
  final String host;
  final int? port;
  final String path;

  const _ParsedAddr({
    required this.scheme,
    required this.host,
    required this.port,
    required this.path,
  });
}
