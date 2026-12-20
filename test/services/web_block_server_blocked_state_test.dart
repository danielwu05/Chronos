import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _BlockedStateFakeRustApi extends FakeRustLibApi {
  bool archiveBlocked = true;

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: false,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.5,
        screenThresholdHentai: 0.5,
        screenThresholdSexy: 0.6,
        screenThresholdCombined: 0.7,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async => [
        SiteStatusDto(
          entityId: 'archive_org',
          displayName: 'Archive.org',
          targetType: 'SITE',
          pattern: 'archive.org',
          dailyQuotaSeconds: 600,
          consumedSeconds: archiveBlocked ? 600 : 600,
          remainingSeconds: archiveBlocked ? 0 : 3600,
          isBlocked: archiveBlocked,
          emergencyTokensRemaining: archiveBlocked ? 2 : 1,
          isWeekend: false,
          breathSeconds: 0,
        ),
      ];
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _BlockedStateFakeRustApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = _BlockedStateFakeRustApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    fakeApi.archiveBlocked = true;
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(
      clearToken: true,
      requireAuth: Platform.isAndroid,
    );
  });

  Future<({int status, String body})> sendRequest(
    String method,
    String baseUrl,
    String path,
  ) async {
    final req = await client.openUrl(method, Uri.parse('$baseUrl$path'));
    final res = await req.close();
    final body = await utf8.decoder.bind(res).join();
    return (status: res.statusCode, body: body);
  }

  test('1-3: GET /blocked/state sem token no modo Android (requireAuth: true) retorna apenas {"blocked":true|false}', () async {
    expect(
      await WebBlockServer.start(
        port: 0,
        requireAuth: true,
        authToken: 'secret-token',
      ),
      isTrue,
    );
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final blockedRes = await sendRequest(
      'GET',
      baseUrl,
      '/blocked/state?url=${Uri.encodeQueryComponent('https://archive.org/')}',
    );
    expect(blockedRes.status, HttpStatus.ok);
    final blockedJson = jsonDecode(blockedRes.body) as Map<String, dynamic>;
    expect(blockedJson, {'blocked': true});
    expect(blockedJson.keys.toList(), ['blocked']);

    fakeApi.archiveBlocked = false;

    final unblockedRes = await sendRequest(
      'GET',
      baseUrl,
      '/blocked/state?url=${Uri.encodeQueryComponent('https://archive.org/')}',
    );
    expect(unblockedRes.status, HttpStatus.ok);
    final unblockedJson = jsonDecode(unblockedRes.body) as Map<String, dynamic>;
    expect(unblockedJson, {'blocked': false});
    expect(unblockedJson.keys.toList(), ['blocked']);
  });

  test('4: POST /blocked/state sem token retorna 401/403', () async {
    expect(
      await WebBlockServer.start(
        port: 0,
        requireAuth: true,
        authToken: 'secret-token',
      ),
      isTrue,
    );
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final res = await sendRequest(
      'POST',
      baseUrl,
      '/blocked/state?url=${Uri.encodeQueryComponent('https://archive.org/')}',
    );
    expect(
      res.status == HttpStatus.unauthorized || res.status == HttpStatus.forbidden,
      isTrue,
    );
  });

  test('5: GET /blocked/state com url vazio, ausente ou não http retorna 400', () async {
    expect(
      await WebBlockServer.start(
        port: 0,
        requireAuth: true,
        authToken: 'secret-token',
      ),
      isTrue,
    );
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    for (final path in [
      '/blocked/state',
      '/blocked/state?url=',
      '/blocked/state?url=ftp%3A%2F%2Farchive.org%2F',
      '/blocked/state?url=javascript%3Aalert(1)',
      '/blocked/state?url=archive.org',
    ]) {
      final res = await sendRequest('GET', baseUrl, path);
      expect(res.status, HttpStatus.badRequest, reason: 'path=$path');
    }
  });

  test('6: HTML readOnly: true chama /blocked/state no polling; readOnly: false continua chamando /api/check', () {
    final readOnlyHtml = WebBlockServer.generateBlockedHtmlForTest(
      displayName: 'Archive.org',
      entityId: 'archive_org',
      site: 'archive.org',
      originalUrl: 'https://archive.org/',
      dailyQuotaText: '10m',
      emergencyTokens: 2,
      readOnly: true,
    );
    expect(readOnlyHtml, contains('setInterval('));
    expect(readOnlyHtml, contains('/blocked/state'));
    expect(readOnlyHtml, isNot(contains('/api/check')));

    final desktopHtml = WebBlockServer.generateBlockedHtmlForTest(
      displayName: 'Archive.org',
      entityId: 'archive_org',
      site: 'archive.org',
      originalUrl: 'https://archive.org/',
      dailyQuotaText: '10m',
      emergencyTokens: 2,
      readOnly: false,
    );
    expect(desktopHtml, contains('setInterval('));
    expect(desktopHtml, contains('/api/check'));
    expect(desktopHtml, isNot(contains('/blocked/state')));
  });

  test('7: /api/check sem token no modo Android (requireAuth: true) continua negado', () async {
    expect(
      await WebBlockServer.start(
        port: 0,
        requireAuth: true,
        authToken: 'secret-token',
      ),
      isTrue,
    );
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final res = await sendRequest(
      'GET',
      baseUrl,
      '/api/check?url=${Uri.encodeQueryComponent('https://archive.org/')}',
    );
    expect(res.status, HttpStatus.unauthorized);
  });

  test('8: jsonForScript e /blocked escapam <, >, &, U+2028/U+2029 e onclick sem XSS', () {
    for (final input in [
      '</script><script>alert(1)</script>',
      '<!--comment-->',
      'a\u2028b\u2029c',
      'a&amp;b&c',
      'https://example.com/watch?v=123&list=abc#top',
    ]) {
      final escaped = WebBlockServer.jsonForScript(input);
      expect(escaped, isNot(contains('<')));
      expect(escaped, isNot(contains('>')));
      expect(escaped, isNot(contains('&')));
      expect(escaped, isNot(contains('\u2028')));
      expect(escaped, isNot(contains('\u2029')));
      expect(jsonDecode(escaped), equals(input));
    }

    final html = WebBlockServer.generateBlockedHtmlForTest(
      displayName: '<!--name-->&amp;\u2028',
      entityId: "rule');alert(2);//</script>",
      site: 'evil.local',
      originalUrl: 'https://evil.local/?q=</script><script>alert(1)</script>&x=1\u2029',
      dailyQuotaText: '1h',
      emergencyTokens: 2,
      readOnly: false,
    );
    expect(html, isNot(contains('</script><script>')));
    expect(html, isNot(contains("consumeToken('rule')")));
    expect(html, contains('onclick="consumeToken(entityId)"'));
    final scriptStart = html.indexOf('<script>');
    final scriptEnd = html.indexOf('</script>', scriptStart);
    final scriptBlock = html.substring(scriptStart, scriptEnd);
    expect(scriptBlock, isNot(contains('\u2028')));
    expect(scriptBlock, isNot(contains('\u2029')));
    expect(html, contains(r'\u003c/script\u003e\u003cscript\u003ealert(1)\u003c/script\u003e'));
  });
}
