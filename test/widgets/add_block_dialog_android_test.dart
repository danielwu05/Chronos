import 'dart:convert';

import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/src/rust/frb_generated.dart';
import 'package:chronos_app/theme/chronos_styles.dart';
import 'package:chronos_app/widgets/add_block_dialog.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../support/fake_rust_api.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(AndroidPlatformServices.channelName);
  // Valid 1x1 transparent PNG bytes.
  final tinyPng = Uint8List.fromList(const [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
    0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
    0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
    0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
  ]);

  late FakeRustLibApi fakeApi;
  late List<MethodCall> recordedCalls;

  setUpAll(() {
    fakeApi = FakeRustLibApi();
    RustLib.initMock(api: fakeApi);
  });

  setUp(() {
    recordedCalls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      recordedCalls.add(call);
      if (call.method == 'getInstalledApps') {
        return [
          {
            'name': 'Instagram',
            'packageName': 'com.instagram.android',
            'icon': tinyPng,
          },
          {
            'name': 'YouTube',
            'packageName': 'com.google.android.youtube',
            'icon': tinyPng,
          },
        ];
      }
      return null;
    });
  });

  tearDown(() {
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  testWidgets('AddBlockDialog no Android carrega apps via getInstalledApps, exibe ícones PNG e salva nome do pacote', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    tester.view.physicalSize = const Size(480, 960);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    BlockConfigResult? result;

    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: Builder(
            builder: (context) => Center(
              child: FilledButton(
                onPressed: () async {
                  result = await AddBlockDialog.show(
                    context,
                    isAndroidOverride: true,
                    androidPlatformOverride: AndroidPlatformServices(),
                  );
                },
                child: const Text('Abrir'),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.text('Abrir'));
    await tester.pumpAndSettle();

    // Deve consultar getInstalledApps no canal Android e não os .desktop do Linux
    expect(recordedCalls.any((c) => c.method == 'getInstalledApps'), isTrue);
    expect(find.text('Instagram'), findsOneWidget);
    expect(find.text('com.instagram.android'), findsOneWidget);
    expect(find.text('YouTube'), findsOneWidget);
    expect(find.text('com.google.android.youtube'), findsOneWidget);
    expect(find.text('Firefox'), findsNothing);
    expect(find.byType(Image), findsNWidgets(2));

    // Seleciona Instagram, avança e salva
    await tester.tap(find.text('Instagram'));
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.avancarTempoDeTelaRegras));
    await tester.tap(find.text(tr.avancarTempoDeTelaRegras));
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.text(tr.salvarGrupoDeFoco));
    await tester.tap(find.text(tr.salvarGrupoDeFoco));
    await tester.pumpAndSettle();

    expect(result, isNotNull);
    final decoded = jsonDecode(result!.pattern) as Map<String, dynamic>;
    final apps = decoded['apps'] as List<dynamic>;
    expect(apps, hasLength(1));
    expect(apps.single['name'], 'Instagram');
    expect(apps.single['exec'], 'com.instagram.android');
  });

  testWidgets('A-9: AddBlockDialog carrega ícones sob demanda com getAppIcon quando getInstalledApps não inclui ícones', (tester) async {
    final prevOnError = FlutterError.onError;
    FlutterError.onError = (details) {
      if (details.exceptionAsString().contains('ListTile background color')) return;
      prevOnError?.call(details);
    };
    addTearDown(() => FlutterError.onError = prevOnError);

    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      recordedCalls.add(call);
      if (call.method == 'getInstalledApps') {
        // Retorna apps sem bytes de ícone pré-carregados (comportamento da A6c)
        return [
          {
            'name': 'WhatsApp',
            'packageName': 'com.whatsapp',
            'icon': null,
          },
        ];
      }
      if (call.method == 'getAppIcon') {
        return tinyPng;
      }
      return null;
    });

    tester.view.physicalSize = const Size(480, 960);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        locale: const Locale('pt'),
        theme: styleSpecFor(ChronosStyleId.minimalSlate).toThemeData(Brightness.light),
        home: Scaffold(
          body: Builder(
            builder: (context) => Center(
              child: FilledButton(
                onPressed: () async {
                  await AddBlockDialog.show(
                    context,
                    isAndroidOverride: true,
                    androidPlatformOverride: AndroidPlatformServices(),
                  );
                },
                child: const Text('Abrir'),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.tap(find.text('Abrir'));
    await tester.pumpAndSettle();

    expect(find.text('WhatsApp'), findsOneWidget);
    // Deve ter chamado getAppIcon para com.whatsapp
    expect(
      recordedCalls.any((c) => c.method == 'getAppIcon' && (c.arguments as Map)['packageName'] == 'com.whatsapp'),
      isTrue,
    );
    // E deve exibir a imagem do ícone após carregar
    expect(find.byType(Image), findsOneWidget);
  });
}
