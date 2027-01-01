// Each viewer owns one worker. Keep the previous document until parsing succeeds.
import init, { Reader, apply } from './syntra_pdf_core.js';
const ready = init();
const docs = new Map();
let font;
async function dispatch({ op, doc, index, bytes, password, scale, change }) {
  await ready;
  if (op === 'open') {
    const reader = new Reader(bytes, password);
    docs.set(doc, reader);
    return { count: reader.count(), signed: reader.signed() };
  }
  const reader = docs.get(doc);
  if (!reader) throw Error('Closed PDF');
  switch (op) {
    case 'close': reader.free(); docs.delete(doc); break;
    case 'info': return JSON.parse(reader.info(index));
    case 'text': return JSON.parse(reader.text(index));
    case 'render': return reader.render(index, scale);
    case 'edit':
      if (change.op === 'text' && !font) {
        const response = await fetch('/assets/pdf-vendor/syntra-cjk.ttf');
        if (!response.ok) throw Error('Cannot load annotation font');
        font = new Uint8Array(await response.arrayBuffer());
      }
      return apply(bytes, index, JSON.stringify(change), change.op === 'text' ? font : new Uint8Array());
    default: throw Error('Unknown PDF request');
  }
}
self.onmessage = async ({ data }) => {
  try {
    const result = await dispatch(data);
    self.postMessage({ id: data.id, result }, result instanceof Uint8Array ? [result.buffer] : []);
  } catch (e) {
    self.postMessage({ id: data.id, error: String(e.message || e) });
  }
};
