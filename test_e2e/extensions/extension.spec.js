const { test, expect, chromium } = require('@playwright/test');
const path = require('node:path');
const fs = require('node:fs');
const http = require('node:http');

const pathToExtension = path.resolve(__dirname, '../../chronos_extension');
const fixtureYoutubeHtml = fs.readFileSync(path.join(__dirname, 'fixtures/youtube.html'), 'utf8');

let mockServer = null;
let mockServerPort = 4545;

test.beforeAll(async () => {
  // Garantir servidor falso respondendo como web_block_server caso a porta 4545 não esteja ocupada
  try {
    mockServer = http.createServer((req, res) => {
      const url = new URL(req.url, `http://127.0.0.1:${mockServerPort}`);
      if (url.pathname === '/api/status') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
          sites: [
            {
              entityId: 'site_bloqueado_teste',
              displayName: 'Site Bloqueado Teste',
              pattern: 'site-bloqueado-teste.com',
              isBlocked: true,
              remainingSeconds: 0,
              targetType: 'SITE',
            },
          ],
          antiCheatActive: false,
          isConnected: true,
          revision: 1,
        }));
      } else if (url.pathname === '/api/check') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({
          blocked: true,
          isBlocked: true,
          reason: 'Bloqueado por regra de foco',
        }));
      } else if (url.pathname === '/blocked') {
        res.writeHead(200, { 'Content-Type': 'text/html' });
        res.end('<!DOCTYPE html><html><body><h1>Página Bloqueada pelo Chronos</h1></body></html>');
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise((resolve) => {
      mockServer.once('error', (err) => {
        if (err.code === 'EADDRINUSE') {
          // Já existe um daemon/servidor rodando na porta 4545
          mockServer = null;
          resolve();
        } else {
          resolve();
        }
      });
      mockServer.listen(4545, '127.0.0.1', () => resolve());
    });
  } catch (_) {}
});

test.afterAll(async () => {
  if (mockServer) {
    try {
      mockServer.close();
    } catch (_) {}
  }
});

test.describe('Extensão Chronos - Playwright E2E', () => {
  let context;
  let extensionId;

  test.beforeEach(async () => {
    const userDataDir = path.resolve(__dirname, '../../build/test-envs/playwright-user-' + Date.now());
    if (!fs.existsSync(userDataDir)) {
      fs.mkdirSync(userDataDir, { recursive: true });
    }

    context = await chromium.launchPersistentContext(userDataDir, {
      headless: false,
      args: [
        '--headless=new',
        `--disable-extensions-except=${pathToExtension}`,
        `--load-extension=${pathToExtension}`,
      ],
    });

    let [background] = context.serviceWorkers();
    if (!background) {
      background = await context.waitForEvent('serviceworker', { timeout: 10000 }).catch(() => null);
    }

    if (background) {
      extensionId = background.url().split('/')[2];
      await background.evaluate(async () => {
        const origFetch = globalThis.fetch;
        globalThis.fetch = async (url, opts) => {
          if (String(url).includes('/api/status')) {
            return new Response(JSON.stringify({
              sites: [{
                entityId: 'site_bloqueado_teste',
                displayName: 'Site Bloqueado Teste',
                pattern: 'site-bloqueado-teste.com',
                isBlocked: true,
                remainingSeconds: 0,
              }],
              antiCheatActive: false,
              isConnected: true,
              revision: 1,
            }), { status: 200, headers: { 'Content-Type': 'application/json' } });
          }
          return origFetch(url, opts);
        };
        if (typeof syncWithChronos === 'function') {
          await syncWithChronos();
        }
      });
    } else {
      // Fallback: abrir página de extensões para obter ID se necessário
      const page = await context.newPage();
      await page.goto('chrome://extensions');
      // No Chromium novo, a URL da extensão pode ser descoberta inspecionando o target
      const targets = context.serviceWorkers();
      if (targets.length > 0) {
        extensionId = targets[0].url().split('/')[2];
      }
      await page.close();
    }
  });

  test.afterEach(async () => {
    if (context) {
      await context.close();
    }
  });

  test('1. Popup abre e mostra o estado do Chronos', async () => {
    expect(extensionId).toBeDefined();
    expect(extensionId).not.toBe('');
    const page = await context.newPage();
    await page.goto(`chrome-extension://${extensionId}/popup.html`);

    // Verifica que o popup renderizou os elementos principais
    await expect(page.locator('body')).toBeVisible();
    const headerTitle = page.locator('.logo-title');
    await expect(headerTitle).toContainText('Chronos');

    // Verifica abas do popup (DETOX GLOBAL / YOUTUBE)
    await expect(page.locator('.popup-tabs')).toBeVisible();
  });

  test('2. Content script injeta filtros/HUD no YouTube (fixture offline)', async () => {
    const page = await context.newPage();

    // Roteia requisições do YouTube para a fixture HTML local sem acessar a internet
    await page.route('https://www.youtube.com/**', (route) => {
      route.fulfill({
        status: 200,
        contentType: 'text/html',
        body: fixtureYoutubeHtml,
      });
    });

    await page.goto('https://www.youtube.com/watch?v=offline-test');

    // O content.js injeta a tag de estilo de foco anti-distração na página
    const filterStyle = page.locator('#chronos-focus-filters');
    await expect(filterStyle).toBeAttached({ timeout: 10000 });

    // No content.js atual, PAGE_HUD_ENABLED = false por design (substituído pela pílula do SO).
    // Portanto, o elemento #chronos-focus-hud não deve ser injetado na página.
    const hud = page.locator('#chronos-focus-hud');
    await expect(hud).toHaveCount(0);
  });

  test('3. Site bloqueado redireciona para a página de bloqueio', async () => {
    const page = await context.newPage();

    // Roteia o endpoint de bloqueio caso o servidor local não o atenda
    await page.route('**/blocked**', (route) => {
      route.fulfill({
        status: 200,
        contentType: 'text/html; charset=utf-8',
        body: '<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><h1>Página Bloqueada pelo Chronos</h1></body></html>',
      });
    });

    // Roteia o site de teste bloqueado
    await page.route('http://site-bloqueado-teste.com/**', (route) => {
      route.fulfill({
        status: 200,
        contentType: 'text/html',
        body: '<html><body>Site Inicial</body></html>',
      });
    });

    // Ao navegar para o site bloqueado, a extensão intercepta e redireciona para 127.0.0.1:4545/blocked
    // O Chrome pode abortar a navegação original com net::ERR_ABORTED durante o redirecionamento
    await page.goto('http://site-bloqueado-teste.com/').catch((err) => {
      if (!err.message.includes('ERR_ABORTED')) throw err;
    });

    // Exige o redirecionamento para a página de bloqueio com mensagem
    await expect.poll(() => page.url(), { timeout: 10000 }).toContain('127.0.0.1:4545/blocked');
    await expect(page.locator('h1')).toContainText('Página Bloqueada pelo Chronos');
  });
});
