// CSS shape-outside leaves just one text interval. For interior pictures
// project the occupied part of each line and skip it with empty inline boxes.
// The same routine handles print, exported HTML and the editable surface.
export function writerWrap() {
  const selector = '[data-writer-note-line],p,h1,h2,h3,h4,h5,h6,li,div[role=paragraph]';
  const range = document.createRange();

  // Within a slab bounded by two vertex heights the edges are linear.
  // Pair crossings by the even-odd rule. A doubled bridge to an inner
  // ring cancels itself, so wrapThrough can leave the middle available.
  function project(points, top, bottom, through) {
    const levels = [top, bottom];
    for (const [, y] of points) if (top < y && y < bottom) levels.push(y);
    levels.sort((a,b) => a-b);
    const spans = [];
    for (let i = 1; i < levels.length; i++) {
      const a = levels[i-1], b = levels[i];
      if (a === b) continue;
      const edges = [];
      let [x0,y0] = points[points.length-1];
      for (const [x1,y1] of points) {
        if (Math.min(y0,y1) <= a && Math.max(y0,y1) >= b) {
          const slope = (x1-x0)/(y1-y0);
          edges.push([x0+(a-y0)*slope, x0+(b-y0)*slope]);
        }
        x0 = x1;
        y0 = y1;
      }
      edges.sort((u,v) => u[0]+u[1]-v[0]-v[1]);
      for (let j = 1; j < edges.length; j+=2) {
        const l = edges[j-1], r = edges[j];
        if (l[0] !== r[0] || l[1] !== r[1])
          spans.push([Math.min(...l), Math.max(...r)]);
      }
    }
    if (through || !spans.length) return spans;
    // Tight follows the outer boundary, ignoring enclosed voids.
    let l = Infinity, r = -Infinity;
    for (const [a,b] of spans) { l = Math.min(l,a); r = Math.max(r,b); }
    return [[l,r]];
  }

  // Project physical page coordinates onto the inline and block axes.
  // Block coordinates always advance, including right-to-left columns.
  function logical(box, mode) {
    if (mode === 'horizontal-tb') return box;
    const x = mode === 'vertical-rl' ? -box.right : box.left;
    return new DOMRect(box.top, x, box.height, box.width);
  }

  function shape(frame, box = frame.getBoundingClientRect(), mode = 'horizontal-tb') {
    const [kind,...values] = frame.style.getPropertyValue('--writer-wrap').trim().split(/\s+/);
    const [left,top,right,bottom,...coords] = values.map(Number);
    const vertical = mode !== 'horizontal-tb', reverse = mode === 'vertical-rl';
    const [l,t,r,b] = !vertical ? [left,top,right,bottom]
      : reverse ? [top,right,bottom,left] : [top,left,bottom,right];
    box = logical(box,mode);
    const side = frame.style.getPropertyValue('--writer-wrap-side').trim();
    const points = [];
    for (let i=0; i<coords.length; i+=2) {
      const u = coords[i], v = coords[i+1];
      points.push([box.left + box.width*(vertical ? v : u)/21600,
                   box.top + box.height*(reverse ? 21600-u : vertical ? u : v)/21600]);
    }
    return {
      right:box.right+r, bottom:box.bottom+b,
      intervals(top, bottom, rect) {
        if (top >= box.bottom+b-.01 || bottom <= box.top-t+.01) return [];
        const spans = points.length ? project(points, top-b, bottom+t, kind === 'wrapThrough')
                                    : [[box.left,box.right]];
        if (kind === 'wrapTopAndBottom') return [[rect.left,rect.right]];
        return spans.map(([a,z]) => {
          a -= l;
          z += r;
          const direction = side === 'largest' ? (a-rect.left >= rect.right-z ? 'left' : 'right') : side;
          if (direction === 'left') z = rect.right;
          if (direction === 'right') a = rect.left;
          return [a,z];
        });
      }
    };
  }

  function position(p, shapes, paper = []) {
    const style = getComputedStyle(p);
    const mode = style.writingMode;
    const rtl = (style.direction === 'rtl') !== (mode === 'sideways-lr');
    const pitch = parseFloat(style.lineHeight) || parseFloat(style.fontSize)*1.2;
    const rect = logical(p.getBoundingClientRect(),mode);
    if (!rect.width || !(pitch > 0)) return;
    let end = shapes.reduce((y, s) => Math.max(y, s.bottom), rect.top);
    // A local picture must stay with its anchor. A paper drawing already
    // belongs to a physical sheet and must not pull unrelated lines along.
    if (shapes.length) {
      const keep = Math.ceil((end-rect.top-.01)/pitch);
      p.style.setProperty('--writer-keep-lines',String(Math.max(keep, Number(style.orphans) || 2)));
      if (end > rect.bottom+.01) p.dataset.writerJoin = '';
      p.dataset.writerWrapped = '';
    }
    if (paper.length) {
      shapes = shapes.concat(paper);
      end = paper.reduce((y, s) => Math.max(y, s.bottom), end);
    }
    // Adding a line moves both bottom-aligned footnotes and centered
    // note dialogs. Rebase each word against the paragraph's live origin.
    const moving = p.closest('.writer-foot,dialog');
    const rows = new Map();
    const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
    const nodes = [];
    for (let node; (node = walker.nextNode());) {
      const parent = node.parentElement;
      if (parent.closest(selector) === p &&
          !parent.closest('[data-writer-wrap],[data-writer-numbering],[data-writer-tab],.writer-footnote,.writer-endnote'))
        nodes.push(node);
    }
    for (let node of nodes) {
      // Keep Latin words intact and allow breaks between CJK characters.
      const words = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]|[^\s\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]+/gu;
      let base = 0;
      for (const word of node.data.matchAll(words)) {
        let i = word.index-base;
        let last = -1;
        for (;;) {
          range.setStart(node, i);
          range.setEnd(node, i+word[0].length);
          const physical = range.getClientRects()[0];
          if (!physical) break;
          const ink = logical(physical,mode);
          const origin = moving ? logical(p.getBoundingClientRect(),mode).top : rect.top;
          const row = Math.max(0, Math.floor((ink.top+ink.height/2-origin)/pitch));
          const y = rect.top+row*pitch;
          if (y >= end-.01) return;
          if (!rows.has(row)) {
            const blocked = shapes.flatMap(s => s.intervals(y,y+pitch,rect));
            rows.set(row, blocked.map(([a,b]) => rtl ? [rect.right-b,rect.right-a] :
                                                       [a-rect.left,b-rect.left]).sort((a,b) => a[0]-b[0]));
          }
          const start = rtl ? rect.right-ink.right : ink.left-rect.left;
          let x = start;
          for (const [a,b] of rows.get(row)) {
            if (x+ink.width <= a+.02) break;
            x = Math.max(x,b);
          }
          x = Math.min(x,rect.width);
          // If the word doesn't fit after the exclusion it wraps to the
          // next line. Remeasure there, but never retry an unchanged row.
          if (x-start < .03 || row <= last) break;
          last = row;
          if (i) {
            node = node.splitText(i);
            base += i;
            i = 0;
          }
          const gap = document.createElement('span');
          gap.dataset.writerSkip = '';
          gap.style.cssText = 'display:inline-block;block-size:0;vertical-align:top;pointer-events:none;inline-size:'+
            (x-start-.015)+'px';
          // An otherwise empty line containing just a zero-height box
          // can collapse, leaving the word at the same vertical position.
          if (start < .03 && x >= rect.width-.03) gap.style.blockSize = pitch+'px';
          node.before(gap);
        }
      }
    }
  }

  // Work in local coordinates. A bottom-aligned footnote moves up as
  // its lines reflow. DOM viewport positions from a former line go stale.
  function paperShape(frame, anchor = frame.closest('.writer-note-anchor')) {
    // The hidden drawing is painted on the unclipped paper layer. Its
    // measured crop, relative to the paragraph probe, is in PDF points.
    const values = getComputedStyle(frame).getPropertyValue('--writer-wrap-rect').trim();
    if (!values) return null;
    const [dx,dy,width,height] = values.split(/\s+/).map(v => Number(v)*4/3);
    let origin = anchor.getBoundingClientRect();
    if (frame.dataset.textAxis) {
      const caret = document.createElement('span');
      caret.style.cssText = 'position:absolute;width:0;height:0;top:auto;left:'+
        (frame.dataset.textAxis === 'character' ? 'auto' : '0');
      frame.before(caret);
      origin = caret.getBoundingClientRect();
      caret.remove();
    }
    return shape(frame, new DOMRect(origin.left+dx, origin.top+dy, width, height),getComputedStyle(anchor).writingMode);
  }

  function floatFlow(scope, separate, paper) {
    const placed = [];
    let active = [];
    for (const block of scope.children) {
      const p = block.matches(selector) ? block : block.querySelector(':scope > :is([data-writer-note-line],p)');
      if (!p || /^(page|column|left|right)$/.test(getComputedStyle(block).breakBefore)) {
        active = [];
        placed.length = 0;
        if (!p) continue;
      }
      const origin = scope.getBoundingClientRect();
      const top = block.getBoundingClientRect().top - origin.top;
      let depth = 0;
      for (const frame of p.querySelectorAll('[style*="--writer-float:"]')) {
        if (frame.hasAttribute('data-note-box') || frame.hasAttribute('data-paper')) continue;
        frame.style.removeProperty('--writer-box-top');
        const allow = frame.style.getPropertyValue('--writer-float').trim() === 'allow';
        const box = frame.getBoundingClientRect();
        const x = box.left - origin.left;
        const start = box.top - origin.top;
        let y = start;
        // Sorted by bottom edge so every newly intersected obstacle
        // is visited before the first free band is selected.
        for (const item of placed) {
          if ((!allow || !item.allow) && item.left < x+box.width && item.right > x &&
              item.top < y+box.height && item.bottom > y) y = item.bottom;
        }
        // Freeze the line reached by the drawing's run before wrapping
        // text around it. Its margin already includes the requested offset.
        if (frame.style.getPropertyValue('--writer-float-line')) {
          const margin = parseFloat(getComputedStyle(frame).marginTop);
          frame.style.setProperty('--writer-box-top', (y-top-margin)+'px');
        } else if (y > start) {
          frame.style.setProperty('--writer-box-top','calc(var(--writer-top) + '+(y-start)+'px)');
        }
        const bottom = y+box.height;
        if (separate) {
          const index = placed.findIndex(item => item.bottom > bottom);
          placed.splice(index < 0 ? placed.length : index,0,{left:x,right:x+box.width,top:y,bottom,allow});
        }
        depth = Math.max(depth,bottom-top);
        if (frame.style.getPropertyValue('--writer-wrap')) active.push(frame);
      }
      if (block.classList.contains('writer-note-anchor')) block.style.setProperty('--note-bottom',depth+'px');
      if (active.length || paper.length) {
        const mode = getComputedStyle(p).writingMode;
        const line = logical(p.getBoundingClientRect(),mode);
        const shapes = active.map(frame => shape(frame,frame.getBoundingClientRect(),mode));
        active = active.filter((_,i) => shapes[i].bottom > line.top+.01);
        // Remeasure the anchor as earlier paragraphs reflow. A negative
        // projection may exclude text above the paragraph owning the frame.
        const fixed = paper.map(frame => paperShape(frame)).filter(s => s && s.bottom > line.top+.01);
        if (active.length || fixed.length) position(p,active.length ? shapes : [],fixed);
      }
    }
  }

  // Continuous HTML has no PDF page map. Fragment a disposable copy at
  // the sheet's actual width and height. The anchor can start a new page
  // even before the preceding text fills the last line (orphans).
  function bindingPage(p, frame) {
    const sheet = p.parentElement;
    if (!sheet.classList.contains('writer-sheet')) return;
    const start = Number(frame.dataset.writerBinding || getComputedStyle(sheet).getPropertyValue('--writer-even'));
    frame.style.setProperty('--writer-even',String(start));
    if (!p.previousElementSibling) return;
    const probe = document.createElement('div');
    probe.style.cssText = 'position:absolute;visibility:hidden;column-count:1;column-fill:auto;column-gap:32px;'+
      'height:calc(var(--writer-page-height) - var(--writer-margin-top) - var(--writer-margin-bottom));'+
      'width:calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right))';
    const inert = document.createElement('template').content.ownerDocument;
    for (const block of sheet.children) {
      const copy = inert.importNode(block,true);
      for (const img of copy.querySelectorAll('img')) img.remove();
      probe.append(copy);
      if (block === p) break;
    }
    const anchor = probe.lastElementChild;
    const pitch = parseFloat(getComputedStyle(p).lineHeight);
    if (pitch > 0) {
      const depth = frame.getBoundingClientRect().bottom-p.getBoundingClientRect().top;
      anchor.style.orphans = String(Math.max(Math.ceil((depth-.01)/pitch), Number(getComputedStyle(p).orphans) || 2));
    }
    sheet.append(probe);
    const rect = probe.getBoundingClientRect();
    const x = anchor.getClientRects()[0]?.left ?? rect.left;
    probe.remove();
    const page = Math.round((x-rect.left)/(rect.width+32));
    frame.style.setProperty('--writer-even', String((start+page)%2));
  }

  function wrap(root, cross) {
    const flows = new Map();
    for (const frame of root.querySelectorAll('[style*="--writer-float:"]')) {
      const note = frame.closest('.writer-note-anchor');
      if (frame.hasAttribute('data-paper') && !note) continue;
      const scope = (note || frame.closest(selector))?.parentElement;
      if (!scope) continue;
      const state = flows.get(scope) || {separate:false, paper:[]};
      if (frame.hasAttribute('data-writer-exclusion')) state.paper.push(frame);
      else state.separate ||= frame.style.getPropertyValue('--writer-float').trim() === 'avoid';
      flows.set(scope,state);
    }
    // Carried pictures exclude ink without imposing an orphan constraint.
    const incoming = cross?.slice() ?? [];
    const blocks = new Map();
    if (incoming.length) {
      for (const p of root.children) {
        if (p.matches(selector)) blocks.set(p,[]);
      }
    }
    for (const frame of root.querySelectorAll('[style*="--writer-wrap:"]')) {
      if (frame.hasAttribute('data-note-box') || (frame.style.getPropertyValue('--writer-float') &&
          !frame.hasAttribute('data-writer-exclusion'))) continue;
      const p = frame.closest(selector);
      if (!p) continue;
      if (!blocks.has(p)) blocks.set(p, []);
      blocks.get(p).push(frame);
    }
    if (!blocks.size && !flows.size && !cross?.length) return false;
    if (!document.getElementById('writer-wrap-style')) {
      const css = document.createElement('style');
      css.id = 'writer-wrap-style';
      css.textContent = '[data-writer-wrap]{position:absolute!important;float:none!important;margin:0!important;'+
        'left:var(--writer-wrap-x);top:var(--writer-wrap-y)}'+
        '[data-writer-wrap="right"]{left:auto;right:var(--writer-inset)}'+
        '[data-writer-wrap="left"]{left:var(--writer-inset)}'+
        '[data-writer-wrapped]{orphans:var(--writer-keep-lines)}'+
        '[data-writer-join]{break-after:avoid-page!important}';
      document.head.append(css);
    }
    for (const [scope, {separate,paper}] of flows) floatFlow(scope, separate, paper);
    // A short anchor paragraph can leave some of the picture alongside
    // subsequent paragraphs. Resolve each new origin after the previous
    // paragraphs have reflowed, once per uninterrupted text flow.
    for (const first of blocks.keys()) {
      const mode = getComputedStyle(first).writingMode;
      let shapes = [];
      for (let p = first; p?.matches(selector); p = p.nextElementSibling) {
        const style = getComputedStyle(p);
        if (style.writingMode !== mode || p.getClientRects().length !== 1) break;
        if (p !== first && /^(page|column|left|right)$/.test(style.breakBefore)) break;
        const top = logical(p.getBoundingClientRect(),mode).top;
        shapes = shapes.filter(s => s.bottom > top+.01);
        const frames = blocks.get(p);
        if (frames) {
          blocks.delete(p);
          for (const frame of frames) {
            if (frame.hasAttribute('data-writer-exclusion')) {
              const placed = paperShape(frame, p);
              if (placed) shapes.push(placed);
            } else {
              frame.dataset.writerWrap = '';
              if (mode === 'horizontal-tb' && frame.hasAttribute('data-writer-binding')) bindingPage(p,frame);
              if (mode !== 'horizontal-tb') {
                // Column offsets start at the physical left edge. Pin a
                // right-to-left paragraph to its stable right edge as it grows.
                const column = p.parentElement.getBoundingClientRect();
                const anchor = p.getBoundingClientRect();
                const box = frame.getBoundingClientRect();
                const x = column.left + box.left - anchor.left;
                const reverse = mode === 'vertical-rl';
                frame.dataset.writerWrap = reverse ? 'right' : 'left';
                frame.style.setProperty('--writer-inset', (reverse ?
                  anchor.right-x-box.width : x-anchor.left)+'px');
              }
              const obstacle = shape(frame,frame.getBoundingClientRect(),mode);
              shapes.push(obstacle);
              cross?.push(obstacle);
            }
          }
        }
        const fixed = incoming.filter(s => s.bottom > top+.01);
        if (!shapes.length && !fixed.length) break;
        position(p, shapes, fixed);
      }
    }
    return true;
  }

  // Before fragmentation, resolve the current track at its true width.
  // Each balancing trial and each physical sheet has its own exclusions.
  wrap.track = (track, cross) => {
    track.style.columnCount = 'auto';
    wrap.clear(track);
    wrap(track,cross);
    const edge = track.getBoundingClientRect().right;
    for (let i = cross.length-1; i >= 0; i--) {
      if (cross[i].right <= edge) cross.splice(i,1);
    }
    track.style.columnCount = '1';
  };

  wrap.clear = root => {
    const parents = new Set();
    for (const gap of root.querySelectorAll('[data-writer-skip]')) {
      parents.add(gap.parentNode);
      gap.remove();
    }
    for (const parent of parents) parent.normalize();
    for (const p of root.querySelectorAll('[data-writer-wrapped]')) {
      p.style.removeProperty('--writer-keep-lines');
      delete p.dataset.writerJoin;
      delete p.dataset.writerWrapped;
    }
    for (const frame of root.querySelectorAll('[data-writer-wrap]')) {
      frame.style.removeProperty('--writer-inset');
      delete frame.dataset.writerWrap;
    }
    return !!parents.size;
  };
  return wrap;
}
