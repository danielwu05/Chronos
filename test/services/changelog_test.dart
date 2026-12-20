// CHANGELOG-TAB (pedido do usuário 12/12; fazer já, 14/12): aba "Novidades" com as mensagens de commit por versão.
import 'dart:convert';
import 'dart:io';

import 'package:chronos_app/l10n/app_localizations.dart';
import 'package:chronos_app/screens/changelog_screen.dart';
import 'package:chronos_app/services/changelog.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

String _json(List<Map<String, Object?>> versions) => jsonEncode({'versions': versions});

Map<String, Object?> _v(String v, String date, List<Map<String, String>> commits) =>
    {'version': v, 'date': date, 'commits': commits};

Widget _app(Widget child, {Size size = const Size(390, 760)}) => MediaQuery(
      data: MediaQueryData(size: size),
      child: MaterialApp(
        locale: const Locale('pt'),
        localizationsDelegates: AppLocalizations.localizationsDelegates,
        supportedLocales: AppLocalizations.supportedLocales,
        home: child,
      ),
    );

void main() {
  group('parseChangelog', () {
    test('3 versões → mais nova primeiro (ordem semântica, não de texto)', () {
      final list = parseChangelog(_json([
        _v('1.2.0', '2026-11-01', [{'subject': 'a', 'body': ''}]),
        _v('1.10.0', '2026-12-10', [{'subject': 'c', 'body': ''}]),
        _v('1.3.0', '2026-12-01', [{'subject': 'b', 'body': ''}]),
      ]));
      expect(list.map((e) => e.version).toList(), ['1.10.0', '1.3.0', '1.2.0']);
    });

    test('versão de desenvolvimento fica no topo', () {
      final list = parseChangelog(_json([
        _v('1.3.0', '2026-12-01', [{'subject': 'b', 'body': ''}]),
        _v('0.0.0-dev', '2026-12-14', [{'subject': 'wip', 'body': ''}]),
      ]));
      expect(list.first.version, '0.0.0-dev');
      expect(list.first.isDev, isTrue);
    });

    test('pré-release -rc.N ordena abaixo da versão final correspondente', () {
      final list = parseChangelog(_json([
        _v('1.3.0', '2026-12-01', [{'subject': 'a', 'body': ''}]),
        _v('1.3.1-rc.1', '2026-12-18', [{'subject': 'rc1', 'body': ''}]),
        _v('1.3.1-rc.2', '2026-12-19', [{'subject': 'rc2', 'body': ''}]),
        _v('1.3.1', '2026-12-20', [{'subject': 'final', 'body': ''}]),
        _v('1.3.10', '2026-12-21', [{'subject': 'ten', 'body': ''}]),
      ]));
      expect(
        list.map((e) => e.version).toList(),
        ['1.3.10', '1.3.1', '1.3.1-rc.2', '1.3.1-rc.1', '1.3.0'],
      );
      expect(compareChangelogVersions('1.3.1-rc.1', '1.3.1'), lessThan(0));
      expect(compareChangelogVersions('1.3.1-rc.1', '1.3.0'), greaterThan(0));
      expect(compareChangelogVersions('1.3.1-rc.2', '1.3.1-rc.10'), lessThan(0));
    });

    test('filtra "Release vX.Y.Z" e linhas Co-Authored-By (também se o JSON vier sem filtro)', () {
      final list = parseChangelog(_json([
        _v('1.3.0', '2026-12-01', [
          {'subject': 'Release v1.3.0', 'body': ''},
          {'subject': 'feat: x', 'body': 'linha 1\n\nCo-Authored-By: Alguém <a@b.c>\nco-authored-by: Outro <o@p.q>'},
        ]),
      ]));
      expect(list.single.commits.length, 1);
      expect(list.single.commits.single.subject, 'feat: x');
      expect(list.single.commits.single.body, 'linha 1');
    });

    test('versão sem commits (só o de release) some da lista', () {
      final list = parseChangelog(_json([
        _v('1.2.1', '2026-11-20', [{'subject': 'Release v1.2.1', 'body': ''}]),
        _v('1.3.0', '2026-12-01', [{'subject': 'feat', 'body': ''}]),
      ]));
      expect(list.map((e) => e.version), ['1.3.0']);
    });

    for (final bad in <String?>[null, '', '   ', '{', '[]', '{"versions": 3}', '{"versions": [{"version": 5}]}', 'null']) {
      test('JSON ausente/vazio/corrompido ($bad) → lista vazia sem exceção', () {
        expect(parseChangelog(bad), isEmpty);
      });
    }

    test('item inválido no meio não derruba os válidos', () {
      final list = parseChangelog(jsonEncode({
        'versions': [
          {'version': '1.3.0', 'date': '2026-12-01', 'commits': [{'subject': 'ok'}, 7, {'body': 'sem assunto'}]},
          'lixo',
          {'date': 'sem versão'},
        ]
      }));
      expect(list.single.commits.map((c) => c.subject), ['ok']);
    });
  });

  group('aviso pós-atualização (ChangelogSeenStore)', () {
    late Directory dir;
    setUp(() => dir = Directory.systemTemp.createTempSync('chronos_changelog_'));
    tearDown(() => dir.deleteSync(recursive: true));

    test('instalação nova: sem aviso (não marca o primeiro uso como atualização)', () async {
      final s = ChangelogSeenStore(dir);
      expect(await s.shouldNotify('1.3.0'), isFalse);
    });

    test('depois de atualizar: aviso 1x; some depois de aberto; volta só na próxima versão', () async {
      final s = ChangelogSeenStore(dir);
      await s.markSeen('1.2.1');
      expect(await s.shouldNotify('1.3.0'), isTrue);
      expect(await s.shouldNotify('1.3.0'), isTrue, reason: 'só some depois de abrir');
      await s.markSeen('1.3.0');
      expect(await s.shouldNotify('1.3.0'), isFalse);
      expect(await ChangelogSeenStore(dir).shouldNotify('1.3.0'), isFalse, reason: 'persiste entre aberturas');
      expect(await s.shouldNotify('1.3.1'), isTrue);
    });

    test('build dev nunca avisa', () async {
      final s = ChangelogSeenStore(dir);
      await s.markSeen('1.2.1');
      expect(await s.shouldNotify('0.0.0-dev'), isFalse);
    });

    test('arquivo de marca corrompido → trata como instalação nova (sem aviso, sem exceção)', () async {
      File('${dir.path}/${ChangelogSeenStore.fileName}').writeAsBytesSync([0xff, 0xfe, 0x00]);
      expect(await ChangelogSeenStore(dir).shouldNotify('1.3.0'), isFalse);
    });

    test('voltar para versão antiga (downgrade) não avisa', () async {
      final s = ChangelogSeenStore(dir);
      await s.markSeen('1.3.0');
      expect(await s.shouldNotify('1.2.1'), isFalse);
    });
  });

  group('ChangelogScreen', () {
    final longBody = List.generate(60, (i) => '- item $i com **markdown** e `código` bem comprido para quebrar a linha').join('\n');
    final data = parseChangelog(_json([
      _v('1.3.0', '2026-12-01', [{'subject': 'feat: tela nova', 'body': longBody}]),
      _v('1.2.1', '2026-11-20', [{'subject': 'fix(linux): GLib', 'body': ''}]),
      _v('1.2.0', '2026-11-10', [{'subject': 'feat: antigo', 'body': ''}]),
    ]));

    for (final size in const [Size(320, 640), Size(1280, 800)]) {
      testWidgets('3 versões, atual destacada, corpo longo rola sem estourar ($size)', (tester) async {
        await tester.binding.setSurfaceSize(size);
        addTearDown(() => tester.binding.setSurfaceSize(null));
        await tester.pumpWidget(_app(ChangelogScreen(entries: data, currentVersion: '1.2.1'), size: size));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        expect(find.textContaining('v1.3.0'), findsOneWidget);
        expect(find.byKey(const ValueKey('changelog-current-1.3.0')), findsNothing);
        await tester.scrollUntilVisible(find.byKey(const ValueKey('changelog-current-1.2.1')), 300,
            scrollable: find.byType(Scrollable).first);
        expect(find.byKey(const ValueKey('changelog-current-1.2.1')), findsOneWidget);
        await tester.scrollUntilVisible(find.textContaining('v1.2.0'), 300, scrollable: find.byType(Scrollable).first);
        expect(tester.takeException(), isNull);
        expect(find.textContaining('v1.2.0'), findsOneWidget);
      });
    }

    testWidgets('lista vazia → "Sem novidades"', (tester) async {
      await tester.pumpWidget(_app(const ChangelogScreen(entries: [], currentVersion: '1.3.0')));
      await tester.pumpAndSettle();
      expect(find.text('Sem novidades'), findsOneWidget);
    });

    testWidgets('build dev → rótulo "versão de desenvolvimento"', (tester) async {
      final dev = parseChangelog(_json([_v('0.0.0-dev', '2026-12-14', [{'subject': 'wip', 'body': ''}])]));
      await tester.pumpWidget(_app(ChangelogScreen(entries: dev, currentVersion: '0.0.0-dev')));
      await tester.pumpAndSettle();
      expect(find.textContaining('Versão de desenvolvimento'), findsOneWidget);
    });
  });
}
