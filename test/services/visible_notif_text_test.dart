import 'package:chronos_app/platform/android_platform_services.dart';
import 'package:chronos_app/platform/platform_services.dart';
import 'package:chronos_app/services/app_locale.dart';
import 'package:chronos_app/services/notification_service.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(AndroidPlatformServices.channelName);
  late List<MethodCall> calls;
  late NotificationService notif;

  setUp(() {
    calls = <MethodCall>[];
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, (MethodCall call) async {
      calls.add(call);
      if (call.method == 'sendNotification') return true;
      if (call.method == 'isDoNotDisturbOn') return false;
      return null;
    });
    setAppLanguageCode('pt-BR');
    PlatformServices.setTestOverride(AndroidPlatformServices());
    notif = NotificationService()..resetAll();
  });

  tearDown(() {
    setAppLanguageCode('en-US');
    PlatformServices.setTestOverride(null);
    NotificationService().resetAll();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  Map<String, dynamic> makeSession({
    required String entityId,
    required String displayName,
    required String detectedActivityLabel,
    String? detectedTargetName,
  }) {
    return {
      'entity_id': entityId,
      'display_name': displayName,
      'remaining_seconds': 3500,
      'daily_quota_seconds': 3600,
      'consumed_seconds': 100,
      'is_active_now': true,
      'is_blocked': false,
      'detected_activity_label': detectedActivityLabel,
      'detected_target_name': ?detectedTargetName,
    };
  }

  String lastBody() => (calls.last.arguments as Map)['body'] as String;

  test('janela visível sem foco mostra o site casado, não o rótulo interno', () async {
    notif.checkSession(makeSession(
      entityId: 'pessoal_pai',
      displayName: 'Pessoal Pai',
      detectedActivityLabel: "Sessão 'Pessoal Pai' visível na tela via 'wikipedia.org'",
    ));
    await pumpEventQueue();

    expect(calls, hasLength(1));
    expect(
      lastBody(),
      'O aplicativo "wikipedia.org" está sendo monitorado na sessão "Pessoal Pai".',
    );
  });

  test('foco em site (GROUP e SITE) mostra apenas o site casado', () async {
    notif.checkSession(makeSession(
      entityId: 'group_web',
      displayName: 'Trabalho',
      detectedActivityLabel: "Sessão 'Trabalho' ativa via web/palavra 'github.com'",
    ));
    notif.checkSession(makeSession(
      entityId: 'site_only',
      displayName: 'Leitura',
      detectedActivityLabel: "'Leitura' ativo via 'arxiv.org'",
    ));
    await pumpEventQueue();

    expect(calls, hasLength(2));
    expect(
      (calls[0].arguments as Map)['body'],
      'O aplicativo "github.com" está sendo monitorado na sessão "Trabalho".',
    );
    expect(
      (calls[1].arguments as Map)['body'],
      'O aplicativo "arxiv.org" está sendo monitorado na sessão "Leitura".',
    );
  });

  test('foco em app e variantes de app mostram apenas o nome do app', () async {
    notif.checkSession(makeSession(
      entityId: 'app_focus',
      displayName: 'Chat',
      detectedActivityLabel: "App 'Discord' em foco",
    ));
    notif.checkSession(makeSession(
      entityId: 'app_window',
      displayName: 'Work',
      detectedActivityLabel: "App 'Slack' com janela aberta",
    ));
    notif.checkSession(makeSession(
      entityId: 'app_bg',
      displayName: 'Audio',
      detectedActivityLabel: "App 'Spotify' em 2º plano",
    ));
    notif.checkSession(makeSession(
      entityId: 'app_browser',
      displayName: 'Video',
      detectedActivityLabel: "App 'YouTube' no navegador",
    ));
    notif.checkSession(makeSession(
      entityId: 'game_focus',
      displayName: 'Jogos',
      detectedActivityLabel: "Jogo 'Hades' em foco",
    ));
    await pumpEventQueue();

    expect(calls, hasLength(5));
    expect((calls[0].arguments as Map)['body'], contains('"Discord"'));
    expect((calls[1].arguments as Map)['body'], contains('"Slack"'));
    expect((calls[2].arguments as Map)['body'], contains('"Spotify"'));
    expect((calls[3].arguments as Map)['body'], contains('"YouTube"'));
    expect((calls[4].arguments as Map)['body'], contains('"Hades"'));
  });

  test('mídia em reprodução mostra o título/alvo em vez do rótulo interno', () async {
    notif.checkSession(makeSession(
      entityId: 'media_group',
      displayName: 'Mídia',
      detectedActivityLabel: "Sessão 'Mídia' em reprodução: Lo-fi Beats",
    ));
    notif.checkSession(makeSession(
      entityId: 'media_app',
      displayName: 'Player',
      detectedActivityLabel: 'Tocando em 2º plano: Podcast Ep 1',
    ));
    await pumpEventQueue();

    expect(calls, hasLength(2));
    expect(
      (calls[0].arguments as Map)['body'],
      'O aplicativo "Lo-fi Beats" está sendo monitorado na sessão "Mídia".',
    );
    expect(
      (calls[1].arguments as Map)['body'],
      'O aplicativo "Podcast Ep 1" está sendo monitorado na sessão "Player".',
    );
  });

  test('nome com aspas simples preserva o nome exato do alvo e da sessão', () async {
    notif.checkSession(makeSession(
      entityId: 'quoted_site',
      displayName: "Pessoal 'Pai'",
      detectedActivityLabel: "Sessão 'Pessoal 'Pai'' visível na tela via 'o'reilly.com'",
    ));
    notif.checkSession(makeSession(
      entityId: 'quoted_app',
      displayName: "Apps 'Casa'",
      detectedActivityLabel: "App 'Foo's App' em foco",
    ));
    notif.checkSession(makeSession(
      entityId: 'quoted_target_field',
      displayName: 'Leitura "Geral"',
      detectedActivityLabel: 'rótulo interno qualquer',
      detectedTargetName: "O'Reilly",
    ));
    await pumpEventQueue();

    expect(calls, hasLength(3));
    expect(
      (calls[0].arguments as Map)['body'],
      'O aplicativo "o\'reilly.com" está sendo monitorado na sessão "Pessoal \'Pai\'".',
    );
    expect(
      (calls[1].arguments as Map)['body'],
      'O aplicativo "Foo\'s App" está sendo monitorado na sessão "Apps \'Casa\'".',
    );
    expect(
      (calls[2].arguments as Map)['body'],
      'O aplicativo "O\'Reilly" está sendo monitorado na sessão "Leitura "Geral"".',
    );
  });

  test('Android passthrough mantém label limpo sem alteração', () async {
    notif.checkSession(makeSession(
      entityId: 'android_site',
      displayName: 'Pessoal',
      detectedActivityLabel: 'wikipedia.org',
    ));
    await pumpEventQueue();

    expect(calls, hasLength(1));
    expect(
      lastBody(),
      'O aplicativo "wikipedia.org" está sendo monitorado na sessão "Pessoal".',
    );
  });

  test('sessão sem alvo casado ou detected_target_name vazio não notifica', () async {
    notif.checkSession(makeSession(
      entityId: 'no_match_pt',
      displayName: 'Pessoal Pai',
      detectedActivityLabel: 'Nenhuma atividade detectada',
    ));
    notif.checkSession(makeSession(
      entityId: 'empty_target',
      displayName: 'Pessoal Pai',
      detectedActivityLabel: "Sessão 'Pessoal Pai' visível na tela via 'wikipedia.org'",
      detectedTargetName: '',
    ));
    notif.checkSession({
      'entity_id': 'no_match_active_null',
      'display_name': 'Pessoal Pai',
      'remaining_seconds': 3500,
      'daily_quota_seconds': 3600,
      'consumed_seconds': 100,
      'is_blocked': false,
      'detected_activity_label': 'Nenhuma atividade detectada',
    });
    notif.notifyAppStartedMonitoring(
      appName: '   ',
      sessionName: 'Pessoal Pai',
      sessionId: 'blank_app',
    );
    await pumpEventQueue();

    expect(calls, isEmpty);
  });
}
