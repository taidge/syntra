// OCR remains in the browser. Documents and page images never leave the app
// for an external recognition service, and all worker/language assets are local.
const ROOT = '/assets/pdf-vendor/tesseract';
const MAX_TEXT_BYTES = 20 * 1024 * 1024;
const MAX_PAGE_TEXT_BYTES = 1024 * 1024;
const MAX_SCANNED_PAGES = 50;
const MAX_LINE_RETRIES = 8;
const MIN_LINE_CONFIDENCE = 70;
const encoder = new TextEncoder();

function aborted() { return new DOMException('PDF conversion cancelled', 'AbortError'); }

function withAbort(promise, signal) {
  if (!signal) return promise;
  return new Promise((resolve, reject) => {
    const cancel = () => reject(aborted());
    signal.addEventListener('abort', cancel, { once: true });
    if (signal.aborted) cancel();
    Promise.resolve(promise).then(resolve, reject).finally(() => signal.removeEventListener('abort', cancel));
  });
}

// All coordinates used for merging are in the rendered viewport, including
// the page's rotation and crop. Text may be invisible but still searchable.
function maskText(ctx, viewport, content) {
  const native = [];
  ctx.save();
  ctx.fillStyle = 'white';
  for (const item of content.items) {
    const text = item.str?.replace(/\0/g, '');
    if (!text?.trim()) continue;
    const [a, b, , , x, y] = item.transform;
    const [left, base] = viewport.convertToViewportPoint(x, y);
    const [right, end] = viewport.convertToViewportPoint(x + a, y + b);
    const angle = Math.atan2(end - base, right - left);
    const scale = viewport.scale * (viewport.userUnit || 1);
    const height = Math.max(1, item.height * scale);
    const width = item.width * scale;
    const style = content.styles[item.fontName];
    const top = height * (style?.ascent ?? 0.9);
    const bottom = -height * (style?.descent ?? -0.25);
    ctx.save();
    ctx.translate(left, base);
    ctx.rotate(angle);
    ctx.fillRect(-1, -top - 1, width + 2, top + bottom + 2);
    ctx.restore();
    native.push({ text, x: left, y: base + (width * Math.sin(angle) + (bottom - top) * Math.cos(angle)) / 2, height });
  }
  ctx.restore();
  return native;
}

// Only the part of the page occupied by raster images is eligible for OCR.
// The renderer records three normalized corners per image, after clipping.
function isolateImages(ctx, coords) {
  if (!coords?.length) return;
  const { width, height } = ctx.canvas;
  ctx.save();
  ctx.globalCompositeOperation = 'destination-in';
  ctx.beginPath();
  for (let i = 0; i < coords.length; i += 6) {
    const [x, y, u, v, a, b] = coords.subarray(i, i + 6);
    ctx.moveTo(x * width, y * height);
    ctx.lineTo(u * width, v * height);
    ctx.lineTo((u + a - x) * width, (v + b - y) * height);
    ctx.lineTo(a * width, b * height);
    ctx.closePath();
  }
  ctx.fill();
  ctx.globalCompositeOperation = 'destination-over';
  ctx.fillStyle = 'white';
  ctx.fillRect(0, 0, width, height);
  ctx.restore();
}

// A CJK line can be reported as two overlapping fragments with spurious
// characters at the seam. Re-read their union as a single line; never
// deduplicate by spelling, since identical lines can be intentional.
export async function mergePageLines(native, blocks, readLine) {
  const lines = [];
  for (const block of blocks ?? []) {
    for (const paragraph of block.paragraphs) {
      for (const line of paragraph.lines) {
        const text = line.text.replace(/\0/g, '').trim();
        if (!text) continue;
        const { x0, x1, y0, y1 } = line.bbox;
        lines.push({ text, x: x0, right: x1, y: (y0 + y1) / 2, height: y1 - y0,
          confidence: line.confidence });
      }
    }
  }
  if (!lines.length) return null;
  const rows = [];
  for (const line of lines.concat(native).sort((a, b) => a.y - b.y)) {
    const row = rows.at(-1);
    if (row && line.y - row[0].y < Math.min(line.height, row[0].height) / 2) row.push(line);
    else rows.push([line]);
  }
  const text = [];
  let retries = 0;
  for (const row of rows) {
    row.sort((a, b) => a.x - b.x);
    const parts = [];
    for (let i = 0; i < row.length; i++) {
      const first = row[i];
      let right = first.right;
      let top = first.y - first.height / 2;
      let bottom = top + first.height;
      while (right && row[i + 1]?.right && right - row[i + 1].x > first.height / 4) {
        const next = row[++i];
        right = Math.max(right, next.right);
        top = Math.min(top, next.y - next.height / 2);
        bottom = Math.max(bottom, next.y + next.height / 2);
      }
      const overlap = first !== row[i];
      let best = first.text.trim();
      if (overlap || (first.confidence < MIN_LINE_CONFIDENCE && retries < MAX_LINE_RETRIES)) {
        if (++retries > MAX_LINE_RETRIES) throw new Error('Too many overlapping OCR lines. The original PDF is unchanged.');
        const retry = await readLine({ left: first.x, right, top, bottom });
        if (overlap && !retry.text) throw new Error('Could not resolve overlapping OCR lines. The original PDF is unchanged.');
        if (retry.text && (overlap || retry.confidence > first.confidence)) best = retry.text;
      }
      parts.push(best);
    }
    text.push(parts.join(' '));
  }
  return text.join('\n');
}

async function hasRaster(page, ops) {
  const { fnArray, argsArray } = await page.getOperatorList();
  return fnArray.some((fn, i) => {
    if (fn === ops.paintImageXObject) {
      const [, width, height] = argsArray[i];
      return width >= 16 && height >= 8;
    }
    return fn === ops.paintInlineImageXObject || fn === ops.paintImageXObjectRepeat ||
      fn === ops.paintInlineImageXObjectGroup;
  });
}

function pageText(content) {
  let text = '';
  let previousY;
  for (const item of content.items) {
    if (typeof item.str !== 'string') continue;
    const y = item.transform?.[5];
    if (text && previousY !== undefined && y !== undefined && Math.abs(y - previousY) > Math.max(2, (item.height || 10) / 2) && !text.endsWith('\n')) text += '\n';
    text += item.str;
    text += item.hasEOL ? '\n' : ' ';
    previousY = y;
  }
  return text.replace(/\0/g, '').trim();
}

// A text-only document uses the server extractor and sends no page text.
// A mixed document needs a complete ordered page array, including its native text.
export async function collectPdfPages(pdf, recognize, { signal, ops, report = () => {} } = {}) {
  if (!Number.isInteger(pdf.numPages) || pdf.numPages < 1 || pdf.numPages > 500) throw new Error('PDF conversion supports at most 500 pages');
  const pages = [];
  let scanned = 0;
  let reconstructed = false;
  let totalBytes = 0;
  let overflow = false;
  for (let index = 1; index <= pdf.numPages; index++) {
    if (signal?.aborted) throw aborted();
    report({ page: index, total: pdf.numPages, progress: 0, phase: 'reading' });
    const page = await withAbort(pdf.getPage(index), signal);
    try {
      const content = await withAbort(page.getTextContent(), signal);
      if (content.truncated) throw new Error("PDF page exceeds the conversion limit.");
      let text = pageText(content);
      const mixed = !!(text && (content.raster ?? (ops && await withAbort(hasRaster(page, ops), signal))));
      if (signal?.aborted) throw aborted();
      if (!text || mixed) {
        scanned++;
        if (scanned > MAX_SCANNED_PAGES) throw new Error('OCR supports at most 50 scanned pages per conversion; split this PDF into smaller files');
        if (!overflow) {
          const result = await recognize(page, index, mixed ? content : null);
          if (result !== null) {
            reconstructed = true;
            text = result;
          }
        }
      }
      if (signal?.aborted) throw aborted();
      if (!overflow) {
        const bytes = encoder.encode(text).length;
        totalBytes += bytes;
        overflow = bytes > MAX_PAGE_TEXT_BYTES || totalBytes > MAX_TEXT_BYTES;
        if (overflow) pages.length = 0;
        else pages.push(text);
      }
      // The OCR payload limit only applies once we've seen a scanned page.
      if (overflow && scanned) throw new Error('Recognized text exceeds the document size limit');
    } finally {
      // Operator lists retain decoded images. Release this page before
      // processing the next, including on cancellation or a budget error.
      page.cleanup?.();
    }
    report({ page: index, total: pdf.numPages, progress: 1, phase: 'page complete' });
  }
  if (!reconstructed) return undefined;
  if (!pages.some(Boolean)) throw new Error('No readable text was found. The original PDF remains unchanged.');
  return pages;
}

export async function recognizePdfPages(pdf, { onProgress = () => {}, signal, ops } = {}) {
  let worker;
  let renderTask;
  let canvas;
  let currentPage;
  const report = value => {
    if (!signal?.aborted) onProgress({ ...value, status: value.phase, message: `Page ${value.page} of ${value.total}: ${value.phase}` });
  };
  const recognize = async (page, index, content) => {
    currentPage = index;
    if (!worker) {
      const module = await withAbort(import(`${ROOT}/tesseract.esm.min.js`), signal);
      const createWorker = module.createWorker || module.default?.createWorker;
      if (typeof createWorker !== 'function') throw new Error('The local OCR engine could not be initialized');
      const creating = createWorker(['eng', 'chi_sim'], 1, {
        workerPath: `${location.origin}${ROOT}/worker.min.js`,
        corePath: `${location.origin}${ROOT}/core`,
        langPath: `${location.origin}${ROOT}/langs`,
        workerBlobURL: false,
        cacheMethod: 'none',
        gzip: true,
        logger: message => report({ page: currentPage, total: pdf.numPages, progress: message.progress || 0, phase: message.status || 'recognizing' }),
      }).then(async created => {
        if (signal?.aborted) { await created.terminate(); throw aborted(); }
        return created;
      });
      worker = await withAbort(creating, signal);
      if (signal?.aborted) throw aborted();
      await withAbort(worker.setParameters({ preserve_interword_spaces: '1' }), signal);
    }
    const base = page.getViewport({ scale: 1 });
    if (!Number.isFinite(base.width) || !Number.isFinite(base.height) || base.width <= 0 || base.height <= 0) throw new Error('PDF page dimensions cannot be recognized safely');
    const scale = Math.min(3, 3200 / Math.max(base.width, base.height), Math.sqrt(12_000_000 / (base.width * base.height)));
    const viewport = page.getViewport({ scale });
    canvas = document.createElement('canvas');
    canvas.width = Math.ceil(viewport.width);
    canvas.height = Math.ceil(viewport.height);
    const ctx = canvas.getContext('2d', { willReadFrequently: true });
    renderTask = page.render({ canvasContext: ctx, viewport, background: 'rgb(255,255,255)', recordImages: !!content });
    await renderTask.promise;
    renderTask = undefined;
    if (signal?.aborted) throw aborted();
    if (content) isolateImages(ctx, page.imageCoordinates);
    const native = content && maskText(ctx, viewport, content);
    const result = await withAbort(worker.recognize(canvas, {}, { text: false, blocks: true }), signal);
    const readLine = async ({ left, right, top, bottom }) => {
      if (signal?.aborted) throw aborted();
      const pad = Math.ceil((bottom - top) / 4);
      const x = Math.max(0, left - pad);
      const y = Math.max(0, top - pad);
      const crop = document.createElement('canvas');
      crop.width = Math.min(canvas.width, right + pad) - x;
      crop.height = Math.min(canvas.height, bottom + pad) - y;
      crop.getContext('2d').drawImage(canvas, -x, -y);
      try {
        const single = await withAbort(worker.recognize(crop, { tessedit_pageseg_mode: '7' }, { text: true }), signal);
        return { text: single.data.text?.replace(/\0/g, '').trim(), confidence: single.data.confidence };
      } finally {
        crop.width = crop.height = 0;
      }
    };
    const text = await mergePageLines(native ?? [], result.data.blocks, readLine);
    canvas.width = canvas.height = 0;
    canvas = undefined;
    return text ?? (native ? null : '');
  };
  const cancel = () => renderTask?.cancel();
  signal?.addEventListener('abort', cancel, { once: true });
  try {
    return await collectPdfPages(pdf, recognize, { signal, ops, report });
  } catch (error) {
    if (signal?.aborted) throw aborted();
    throw error;
  } finally {
    signal?.removeEventListener('abort', cancel);
    renderTask?.cancel();
    if (canvas) canvas.width = canvas.height = 0;
    if (worker) await worker.terminate().catch(() => {});
  }
}
