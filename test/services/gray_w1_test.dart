import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/adult.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _RecordingBridgeApi extends FakeRustLibApi {
  final List<({String browser, String reporter, bool isInternal})> internalTabCalls =
      [];

  @override
  Future<List<SiteStatusDto>> crateApiSimpleGetAllSiteRulesStatus() async =>
      const [];

  @override
  Future<FocusFiltersDto> crateApiSimpleGetFocusFilters() async =>
      const FocusFiltersDto(
        blockShorts: false,
        grayscaleMode: false,
        educationalOnly: false,
        blockFeed: false,
        blockComments: false,
        blockNotifications: false,
        ytBlockShorts: false,
        ytBlockPlayables: false,
        ytEducationalMode: false,
        ytBlockSidebar: false,
        ytBlockComments: false,
        ytShowOnlyEnabled: false,
        ytShowOnlyTypes: [],
        igBlockReels: false,
        igBlockFeed: false,
        igBlockComments: false,
        ttBlockFeed: false,
        rdBlockFeed: false,
        rdBlockComments: false,
        twBlockFeed: false,
        twBlockTrends: false,
        twBlockSensitive: false,
        rdBlockNsfw: false,
        liBlockFeed: false,
        globalGrayscale: false,
        globalBlockNotifications: false,
        hudAlpha: 0.9,
        hudHideToEye: false,
        hudScale: 1.0,
        launcherFilterEnabled: false,
        launcherBlockedTags: [],
        launcherBlockedNames: [],
      );

  @override
  AdultFilterDto crateApiAdultGetAdultFilter() => const AdultFilterDto(
        enabled: false,
        useDomainList: true,
        safeSearch: true,
        logAttempts: true,
        allowlist: [],
        dnsProtection: false,
        dnsProvider: 'adguard',
        imageAi: false,
        screenAi: false,
        screenMode: 'cover',
        screenSensitivity: 'balanced',
        screenThresholdPorn: 0.50,
        screenThresholdHentai: 0.50,
        screenThresholdSexy: 0.60,
        screenThresholdCombined: 0.70,
        parentalForced: false,
        domainListSize: 1000,
      );

  @override
  void crateApiSimpleRecordExtensionInternalTab({
    required String browser,
    required String reporter,
    required bool isInternal,
  }) {
    internalTabCalls.add((
      browser: browser,
      reporter: reporter,
      isInternal: isInternal,
    ));
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _RecordingBridgeApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = _RecordingBridgeApi();
    try {
      RustLib.initMock(api: fakeApi);
    } catch (_) {}
  });

  setUp(() {
    WebBlockServer.clearConnectedBrowsersForTest();
    fakeApi.internalTabCalls.clear();
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    WebBlockServer.clearConnectedBrowsersForTest();
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(
      clearToken: true,
      requireAuth: Platform.isAndroid,
    );
  });

  test(
    'GRAY-W1 Dart: web_block_server repassa internalTab ao bridge e ignora browser/reporter vazios ou > 24 chars',
    () async {
      final started = await WebBlockServer.start(port: 0, requireAuth: false);
      expect(started, isTrue);
      final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

      Future<void> getStatus(String query) async {
        final req = await client.getUrl(Uri.parse('$baseUrl/api/status?$query'));
        final res = await req.close();
        expect(res.statusCode, HttpStatus.ok);
        await res.drain<void>();
      }

      // 1. Aviso válido -> chama repasse com browser normalizado
      await getStatus('browser=Edge&ver=1.2.0&reporter=rep_edge_1&internalTab=1');
      expect(
        fakeApi.internalTabCalls,
        [(browser: 'edge', reporter: 'rep_edge_1', isInternal: true)],
      );
      expect(WebBlockServer.isBrowserInternalTabActive('edge'), isTrue);

      // 2. Limite exato de 24 caracteres é aceito
      fakeApi.internalTabCalls.clear();
      final b24 = 'b' * 24;
      final r24 = 'r' * 24;
      await getStatus('browser=$b24&ver=1.2.0&reporter=$r24&internalTab=1');
      expect(
        fakeApi.internalTabCalls,
        [(browser: b24, reporter: r24, isInternal: true)],
      );

      // 3. Browser vazio ou > 24 caracteres -> ignorado
      fakeApi.internalTabCalls.clear();
      final b25 = 'b' * 25;
      await getStatus('browser=&ver=1.2.0&reporter=rep1&internalTab=1');
      await getStatus('browser=$b25&ver=1.2.0&reporter=rep1&internalTab=1');
      expect(fakeApi.internalTabCalls, isEmpty);
      expect(WebBlockServer.isBrowserInternalTabActive(b25), isFalse);

      // 4. Reporter vazio ou > 24 caracteres -> ignorado
      fakeApi.internalTabCalls.clear();
      final r25 = 'r' * 25;
      await getStatus('browser=firefox&ver=1.2.0&reporter=&internalTab=1');
      await getStatus('browser=firefox&ver=1.2.0&internalTab=1');
      await getStatus('browser=firefox&ver=1.2.0&reporter=$r25&internalTab=1');
      expect(
        fakeApi.internalTabCalls,
        isEmpty,
        reason: 'reporter vazio ou > 24 chars nao deve ser repassado ao Rust',
      );
      expect(
        WebBlockServer.isBrowserInternalTabActive('firefox'),
        isFalse,
        reason: 'reporter vazio ou > 24 chars nao deve ativar internalTab',
      );
    },
  );
}
