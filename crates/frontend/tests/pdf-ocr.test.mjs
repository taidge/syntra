import assert from 'node:assert/strict';
import test from 'node:test';
import { collectPdfPages, recognizePdfPages } from '../assets/pdf-ocr.js';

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
