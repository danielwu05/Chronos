import 'dart:convert';

import 'package:chronos_app/src/rust/api/simple.dart';

enum FocusedNavigationAction {
  allowInside,
  openExternal,
  blockScheme,
}

class FocusedServiceSpec {
  final String id;
  final String displayName;
  final String startUrl;
  final String primaryHost;
  final List<String> allowedDomains;
  final List<String> loginDomains;

  const FocusedServiceSpec({
    required this.id,
    required this.displayName,
    required this.startUrl,
    required this.primaryHost,
    required this.allowedDomains,
    required this.loginDomains,
  });
}

class FocusedBrowserPolicy {
  FocusedBrowserPolicy._();

  static const String youtubeClassifyChannelName = 'ChronosYoutubeClassify';

  static const List<FocusedServiceSpec> services = <FocusedServiceSpec>[
    FocusedServiceSpec(
      id: 'youtube',
      displayName: 'YouTube',
      startUrl: 'https://www.youtube.com',
      primaryHost: 'youtube.com',
      allowedDomains: <String>[
        'youtube.com',
        'youtu.be',
        'youtube-nocookie.com',
      ],
      loginDomains: <String>[
        'accounts.google.com',
        'accounts.youtube.com',
      ],
    ),
    FocusedServiceSpec(
      id: 'instagram',
      displayName: 'Instagram',
      startUrl: 'https://www.instagram.com',
      primaryHost: 'instagram.com',
      allowedDomains: <String>[
        'instagram.com',
        'cdninstagram.com',
      ],
      loginDomains: <String>[
        'accounts.instagram.com',
        'accountscenter.instagram.com',
        'accounts.facebook.com',
        'accountscenter.facebook.com',
      ],
    ),
    FocusedServiceSpec(
      id: 'tiktok',
      displayName: 'TikTok',
      startUrl: 'https://www.tiktok.com',
      primaryHost: 'tiktok.com',
      allowedDomains: <String>[
        'tiktok.com',
        'tiktokv.com',
        'tiktokcdn.com',
      ],
      loginDomains: <String>[
        'accounts.google.com',
        'login.tiktok.com',
        'accounts.facebook.com',
      ],
    ),
    FocusedServiceSpec(
      id: 'linkedin',
      displayName: 'LinkedIn',
      startUrl: 'https://www.linkedin.com',
      primaryHost: 'linkedin.com',
      allowedDomains: <String>[
        'linkedin.com',
        'licdn.com',
      ],
      loginDomains: <String>[
        'accounts.google.com',
        'login.microsoftonline.com',
      ],
    ),
    FocusedServiceSpec(
      id: 'x',
      displayName: 'X',
      startUrl: 'https://x.com',
      primaryHost: 'x.com',
      allowedDomains: <String>[
        'x.com',
        'twitter.com',
        't.co',
        'twimg.com',
      ],
      loginDomains: <String>[
        'accounts.google.com',
        'appleid.apple.com',
      ],
    ),
    FocusedServiceSpec(
      id: 'reddit',
      displayName: 'Reddit',
      startUrl: 'https://www.reddit.com',
      primaryHost: 'reddit.com',
      allowedDomains: <String>[
        'reddit.com',
        'redd.it',
        'redditstatic.com',
        'redditmedia.com',
      ],
      loginDomains: <String>[
        'accounts.google.com',
        'appleid.apple.com',
      ],
    ),
  ];

  static FocusedServiceSpec? serviceById(String? rawId) {
    final norm = rawId?.trim().toLowerCase() ?? '';
    if (norm.isEmpty) return null;
    final canonical = norm == 'twitter' ? 'x' : norm;
    for (final svc in services) {
      if (svc.id == canonical) return svc;
    }
    return null;
  }

  static bool hasActiveFilterForService(String serviceId, FocusFiltersDto? f) {
    if (f == null) return false;
    switch (serviceId.trim().toLowerCase()) {
      case 'youtube':
        return f.ytBlockShorts ||
            f.ytBlockPlayables ||
            f.ytEducationalMode ||
            f.ytBlockSidebar ||
            f.ytBlockComments ||
            f.ytShowOnlyEnabled;
      case 'instagram':
        return f.igBlockReels || f.igBlockFeed || f.igBlockComments;
      case 'tiktok':
        return f.ttBlockFeed;
      case 'linkedin':
        return f.liBlockFeed;
      case 'x':
      case 'twitter':
        return f.twBlockFeed || f.twBlockTrends || f.twBlockSensitive;
      case 'reddit':
        return f.rdBlockFeed || f.rdBlockComments || f.rdBlockNsfw;
      default:
        return false;
    }
  }

  static bool _hostMatchesDomain(String host, String domain) {
    return host == domain || host.endsWith('.$domain');
  }

  static bool isLocalBlockedUri(Uri uri) {
    final host = uri.host.trim().toLowerCase();
    return (host == '127.0.0.1' || host == 'localhost') &&
        uri.path.toLowerCase().startsWith('/blocked');
  }

  static FocusedNavigationAction classifyNavigation({
    required FocusedServiceSpec service,
    required Uri uri,
  }) {
    final scheme = uri.scheme.trim().toLowerCase();
    if (scheme == 'about' || scheme == 'blob' || scheme == 'data') {
      return FocusedNavigationAction.allowInside;
    }
    if (scheme != 'http' && scheme != 'https') {
      return FocusedNavigationAction.blockScheme;
    }

    final host = uri.host.trim().toLowerCase();
    if (host.isEmpty) {
      return FocusedNavigationAction.allowInside;
    }
    if (host == '127.0.0.1' || host == 'localhost') {
      return FocusedNavigationAction.allowInside;
    }
    for (final domain in service.allowedDomains) {
      if (_hostMatchesDomain(host, domain)) {
        return FocusedNavigationAction.allowInside;
      }
    }
    for (final domain in service.loginDomains) {
      if (_hostMatchesDomain(host, domain)) {
        return FocusedNavigationAction.allowInside;
      }
    }

    // Instagram users often authenticate via Meta / Facebook OAuth dialogs.
    if (service.id == 'instagram' && _hostMatchesDomain(host, 'facebook.com')) {
      final path = uri.path.toLowerCase();
      if (path.contains('/login') ||
          path.contains('/oauth') ||
          path.contains('/dialog/oauth') ||
          path.contains('/checkpoint')) {
        return FocusedNavigationAction.allowInside;
      }
    }

    return FocusedNavigationAction.openExternal;
  }

  static String usageIdentityForUrl(String? rawUrl, FocusedServiceSpec service) {
    final uri = rawUrl != null ? Uri.tryParse(rawUrl) : null;
    final host = uri?.host.trim().toLowerCase() ?? '';
    if (host.isEmpty || host == '127.0.0.1' || host == 'localhost') {
      return service.primaryHost;
    }
    for (final loginDomain in service.loginDomains) {
      if (_hostMatchesDomain(host, loginDomain)) {
        return service.primaryHost;
      }
    }
    var stripped = host;
    for (final prefix in const <String>['www.', 'm.', 'mobile.', 'old.']) {
      if (stripped.startsWith(prefix)) {
        stripped = stripped.substring(prefix.length);
        break;
      }
    }
    if (stripped == 'twitter.com') {
      return 'x.com';
    }
    if (stripped == 'youtu.be') {
      return 'youtube.com';
    }
    return stripped.isNotEmpty ? stripped : service.primaryHost;
  }

  static String buildBlockedPageUrl({
    required ForegroundDecisionDto decision,
    required FocusedServiceSpec service,
    required String originalUrl,
    int port = 4545,
  }) {
    final matched = decision.matchedEntityId?.trim() ?? '';
    final entity = matched.isNotEmpty ? matched : service.primaryHost;
    final disp = decision.displayName?.trim() ?? '';
    final rule = disp.isNotEmpty ? disp : service.displayName;
    final base = Uri.http('127.0.0.1:$port', '/blocked', <String, String>{
      'entity': entity,
      'site': service.primaryHost,
      'rule': rule,
      if (decision.customReason != null && decision.customReason!.trim().isNotEmpty)
        'reason': decision.customReason!.trim()
      else if (decision.reason == 'pomodoro')
        'reason': 'focus',
      'url': originalUrl.isNotEmpty ? originalUrl : service.startUrl,
    });
    return base.toString();
  }

  static Map<String, dynamic> filtersToJsMap(FocusFiltersDto f) {
    return <String, dynamic>{
      'ytBlockShorts': f.ytBlockShorts,
      'ytBlockPlayables': f.ytBlockPlayables,
      'ytEducationalMode': f.ytEducationalMode,
      'ytBlockSidebar': f.ytBlockSidebar,
      'ytBlockComments': f.ytBlockComments,
      'ytShowOnlyEnabled': f.ytShowOnlyEnabled,
      'ytShowOnlyTypes': f.ytShowOnlyTypes,
      'igBlockReels': f.igBlockReels,
      'igBlockFeed': f.igBlockFeed,
      'igBlockComments': f.igBlockComments,
      'ttBlockFeed': f.ttBlockFeed,
      'rdBlockFeed': f.rdBlockFeed,
      'rdBlockComments': f.rdBlockComments,
      'rdBlockNsfw': f.rdBlockNsfw,
      'twBlockFeed': f.twBlockFeed,
      'twBlockTrends': f.twBlockTrends,
      'twBlockSensitive': f.twBlockSensitive,
      'liBlockFeed': f.liBlockFeed,
      'globalGrayscale': f.globalGrayscale,
      'globalBlockNotifications': f.globalBlockNotifications,
      'hudAlpha': f.hudAlpha,
      'hudHideToEye': f.hudHideToEye,
      'hudScale': f.hudScale,
      'launcherFilterEnabled': false,
      'launcherBlockedTags': const <String>[],
      'launcherBlockedNames': const <String>[],
    };
  }

  static String buildFocusedBrowserBootstrapJs({
    required String coreJs,
    required Map<String, dynamic> filtersMap,
  }) {
    final encodedFilters = jsonEncode(filtersMap);
    final showOnlyEnabled = (filtersMap['ytShowOnlyEnabled'] == true) ||
        (filtersMap['yt_show_only_enabled'] == true);
    final rawTypes =
        filtersMap['ytShowOnlyTypes'] ?? filtersMap['yt_show_only_types'];
    final hasShowOnlyTypes = rawTypes is List &&
        rawTypes.any((e) => e.toString().trim().isNotEmpty);
    final enableYtTypeFilter = showOnlyEnabled && hasShowOnlyTypes;

    var ytChannelSetupBlock = '';
    var ytSyncPageGenCall = '';
    var ytTypeFilterBlock = '';
    if (enableYtTypeFilter) {
      ytChannelSetupBlock = '''
    if (!window.__chronosYtClassifyPending) window.__chronosYtClassifyPending = {};
    if (!window.__chronosYtClassifySeq) window.__chronosYtClassifySeq = 0;
    if (!window.__chronosYtPageGen) window.__chronosYtPageGen = 1;
    if (typeof window.__chronosYtLastHref !== 'string') {
      window.__chronosYtLastHref = String(window.location.href || '');
    }

    window.__chronosSyncYtPageGen = function () {
      var curHref = String(window.location.href || '');
      if (curHref !== window.__chronosYtLastHref) {
        window.__chronosYtLastHref = curHref;
        window.__chronosYtPageGen = (window.__chronosYtPageGen || 0) + 1;
        window.__chronosYtClassifyPending = {};
      }
    };

    window.__chronosOnYoutubeClassifyResult = function (payload) {
      try {
        if (!payload || typeof payload !== 'object') return;
        var reqId = payload.requestId;
        var pending = window.__chronosYtClassifyPending;
        if (!pending || !Object.prototype.hasOwnProperty.call(pending, reqId)) return;
        var entry = pending[reqId];
        delete pending[reqId];
        if (!entry || typeof entry.done !== 'function') return;
        var curHref = String(window.location.href || '');
        if (
          entry.pageGen !== window.__chronosYtPageGen ||
          entry.pageHref !== curHref ||
          (payload.pageGen !== undefined &&
            payload.pageGen !== null &&
            payload.pageGen !== window.__chronosYtPageGen) ||
          (payload.pageUrl && String(payload.pageUrl) !== curHref)
        ) {
          return;
        }
        var ok = payload.success !== false && Array.isArray(payload.results);
        entry.done(ok ? { success: true, results: payload.results } : { success: false, results: [] });
      } catch (_) {}
    };''';
      ytSyncPageGenCall = '''
        if (typeof window.__chronosSyncYtPageGen === 'function') {
          window.__chronosSyncYtPageGen();
        }''';
      ytTypeFilterBlock = '''
        if (typeof core.createYoutubeTypeFilter === 'function') {
          if (!window.__chronosYtTypeFilter) {
            window.__chronosYtTypeFilter = core.createYoutubeTypeFilter();
          }
          window.__chronosYtTypeFilter.apply(f, {
            document: document,
            location: window.location,
            classifyItems: function (items, done) {
              var reqId = 0;
              try {
                var ch = window.$youtubeClassifyChannelName;
                if (!ch || typeof ch.postMessage !== 'function') {
                  done({ success: false, results: [] });
                  return;
                }
                if (typeof window.__chronosSyncYtPageGen === 'function') {
                  window.__chronosSyncYtPageGen();
                }
                reqId = (window.__chronosYtClassifySeq = (window.__chronosYtClassifySeq || 0) + 1);
                var pageGen = window.__chronosYtPageGen || 1;
                var pageHref = String(window.location.href || '');
                window.__chronosYtClassifyPending[reqId] = {
                  done: done,
                  pageGen: pageGen,
                  pageHref: pageHref
                };
                ch.postMessage(JSON.stringify({
                  requestId: reqId,
                  pageGen: pageGen,
                  pageUrl: pageHref,
                  items: Array.isArray(items) ? items : []
                }));
              } catch (_) {
                try {
                  if (reqId && window.__chronosYtClassifyPending) {
                    delete window.__chronosYtClassifyPending[reqId];
                  }
                } catch (_) {}
                done({ success: false, results: [] });
              }
            },
            skipShort: function () {
              try {
                var nextBtn =
                  document.querySelector('#navigation-button-down button') ||
                  document.querySelector('button[aria-label*="Next" i], button[aria-label*="Próximo" i]');
                if (nextBtn) {
                  nextBtn.click();
                  return;
                }
                document.dispatchEvent(new KeyboardEvent('keydown', {
                  key: 'ArrowDown',
                  code: 'ArrowDown',
                  keyCode: 40,
                  bubbles: true
                }));
              } catch (_) {}
            }
          });
        }''';
    }
    return '''
(function () {
  try {
    if (!window.ChronosFocusCore) {
$coreJs
    }
    var core = window.ChronosFocusCore;
    if (!core) return;
    window.__chronosLastFilters = $encodedFilters;
$ytChannelSetupBlock

    function ensureStyleTag(css) {
      var id = 'chronos-focus-css';
      var el = document.getElementById(id);
      if (!css || !String(css).trim()) {
        if (el && el.parentNode) el.parentNode.removeChild(el);
        return;
      }
      if (!el) {
        el = document.createElement('style');
        el.id = id;
        (document.head || document.documentElement).appendChild(el);
      }
      if (el.textContent !== css) {
        el.textContent = css;
      }
    }

    window.__chronosApplyFocusFilters = function (rawFilters) {
      try {
$ytSyncPageGenCall
        var f = rawFilters || window.__chronosLastFilters || {};
        window.__chronosLastFilters = f;
        var host = (window.location.hostname || '').toLowerCase();
        var path = window.location.pathname || '/';
        var root = document.documentElement;
        if (typeof core.syncHtmlAttributes === 'function' && root) {
          core.syncHtmlAttributes(f, host, path, root);
        }
        if (typeof core.getRedirectTarget === 'function') {
          var redirectUrl = core.getRedirectTarget(f, host, path, window.location.origin);
          if (redirectUrl && redirectUrl !== window.location.href) {
            try {
              document.querySelectorAll('video, audio').forEach(function (m) { m.pause(); });
            } catch (_) {}
            window.location.replace(redirectUrl);
            return;
          }
        }
        if (typeof core.buildFocusCss === 'function') {
          var css = core.buildFocusCss(f, host, path);
          ensureStyleTag(css);
        }
        if (typeof core.pauseBlockedMedia === 'function') {
          core.pauseBlockedMedia(f, host, path, document);
        }
$ytTypeFilterBlock
      } catch (_) {}
    };

    if (!window.__chronosSpaHooked) {
      window.__chronosSpaHooked = true;
      var applyNow = function () {
        if (typeof window.__chronosApplyFocusFilters === 'function') {
          window.__chronosApplyFocusFilters(window.__chronosLastFilters);
        }
      };
      ['pushState', 'replaceState'].forEach(function (method) {
        try {
          var orig = window.history && window.history[method];
          if (typeof orig === 'function') {
            window.history[method] = function () {
              var res = orig.apply(this, arguments);
              if (typeof window.__chronosSyncYtPageGen === 'function') {
                window.__chronosSyncYtPageGen();
              }
              setTimeout(applyNow, 0);
              return res;
            };
          }
        } catch (_) {}
      });
      window.addEventListener('popstate', applyNow);
      window.addEventListener('hashchange', applyNow);
      window.addEventListener('yt-navigate-finish', applyNow);
      window.addEventListener('yt-page-data-updated', applyNow);
      window.addEventListener('DOMContentLoaded', applyNow);

      var mutTimer = null;
      var targetNode = document.documentElement || document;
      if (typeof MutationObserver !== 'undefined' && targetNode) {
        var obs = new MutationObserver(function () {
          if (mutTimer) return;
          mutTimer = setTimeout(function () {
            mutTimer = null;
            applyNow();
          }, 150);
        });
        obs.observe(targetNode, { childList: true, subtree: true });
      }
    }

    window.__chronosApplyFocusFilters(window.__chronosLastFilters);
  } catch (_) {}
})();
''';
  }
}
