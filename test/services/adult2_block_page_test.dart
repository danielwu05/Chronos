import 'package:chronos_app/services/web_block_server.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('ADULT-2 WebBlockServer /blocked HTML', () {
    test('adult_filter with customReason renders adult template without launcher text', () {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'Conteúdo adulto',
        entityId: 'adult_filter',
        site: 'www.sexooops.com',
        originalUrl: 'https://www.sexooops.com/',
        dailyQuotaText: 'Filtro +18 (sites adultos)',
        emergencyTokens: 2,
        customReason: 'Conteúdo adulto bloqueado',
        isAndroid: false,
      );

      expect(html, contains('Filtro de Conteúdo Adulto'));
      expect(html, contains('Conteúdo Adulto Bloqueado'));
      expect(html, contains('<title>Conteúdo Adulto Bloqueado - Chronos</title>'));
      expect(
        html,
        contains(
          'Esta página foi bloqueada pelo filtro de conteúdo adulto: <strong>Conteúdo adulto bloqueado</strong>.',
        ),
      );
      final htmlBeforeScript = html.split('<script>').first;
      expect(htmlBeforeScript.toLowerCase(), isNot(contains('jogo')));
      expect(htmlBeforeScript.toLowerCase(), isNot(contains('launcher')));
      expect(html, contains('const isLauncherBlock = false;'));
      expect(html, contains('Tokens de emergência não liberam conteúdo adulto.'));
    });

    test('adult_filter with empty customReason falls back to Conteúdo adulto', () {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'Conteúdo adulto',
        entityId: 'adult_filter',
        site: 'www.sexooops.com',
        originalUrl: 'https://www.sexooops.com/',
        dailyQuotaText: 'Filtro +18 (sites adultos)',
        emergencyTokens: 2,
        customReason: '',
        isAndroid: false,
      );

      expect(html, contains('Filtro de Conteúdo Adulto'));
      expect(html, contains('Conteúdo Adulto Bloqueado'));
      expect(
        html,
        contains(
          'Esta página foi bloqueada pelo filtro de conteúdo adulto: <strong>Conteúdo adulto</strong>.',
        ),
      );
    });

    test('adult_filter escapes HTML in customReason', () {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'Conteúdo adulto',
        entityId: 'adult_filter',
        site: 'www.sexooops.com',
        originalUrl: 'https://www.sexooops.com/',
        dailyQuotaText: 'Filtro +18 (sites adultos)',
        emergencyTokens: 2,
        customReason: '<script>alert(1)</script>',
        isAndroid: false,
      );

      expect(html, contains('&lt;script&gt;alert(1)&lt;/script&gt;'));
      expect(html, isNot(contains('<script>alert(1)</script>')));
    });

    test('regression: launcher_filter with reason keeps Conteúdo de Jogo Bloqueado', () {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'Steam',
        entityId: 'launcher_filter',
        site: 'store.steampowered.com',
        originalUrl: 'https://store.steampowered.com/app/123',
        dailyQuotaText: 'Filtro de Conteúdo (Steam API / Launchers)',
        emergencyTokens: 0,
        customReason: 'Tag bloqueada: RPG',
        isAndroid: false,
      );

      expect(html, contains('Filtro de Jogos &amp; Launchers'));
      expect(html, contains('Conteúdo de Jogo Bloqueado'));
      expect(html, contains('<strong>Tag bloqueada: RPG</strong>'));
    });

    test('regression: filter_guard keeps filter guard template', () {
      final html = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'YouTube',
        entityId: 'filter_guard',
        site: 'youtube.com',
        originalUrl: 'https://www.youtube.com/',
        dailyQuotaText: 'Filtro sem suporte neste navegador',
        emergencyTokens: 0,
        customReason: 'filter_unsupported',
        isAndroid: false,
      );

      expect(html, contains('Filtro sem suporte neste navegador'));
      expect(html, contains('O filtro do YouTube está ligado'));
      expect(html, contains('<title>Filtro Sem Suporte Neste Navegador - Chronos</title>'));
      expect(html, isNot(contains('Conteúdo de Jogo Bloqueado')));
      expect(html, isNot(contains('Conteúdo Adulto Bloqueado')));
    });

    test('regression: regular site rule keeps Site Indisponível, Bloqueio Total and Limite de Tempo Esgotado', () {
      final quotaHtml = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'youtube.com',
        entityId: 'youtube',
        site: 'youtube.com',
        originalUrl: 'https://www.youtube.com/',
        dailyQuotaText: '30m',
        emergencyTokens: 1,
        customReason: '',
        isCompletelyBlocked: false,
        isAndroid: false,
      );

      expect(quotaHtml, contains('Limite de Tempo Esgotado'));
      expect(quotaHtml, contains('Site Indisponível'));
      expect(quotaHtml, contains('<title>Site Indisponível - Chronos</title>'));

      final blockedHtml = WebBlockServer.generateBlockedHtmlForTest(
        displayName: 'reddit.com',
        entityId: 'reddit',
        site: 'reddit.com',
        originalUrl: 'https://www.reddit.com/',
        dailyQuotaText: '0m',
        emergencyTokens: 0,
        customReason: '',
        isCompletelyBlocked: true,
        isAndroid: false,
      );

      expect(blockedHtml, contains('Bloqueio Total'));
      expect(blockedHtml, contains('Site Indisponível'));
    });

    test('adult_filter renders +18 template for both isAndroid true and false', () {
      for (final isAndroid in [true, false]) {
        final html = WebBlockServer.generateBlockedHtmlForTest(
          displayName: 'Conteúdo adulto',
          entityId: 'adult_filter',
          site: 'www.sexooops.com',
          originalUrl: 'https://www.sexooops.com/',
          dailyQuotaText: 'Filtro +18 (sites adultos)',
          emergencyTokens: 2,
          customReason: 'Conteúdo adulto bloqueado',
          isAndroid: isAndroid,
        );

        expect(html, contains('Filtro de Conteúdo Adulto'));
        expect(html, contains('Conteúdo Adulto Bloqueado'));
        expect(html, isNot(contains('Conteúdo de Jogo Bloqueado')));
      }
    });
  });
}
