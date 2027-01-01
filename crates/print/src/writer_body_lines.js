
// Only the disposable measurement print includes this module. Read the
// unfragmented screen layout after font substitution and tab placement.
// No extra inline boxes or link annotations are placed inside words.
function measureBodyLines() {
  const range = document.createRange();
  const encoder = new TextEncoder();
  for (const p of document.querySelectorAll('[data-writer-measure-lines]')) {
    // A table band owns its probe outside the paragraph.
    const probe = (p.closest('td') ? p.parentElement : p).querySelector(':scope > a');
    const count = Number(p.dataset.writerMeasureLines);
    if (count) {
      // Each batch stays inside one column. One link carries
      // the actual CSS heights of the following lines, in points.
      const heights = [];
      let row = p;
      for (let i = 0; i < count; i++) {
        row = row.nextElementSibling;
        heights.push(row.getBoundingClientRect().height * 0.75);
      }
      probe.href = probe.href.split('?')[0] + '?heights=' + heights.join(',');
      continue;
    }
    const cuts = [];
    const preflight = p.hasAttribute('data-writer-preflight');
    let previous;
    let wrapBottom = -Infinity;
    function observe(run, bytes, first) {
      // A larger run rises above its neighbour even on the same baseline.
      if (previous && first.top >= wrapBottom &&
          first.top + first.height / 2 > previous.top + previous.height / 2 +
          Math.min(first.height, previous.height) / 2) {
        cuts.push(run.dataset.writerRun + '.' + bytes);
      }
      previous = first;
    }
    for (const run of p.querySelectorAll(':scope > [data-writer-run]')) {
      if (run.hasAttribute('data-writer-counter')) {
        if (preflight) observe(run, 0, run.getBoundingClientRect());
        continue;
      }
      if (run.hasAttribute('data-writer-drawing')) {
        const frame = run.firstElementChild;
        const style = getComputedStyle(frame);
        if (style.float !== 'none' || frame.hasAttribute('data-writer-wrap')) {
          // The reduced line width belongs to the float. Keep the affected
          // lines together when the paragraph is split into physical blocks.
          wrapBottom = Math.max(wrapBottom, frame.getBoundingClientRect().bottom +
            parseFloat(style.marginBottom));
        } else if (style.display === 'inline-block' && style.position !== 'absolute') {
          // The wrapper has the line's baseline, independent of picture height.
          const line = Array.from(run.getClientRects()).find(r => r.width > 0);
          if (line) observe(run, 0, line);
        }
        continue;
      }
      const walker = document.createTreeWalker(run, NodeFilter.SHOW_TEXT);
      let bytes = 0;
      for (let node; (node = walker.nextNode());) {
        const boxes = (start, end) => {
          range.setStart(node, start);
          range.setEnd(node, end);
          return range.getClientRects();
        };
        let start = 0;
        while (start < node.length) {
          const first = boxes(start, start + 1)[0];
          if (!first) break;
          observe(run, bytes, first);
          // Within a text node all fragments share the same font.
          // Find the last UTF-16 offset whose glyph is still on this line.
          // Exponential search bounds the measured range on giant text nodes.
          const same = end => {
            const rects = boxes(start, end);
            return rects.length && rects[rects.length-1].top < first.top + 1;
          };
          let low = start + 1;
          let high = Math.min(node.length, start + 64);
          while (same(high)) {
            low = high;
            if (high === node.length) break;
            high = Math.min(node.length, start + 2 * (high - start));
          }
          while (low + 1 < high) {
            const mid = (low + high) >>> 1;
            if (same(mid)) low = mid;
            else high = mid;
          }
          bytes += encoder.encode(node.data.slice(start, low)).length;
          start = low;
        }
      }
    }
    if (preflight) {
      // Only use nominal pitch when the real glyphs filled exactly that
      // many line boxes. Chromium truncates lengths to 1/64 CSS pixel.
      const pitch = Math.floor(parseFloat(getComputedStyle(p).lineHeight)*64)/64;
      if (!(Math.abs(p.getBoundingClientRect().height - (cuts.length+1)*pitch) < 1)) {
        cuts.length = 0;
      }
      // This pass needs the line map and footnote sizes only. Keep the
      // probes but don't paginate or paint the full paragraph a second time.
      const prefix = probe.href.slice(0, probe.href.lastIndexOf('/')+1);
      // Moving just the markers avoids tearing down thousands of
      // adjacent inline boxes during Chrome's print lifecycle.
      const markers = document.createElement('div');
      markers.style.cssText = 'position:relative;height:2pt';
      markers.append(...Array.from(p.querySelectorAll('a')).filter(a => a.href.startsWith(prefix)));
      p.before(markers);
      p.removeAttribute('data-writer-measure-lines');
      p.style.display = 'none';
    }
    probe.href = probe.href.split('?')[0] + '?lines=' + cuts.join(',');
  }
}
window.addEventListener('beforeprint', measureBodyLines);
