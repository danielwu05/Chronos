import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/services/web_block_server.dart';
import 'package:chronos_app/src/rust/api/simple.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

class _PillRoutesFakeRustApi extends FakeRustLibApi {
  bool autoHideFullscreen = true;
  bool hideWhenAppOpen = false;
  String? failWithMessage;
  final List<bool> appVisibleCalls = [];

  @override
  bool crateApiSimpleGetDesktopPillAutoHideFullscreen() => autoHideFullscreen;

  @override
  Future<ActionFeedback> crateApiSimpleSetDesktopPillAutoHideFullscreen({
    required bool enabled,
  }) async {
    if (failWithMessage != null) {
      return ActionFeedback(success: false, message: failWithMessage!);
    }
    autoHideFullscreen = enabled;
    return const ActionFeedback(success: true, message: '');
  }

  @override
  bool crateApiSimpleGetDesktopPillHideWhenAppOpen() => hideWhenAppOpen;

  @override
  Future<ActionFeedback> crateApiSimpleSetDesktopPillHideWhenAppOpen({
    required bool enabled,
  }) async {
    if (failWithMessage != null) {
      return ActionFeedback(success: false, message: failWithMessage!);
    }
    hideWhenAppOpen = enabled;
    return const ActionFeedback(success: true, message: '');
  }

  @override
  void crateApiSimpleSetDesktopPillAppVisible({required bool visible}) {
    appVisibleCalls.add(visible);
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late _PillRoutesFakeRustApi fakeApi;
  late HttpClient client;
  HttpOverrides? prevOverrides;

  setUp(() {
    fakeApi = _PillRoutesFakeRustApi();
    RustLib.initMock(api: fakeApi);
    prevOverrides = HttpOverrides.current;
    HttpOverrides.global = null;
    client = HttpClient();
  });

  tearDown(() async {
    client.close(force: true);
    HttpOverrides.global = prevOverrides;
    await WebBlockServer.stop();
    WebBlockServer.configureAuth(clearToken: true, requireAuth: Platform.isAndroid);
    RustLib.dispose();
  });

  Future<({int status, Map<String, dynamic> body})> sendRequest(
    String method,
    String url, {
    String? rawBody,
  }) async {
    final req = await client.openUrl(method, Uri.parse(url));
    if (rawBody != null) {
      req.headers.contentType = ContentType.json;
      req.write(rawBody);
    }
    final res = await req.close();
    final text = await utf8.decoder.bind(res).join();
    return (status: res.statusCode, body: jsonDecode(text) as Map<String, dynamic>);
  }

  test('GET and POST /api/pill/settings match local_api.rs contract', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final initial = await sendRequest('GET', '$baseUrl/api/pill/settings');
    expect(initial.status, HttpStatus.ok);
    expect(initial.body, {
      'success': true,
      'autoHideFullscreen': true,
      'hideWhenAppOpen': false,
    });

    final offCamel = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: jsonEncode({'autoHideFullscreen': false}),
    );
    expect(offCamel.status, HttpStatus.ok);
    expect(offCamel.body['success'], isTrue);
    expect(offCamel.body['autoHideFullscreen'], isFalse);
    expect(offCamel.body['hideWhenAppOpen'], isFalse);
    expect(fakeApi.autoHideFullscreen, isFalse);

    final onSnake = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: jsonEncode({'auto_hide_fullscreen': true}),
    );
    expect(onSnake.status, HttpStatus.ok);
    expect(onSnake.body['autoHideFullscreen'], isTrue);
    expect(fakeApi.autoHideFullscreen, isTrue);

    final appOn = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: jsonEncode({'hideWhenAppOpen': true}),
    );
    expect(appOn.status, HttpStatus.ok);
    expect(appOn.body['hideWhenAppOpen'], isTrue);
    expect(fakeApi.hideWhenAppOpen, isTrue);

    final appOff = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: jsonEncode({'hide_when_app_open': false}),
    );
    expect(appOff.status, HttpStatus.ok);
    expect(appOff.body['hideWhenAppOpen'], isFalse);
    expect(fakeApi.hideWhenAppOpen, isFalse);

    fakeApi.failWithMessage = 'db locked';
    final failed = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: jsonEncode({'hideWhenAppOpen': true}),
    );
    expect(failed.status, HttpStatus.ok);
    expect(failed.body['success'], isFalse);
    expect(failed.body['message'], 'db locked');
    expect(failed.body['autoHideFullscreen'], isTrue);
    expect(failed.body['hideWhenAppOpen'], isFalse);
    fakeApi.failWithMessage = null;

    final invalidJson = await sendRequest(
      'POST',
      '$baseUrl/api/pill/settings',
      rawBody: 'not-json',
    );
    expect(invalidJson.status, HttpStatus.badRequest);
    expect(invalidJson.body['success'], isFalse);
    expect(invalidJson.body['error'], 'Invalid JSON');

    final wrongMethod = await sendRequest('PUT', '$baseUrl/api/pill/settings');
    expect(wrongMethod.status, HttpStatus.methodNotAllowed);
    expect(wrongMethod.body['success'], isFalse);
  });

  test('POST /api/pill/app-visible validates payload and updates FRB heartbeat', () async {
    expect(await WebBlockServer.start(port: 0, requireAuth: false), isTrue);
    final baseUrl = 'http://127.0.0.1:${WebBlockServer.port}';

    final wrongMethod = await sendRequest('GET', '$baseUrl/api/pill/app-visible');
    expect(wrongMethod.status, HttpStatus.methodNotAllowed);
    expect(wrongMethod.body['success'], isFalse);
    expect(wrongMethod.body['error'], 'Method Not Allowed');

    final visTrue = await sendRequest(
      'POST',
      '$baseUrl/api/pill/app-visible',
      rawBody: jsonEncode({'visible': true}),
    );
    expect(visTrue.status, HttpStatus.ok);
    expect(visTrue.body, {'success': true, 'visible': true});

    final visFalse = await sendRequest(
      'POST',
      '$baseUrl/api/pill/app-visible',
      rawBody: jsonEncode({'visible': false}),
    );
    expect(visFalse.status, HttpStatus.ok);
    expect(visFalse.body, {'success': true, 'visible': false});
    expect(fakeApi.appVisibleCalls, [true, false]);

    for (final bad in ['{}', '{"visible":"yes"}', 'not-json']) {
      final res = await sendRequest(
        'POST',
        '$baseUrl/api/pill/app-visible',
        rawBody: bad,
      );
      expect(res.status, HttpStatus.badRequest);
      expect(res.body['success'], isFalse);
      expect(res.body['error'], 'Invalid JSON');
    }
  });
}
