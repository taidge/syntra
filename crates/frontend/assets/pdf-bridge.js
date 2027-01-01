// Browser adapter. Geometry is in display points with the origin at top left.
export class PdfWorker {
  constructor() {
    this.pending = new Map();
    this.serial = 0;
    this.worker = new Worker('/assets/pdf-worker.js', { type: 'module' });
    this.worker.onmessage = ({ data: { id, result, error } }) => {
      const call = this.pending.get(id);
      if (!call) return;
      this.pending.delete(id);
      if (error) call.reject(Error(error)); else call.resolve(result);
    };
    this.worker.onerror = () => this.destroy();
  }
  request(message) {
    return new Promise((resolve, reject) => {
      if (!this.worker) throw Error('PDF worker unavailable');
      const id = ++this.serial;
      this.worker.postMessage({ id, ...message });
      this.pending.set(id, { resolve, reject });
    });
  }
  destroy() {
    this.worker?.terminate();
    this.worker = null;
    for (const call of this.pending.values()) call.reject(Error('Closed PDF'));
    this.pending.clear();
  }
  async open(bytes, password) {
    const doc = ++this.serial;
    const request = (op, args) => this.request({ op, doc, ...args });
    const { count, signed } = await request('open', { bytes, password });
    return {
      numPages: count, signed,
      destroy: () => request('close'),
      edit: (index, change) => request('edit', { bytes, index, change }),
      async getPage(number) {
        const index = number - 1;
        const [width, height, matrix] = await request('info', { index });
        const inverse = new DOMMatrix(matrix).inverse();
        return {
          width, height,
          getViewport({ scale }) {
            return {
              width: width * scale, height: height * scale, scale,
              convertToPdfPoint(x, y) {
                const pt = inverse.transformPoint({ x: x / scale, y: y / scale });
                return [pt.x, pt.y];
              },
              convertToViewportPoint: (x, y) => [x * scale, y * scale],
            };
          },
          async getTextContent() {
            const { runs, images, truncated } = await request('text', { index });
            this.imageCoordinates = Float32Array.from(images.flat(), (n, i) => n / (i % 2 ? height : width));
            const items = runs.map(r => ({ str: r.text, height: r.height, width: r.width,
              transform: [Math.cos(r.angle), Math.sin(r.angle), 0, 0, r.x, r.y] }));
            return { runs, items, truncated, styles: {}, raster: images.length > 0 };
          },
          render({ canvasContext, viewport, transform }) {
            let cancelled = false;
            const scale = viewport.scale * (transform?.[0] ?? 1);
            const promise = request('render', { index, scale }).then(bytes => {
              if (cancelled) return;
              const view = new DataView(bytes.buffer, bytes.byteOffset);
              const w = view.getUint16(0, true), h = view.getUint16(2, true);
              const pixels = new Uint8ClampedArray(bytes.buffer, bytes.byteOffset + 4, w * h * 4);
              const canvas = canvasContext.canvas;
              canvas.width = w; canvas.height = h;
              canvasContext.putImageData(new ImageData(pixels, w, h), 0, 0);
            });
            return { promise, cancel() { cancelled = true; } };
          },
        };
      },
    };
  }
}
