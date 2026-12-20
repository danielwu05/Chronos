import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _ClassifyFakeRustApi extends FakeRustLibApi {
  final Map<String, List<String>?> cachedVideos;
  final List<String> requestedVideoIds = [];

  _ClassifyFakeRustApi(this.cachedVideos);

  @override
  List<String>? crateApiYoutubeClassifyYoutubeCachedOrSpawn({
    required String videoId,
  }) {
    requestedVideoIds.add(videoId);
    if (!cachedVideos.containsKey(videoId)) return null;
    return cachedVideos[videoId];
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _ClassifyFakeRustApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUpAll(() {
    fakeApi = _ClassifyFakeRustApi({
      'EduVid12345': ['educacional'],
      'GameVid1234': [],
    });
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
    fakeApi.requestedVideoIds.clear();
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

  Future<Map<String, dynamic>> postClassify(
    String baseUrl,
    Map<String, dynamic> payload,
  ) async {
    final req = await client.postUrl(Uri.parse('$baseUrl/api/youtube/classify'));
    req.headers.contentType = ContentType.json;
    req.write(jsonEncode(payload));
    final res = await req.close();
    expect(res.statusCode, HttpStatus.ok);
    final body = await utf8.decoder.bind(res).join();
    return jsonDecode(body) as Map<String, dynamic>;
  }

  test('POST /api/youtube/classify retorna known:true + tipo para vídeo permitido', () async {
    final started = await WebBlockServer.start(port: 0, requireAuth: false);
    expect(started, isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final data = await postClassify(baseUrl, {
      'items': [
        {'id': 'card_edu', 'videoId': 'EduVid12345'},
        {'id': 'card_game', 'videoId': 'GameVid1234'},
        {'id': 'card_miss', 'videoId': 'MissVid1234'},
        {'id': 'card_bad', 'videoId': 'bad'},
      ],
    });

    expect(data['success'], isTrue);
    final results = (data['results'] as List).cast<Map<String, dynamic>>();
    expect(results.length, 3, reason: 'IDs inválidos devem ser ignorados como no Rust');

    expect(results[0], {
      'id': 'card_edu',
      'types': ['educacional'],
      'known': true,
    });
    expect(results[1], {
      'id': 'card_game',
      'types': <dynamic>[],
      'known': true,
    });
    expect(results[2], {
      'id': 'card_miss',
      'types': <dynamic>[],
      'known': false,
    });

    expect(
      fakeApi.requestedVideoIds,
      ['EduVid12345', 'GameVid1234', 'MissVid1234'],
    );
  });

  test('POST /api/youtube/classify limita lote a 80 itens como no contrato Rust', () async {
    final started = await WebBlockServer.start(port: 0, requireAuth: false);
    expect(started, isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final items = List.generate(
      90,
      (i) => {
        'id': 'c$i',
        'videoId': 'Vid_${i.toString().padLeft(7, '0')}',
      },
    );

    final data = await postClassify(baseUrl, {'items': items});
    expect(data['success'], isTrue);
    final results = data['results'] as List;
    expect(results.length, 80);
  });
}
