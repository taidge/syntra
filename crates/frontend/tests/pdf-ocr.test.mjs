import assert from 'node:assert/strict';
import test from 'node:test';
import { collectPdfPages, mergePageLines, recognizePdfPages } from '../assets/pdf-ocr.js';

function fakePdf(texts) {
  const loaded = [];
  const read = [];
  return {
    loaded, read, numPages: texts.length,
    async getPage(index) {
      loaded.push(index);
      return {
        async getTextContent() {
          read.push(index);
          return { items: [{ str: texts[index - 1] }] };
        },
      };
    },
  };
}

test('reads each page exactly once and recognizes only missing text in order', async () => {
  const pdf = fakePdf(['one', 'two', '   ', 'four', '']);
  const scanned = [];
  const pages = await collectPdfPages(pdf, async (_, index) => {
    scanned.push(index);
    return `scan ${index}`;
  });
  assert.deepEqual(pdf.loaded, [1, 2, 3, 4, 5]);
  assert.deepEqual(pdf.read, pdf.loaded);
  assert.deepEqual(scanned, [3, 5]);
  assert.deepEqual(pages, ['one', 'two', 'scan 3', 'four', 'scan 5']);
});

test('a native PDF uses server extraction with no OCR payload or worker', async () => {
  const pdf = fakePdf(['one', 'two']);
  assert.equal(await recognizePdfPages(pdf), undefined);
  assert.deepEqual(pdf.read, [1, 2]);
});

test('cancel interrupts a pending text read before worker creation', async () => {
  const controller = new AbortController();
  const pdf = fakePdf(['', 'two']);
  pdf.getPage = async index => {
    pdf.loaded.push(index);
    return {
      getTextContent() {
        queueMicrotask(() => controller.abort());
        return new Promise(() => {});
      },
    };
  };
  await assert.rejects(recognizePdfPages(pdf, { signal: controller.signal }), { name: 'AbortError' });
  assert.deepEqual(pdf.loaded, [1]);
});

test('OCR limits only apply to mixed PDFs, even with a large text prefix', async () => {
  const prefix = 'a'.repeat(1024 * 1024 + 1);
  assert.equal(await collectPdfPages(fakePdf([prefix]), assert.fail), undefined);
  await assert.rejects(collectPdfPages(fakePdf([prefix, '']), assert.fail), /size limit/);
});

test('reject unreadable scans and stop before recognizing a 51st scan', async () => {
  await assert.rejects(collectPdfPages(fakePdf(['']), async () => ''), /No readable text/);
  let count = 0;
  await assert.rejects(collectPdfPages(fakePdf(Array(51).fill('')), async () => {
    count++;
    return 'text';
  }), /50 scanned pages/);
  assert.equal(count, 50);
});

const ops = { paintImageXObject: 85, paintInlineImageXObject: 86,
  paintInlineImageXObjectGroup: 87, paintImageXObjectRepeat: 88 };

test('a searchable page with a scan still requests OCR, a tiny marker does not', async () => {
  const pdf = fakePdf(['native', 'header', 'logo', 'diagram']);
  const get = pdf.getPage;
  pdf.getPage = async i => ({
    ...await get(i),
    async getOperatorList() {
      return { fnArray: [i === 1 ? 31 : ops.paintImageXObject],
        argsArray: [['img', i === 3 ? 1 : 1200, 900]] };
    },
  });
  const requested = [];
  const pages = await collectPdfPages(pdf, async (_, i, content) => {
    requested.push(i);
    if (i === 4) return null;
    return content.items[0].str + '\nscanned';
  }, { ops });
  assert.deepEqual(requested, [2, 4]);
  assert.deepEqual(pages, ['native', 'header\nscanned', 'logo', 'diagram']);
  assert.equal(await collectPdfPages(pdf, async () => null, { ops }), undefined);
});

test('aborting operator inspection cannot start recognition', async () => {
  const controller = new AbortController();
  const pdf = fakePdf(['body']);
  const page = await pdf.getPage(1);
  let cleanups = 0;
  page.cleanup = () => cleanups++;
  page.getOperatorList = () => {
    controller.abort();
    return new Promise(() => {});
  };
  pdf.getPage = async () => page;
  await assert.rejects(collectPdfPages(pdf, assert.fail, { signal: controller.signal, ops }), { name: 'AbortError' });
  assert.equal(cleanups, 1);
});

const blocks = lines => [{ paragraphs: [{ lines: lines.map(([text, x0, y0, x1, y1, confidence = 90]) =>
  ({ text, bbox: { x0, y0, x1, y1 }, confidence })) }] }];

test('mixed pages preserve separated duplicates, native labels and visual order', async () => {
  const native = [
    { x: 80, y: 31, height: 10, text: '0020' },
    { x: 12, y: 55, height: 10, text: 'end' },
    { x: 12, y: 5, height: 10, text: 'same' },
  ];
  const page = await mergePageLines(native, blocks([
    ['same', 10, 35, 40, 45], ['label', 4, 25, 33, 35],
  ]), assert.fail);
  assert.equal(page, 'same\nlabel 0020\nsame\nend');
  assert.equal(await mergePageLines(native, [], assert.fail), null);
});

test('a single retry covers all overlapping pieces, never unrelated lines', async () => {
  const lines = blocks([['a', 10, 100, 90, 120], ['b', 38, 101, 100, 120], ['c', 68, 99, 130, 121],
    ['next', 10, 140, 70, 160]]);
  let calls = 0;
  assert.equal(await mergePageLines([], lines, async box => {
    calls++;
    assert.deepEqual(box, { left: 10, right: 130, top: 99, bottom: 121 });
    return { text: 'one row', confidence: 85 };
  }), 'one row\nnext');
  assert.equal(calls, 1);
  await assert.rejects(mergePageLines([], lines, async () => ({ text: '' })), /overlapping OCR/);
});

test('low-confidence lines change only on improvement, with bounded OCR retries', async () => {
  const lines = blocks(Array.from({ length: 10 }, (_, i) => ['old', 4, i * 20, 30, i * 20 + 10, 60]));
  let calls = 0;
  const page = await mergePageLines([], lines, async () => ({
    text: 'new', confidence: [90, 59, 60][calls++] ?? 90,
  }));
  assert.equal(calls, 8);
  assert.equal(page, 'new\nold\nold\nnew\nnew\nnew\nnew\nnew\nold\nold');
});
