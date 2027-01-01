import { test, postOffice } from './office-inputs';
import { expect } from '@playwright/test';
import { HtmlRenderer, Parser } from 'commonmark';
import { createHash, randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { authHeaders, queuedExport, registerUser, uniqueEmail, uniqueUsername } from './helpers';

const title = 'Notes <draft> & #';
const label = '中文 [a] | <b> & *v*';
const target = 'https://example.org/a(b)?id=1&view=2';
const sample = '1. **literal** [x](file:x) <em> &amp; \\';
const code = 'left\n```\n\n<b>right</b>\n';
const paragraph = (...runs: object[]) => ({ type: 'Paragraph', id: randomUUID(), runs,
  alignment: 'Left', spacing: { before: 0, after: 8, line_height: 1.15 } });
const item = (text: string, children: object[] = []) => ({ runs: [{ text }], children });

test('Writer text formats keep final paragraphs, literal characters, links and nested cells @ui',
  async ({ request, page, browser, browserName }, info) => {
    const auth = await registerUser(request, uniqueUsername(), uniqueEmail(), 'Writer@12345');
    const headers = authHeaders(auth.token);
    const name = 'review-boundaries.docx';
    const buffer = await readFile(join(__dirname, '../../crates/export/tests/fixtures', name));
    const uploaded = await postOffice(request, { headers, multipart: {
      file: { name, mimeType: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document', buffer },
    } });
    expect(uploaded.status()).toBe(201);
    const endpoint = '/api/v1/documents/' + (await uploaded.json()).data.document_id;
    const snapshot = async () => (await (await request.get(endpoint, { headers })).json()).data;
    const { content, version } = await snapshot();
    content.title = title;
    const numbered = Array.from({ length: 99 }, (_, i) => item('row' + (i + 1)));
    numbered.push(item('hundred', [item('child', [item('grandchild')])]));
    content.body.push(
      paragraph({ text: sample }),
      paragraph({ text: label, link: target }),
      paragraph({ text: 'left', bold: true }, { text: 'right', italic: true }),
      paragraph({ text: 'no target', link: 'javascript:void(0)', color: 'red;" title="bad',
        font_family: 'Font";background:url(example)' }),
      { type: 'List', id: randomUUID(), ordered: true, items: numbered },
      { type: 'Table', id: randomUUID(), column_widths: [90, 90], rows: [{ cells: [
        { col_span: 2, row_span: 1, background_color: 'red" title="bad', blocks: [
          { type: 'List', id: randomUUID(), ordered: false, items: [item('outer', [
            { runs: [{ text: 'mail', link: 'mailto:writer@example.org' }], children: [] }])] },
          { type: 'Blockquote', id: randomUUID(), blocks: [paragraph({ text: 'first' }), paragraph({ text: 'second' })] },
          { type: 'CodeBlock', id: randomUUID(), language: 'txt', code },
        ] },
      ] }] },
      { type: 'CodeBlock', id: randomUUID(), language: 'txt', code });
    const saved = await request.put(endpoint, { headers, data: { content, expected_version: version } });
    expect(saved.status(), await saved.text()).toBe(200);
    const before = await snapshot();
    expect(before.content.professional.revisions).toHaveLength(6);
    const hashes: Record<string, string> = {};
    async function attach(name: string, body: Buffer) {
      hashes[name] = createHash('sha256').update(body).digest('hex');
      await info.attach(name, { body, contentType: 'application/octet-stream' });
    }
    await attach(name, buffer);
    for (const ext of ['txt', 'html', 'md']) {
      const response = await request.post(endpoint + '/export/' + ext + '?expected_version=' + before.version, { headers });
      expect(response.status()).toBe(200);
      const diagnostics = JSON.parse(Buffer.from(response.headers()['x-syntra-diagnostics'], 'base64').toString());
      expect(diagnostics[0]).toMatchObject({ category: 'omission', location: 'professional.revisions' });
      const bytes = await response.body();
      const queued = await queuedExport(request, headers, before.file_id, ext);
      expect(queued.job).toMatchObject({ status: 'completed', diagnostics });
      expect(await queued.download.body()).toEqual(bytes);
      await attach('final.' + ext, bytes);
      const text = new TextDecoder('utf-8', { fatal: true }).decode(bytes);
      if (ext === 'txt') {
        expect(text).toBe(['AlphaBeta', 'Gamma', 'NorthEast\tSouth', 'West', '1.\tParentChild', '  1.\tSibling',
          '2.\tNext', '  1.\tLeaf', '3.\tLast', 'End', sample, label + ' <' + target + '>', 'leftright', 'no target',
          ...Array.from({ length: 99 }, (_, i) => (i+1) + '. row' + (i+1)), '100. hundred', '  1. child',
          '    1. grandchild', '- outer', '  - mail <mailto:writer@example.org>', 'first', 'second', code, code].join('\n'));
        continue;
      }
      const html = ext === 'md' ? new HtmlRenderer().render(new Parser().parse(text)) : text;
      const view = await page.evaluate(html => {
        const doc = new DOMParser().parseFromString(html, 'text/html');
        const all = (selector: string) => Array.from(doc.querySelectorAll(selector));
        return {
          title: doc.title || doc.querySelector('h1')?.textContent,
          paragraphs: all('body > p').map(p => p.textContent),
          cells: all('table:first-of-type td').map(c => allText(c)),
          items: all('body > ol:first-of-type li').map(c => c.textContent?.trim().replace(/\s+/g, '')),
          levels: all('body > ol:last-of-type > li:nth-child(100) > ol > li > ol > li').map(c => c.textContent),
          links: all('a').map(a => [a.textContent, a.getAttribute('href')]),
          nested: all('td[colspan="2"] > ul > li > ul > li > a').length,
          quote: all('td > blockquote > p').map(p => p.textContent),
          styles: all('p > strong + em').map(e => e.textContent),
          code: all('pre > code.language-txt').map(c => c.textContent),
          extras: all('script, [title="bad"], [onclick], img, [style*="background:url("]').length,
        };
        function allText(c: Element) { return Array.from(c.querySelectorAll('p'), p => p.textContent); }
      }, html);
      expect(view).toEqual({
        title, paragraphs: ['AlphaBeta', 'Gamma', 'End', sample, label, 'leftright', 'no target'],
        cells: [['NorthEast'], ['South', 'West']],
        items: ['ParentChildSibling', 'Sibling', 'NextLeaf', 'Leaf', 'Last'], levels: ['grandchild'],
        links: [[label, target], ['mail', 'mailto:writer@example.org']], nested: 1, quote: ['first', 'second'],
        styles: ['right'], code: [code, code], extras: 0,
      });
    }
    const after = await snapshot();
    expect(after.version).toBe(before.version);
    expect(after.content).toEqual(before.content);
    await info.attach('browser-text.json', { contentType: 'application/json',
      body: JSON.stringify({ result: 'passed', browser: browserName, browser_version: browser.version(), hashes }) });
  });
