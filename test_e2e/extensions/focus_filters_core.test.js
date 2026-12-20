const { test, describe } = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');

const core = require(path.resolve(__dirname, '../../chronos_extension/focus_filters_core.js'));

describe('Focus Filters Core Unit Tests', () => {
  test('normalizeFilters returns defaults on empty or undefined input', () => {
    const f = core.normalizeFilters();
    assert.equal(f.ytBlockShorts, false);
    assert.equal(f.ytBlockPlayables, false);
    assert.equal(f.ytEducationalMode, false);
    assert.equal(f.ytBlockSidebar, false);
    assert.equal(f.ytBlockComments, false);
    assert.equal(f.igBlockReels, false);
    assert.equal(f.igBlockFeed, false);
    assert.equal(f.igBlockComments, false);
    assert.equal(f.ttBlockFeed, false);
    assert.equal(f.rdBlockFeed, false);
    assert.equal(f.rdBlockComments, false);
    assert.equal(f.rdBlockNsfw, false);
    assert.equal(f.twBlockFeed, false);
    assert.equal(f.globalGrayscale, false);
  });

  test('normalizeFilters correctly converts snake_case keys to camelCase', () => {
    const raw = {
      yt_block_shorts: true,
      ig_block_reels: true,
      rd_block_comments: true,
      tw_block_feed: true,
      global_grayscale: true,
    };
    const f = core.normalizeFilters(raw);
    assert.equal(f.ytBlockShorts, true);
    assert.equal(f.igBlockReels, true);
    assert.equal(f.rdBlockComments, true);
    assert.equal(f.twBlockFeed, true);
    assert.equal(f.globalGrayscale, true);
  });

  test('buildFocusCss generates CSS rules when filters are active', () => {
    const css = core.buildFocusCss(
      {
        ytBlockShorts: true,
        ytBlockComments: true,
        igBlockReels: true,
        globalGrayscale: true,
      },
      'youtube.com'
    );
    assert.ok(css.includes('grayscale(100%)'), 'Grayscale rule should be present');
    assert.ok(css.includes('ytd-reel-shelf-renderer') || css.includes('[is-shorts]'), 'Shorts CSS should be present');
    assert.ok(css.includes('comments') || css.includes('ytd-comments'), 'Comments CSS should be present');
  });

  test('buildFocusCss returns empty or minimal CSS when no filters are active', () => {
    const css = core.buildFocusCss({}, 'youtube.com');
    assert.ok(!css.includes('grayscale(100%)'));
  });

  test('foldMatchText lowercases and strips diacritics', () => {
    const text = 'Atenção, Épico & Foco Total!';
    const folded = core.foldMatchText(text);
    assert.equal(folded, 'atencao, epico & foco total!');
  });

  test('normalizeTermList parses array of strings and deduplicates ignoring case/accents', () => {
    const raw = ['noticias', ' Notícias ', 'fofoca', 'memes', 'fofoca'];
    const list = core.normalizeTermList(raw);
    assert.deepEqual(list, ['noticias', 'fofoca', 'memes']);
  });

  test('hostInAllowlist correctly matches exact and subdomain hosts', () => {
    const allowlist = ['google.com', 'wikipedia.org'];
    assert.equal(core.hostInAllowlist('google.com', allowlist), true);
    assert.equal(core.hostInAllowlist('docs.google.com', allowlist), true);
    assert.equal(core.hostInAllowlist('wikipedia.org', allowlist), true);
    assert.equal(core.hostInAllowlist('youtube.com', allowlist), false);
    assert.equal(core.hostInAllowlist('notgoogle.com', allowlist), false);
  });

  test('shouldBlockImagePage respects NSFW threshold count and ratio', () => {
    assert.equal(core.shouldBlockImagePage(0, 10), false);
    assert.equal(core.shouldBlockImagePage(1, 10), false);
    // When enough NSFW images are present
    assert.equal(core.shouldBlockImagePage(5, 5), true);
  });
});
