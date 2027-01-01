// Shared by the editor, the print sandbox and standalone HTML. Tab widths
// depend on shaped text, including font substitutions across run boundaries.
export function writerTabs(wrap) {
  if (!document.getElementById('writer-tab-style')) {
    const css = document.createElement('style');
    css.id = 'writer-tab-style';
    css.textContent = [
      '[data-writer-glyph]{display:inline-block;line-height:1;transform:rotate(-90deg)}',
      '[data-writer-tabs]{white-space:pre-wrap}',
      '[data-writer-bars]{position:relative}',
      '[data-writer-bars]::after{content:"";position:absolute;pointer-events:none;inset-block:0;inset-inline-start:0;',
      'inline-size:1px;box-shadow:var(--writer-bars);print-color-adjust:exact}',
      '[data-writer-implicit]::before{content:"";display:inline-block;inline-size:var(--writer-gap)}',
      '[data-writer-tab]::before,[data-writer-tab]::after{content:"\\200E"}',
      '[data-writer-tab=rtl]::before,[data-writer-tab=rtl]::after{content:"\\200F"}',
      '[data-writer-tab]>span{display:inline-block;white-space:pre;tab-size:0;text-indent:0;',
      'block-size:1em;line-height:1;overflow:hidden;vertical-align:baseline;print-color-adjust:exact}',
      '[data-writer-leader=dot]{background:radial-gradient(circle,currentColor .065em,transparent .08em) left bottom/.33em .18em repeat-x}',
      '[data-writer-leader=middleDot]{background:radial-gradient(circle,currentColor .065em,transparent .08em) left 60%/.33em .18em repeat-x}',
      '[data-writer-leader=hyphen]{background:linear-gradient(to right,currentColor 62.5%,transparent 62.5%) left 67%/.48em .07em repeat-x}',
      '[data-writer-leader=underscore]{box-shadow:inset 0 -.06em currentColor}',
      '[data-writer-leader=heavy]{box-shadow:inset 0 -.14em currentColor}',
      '[data-vertical][data-writer-leader=dot]{background-position:left top;background-size:.18em .33em;background-repeat:repeat-y}',
      '[data-vertical][data-writer-leader=middleDot]{background-position:40% top;background-size:.18em .33em;background-repeat:repeat-y}',
      '[data-vertical][data-writer-leader=hyphen]{background:linear-gradient(to bottom,currentColor 62.5%,transparent 62.5%) 33% top/.07em .48em repeat-y}',
      '[data-vertical][data-writer-leader=underscore]{box-shadow:inset .06em 0 currentColor}',
      '[data-vertical][data-writer-leader=heavy]{box-shadow:inset .14em 0 currentColor}',
    ].join('');
    document.head.append(css);
  }
  // lrTbV keeps horizontal line layout. Rotate individual graphemes so
  // kana marks and variation selectors stay with their base, without
  // reversing adjacent letters or breaking the editable run identity.
  const eastAsian = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\p{Script=Bopomofo}\p{Script=Yi}\u3000-\u303f\u30a0-\u30ff\ufe30-\ufe4f\uff01-\uffef]/u;
  const glyphs = new WeakMap();
  let segmenter;
  function rotateText(root) {
    let changed = false;
    for (const scope of root.querySelectorAll('[data-writer-rotate]')) {
      // Editing may insert Latin letters or more than one character
      // inside a transformed span. Rebuild only affected glyphs.
      for (const glyph of scope.querySelectorAll('[data-writer-glyph]')) {
        if (glyph.childNodes.length === 1 && glyph.firstChild.nodeType === Node.TEXT_NODE &&
            glyphs.get(glyph) === glyph.firstChild.data) continue;
        glyph.replaceWith(...glyph.childNodes);
        changed = true;
      }
      const walker = document.createTreeWalker(scope, NodeFilter.SHOW_TEXT);
      const nodes = [];
      for (let node; (node = walker.nextNode());) {
        if (!eastAsian.test(node.data)) continue;
        // A nested table has its own cell directions.
        if (node.parentElement.closest('table,[data-writer-rotate],[data-writer-glyph]') === scope) nodes.push(node);
      }
      for (const node of nodes) {
        segmenter ??= new Intl.Segmenter(undefined, {granularity:'grapheme'});
        const content = document.createDocumentFragment();
        let start = 0;
        for (const {segment,index} of segmenter.segment(node.data)) {
          if (!eastAsian.test(segment)) continue;
          if (index > start) content.append(node.data.slice(start,index));
          const glyph = document.createElement('span');
          glyph.dataset.writerGlyph = '';
          glyph.textContent = segment;
          glyphs.set(glyph,segment);
          content.append(glyph);
          start = index + segment.length;
        }
        if (start < node.length) content.append(node.data.slice(start));
        node.replaceWith(content);
        changed = true;
      }
    }
    return changed;
  }
  const range = document.createRange();
  // Keep one literal tab for selection, clipboard and the native run parser.
  // Directional marks and leaders exist only in the rendered CSS.
  function prepare(p) {
    for (const gap of p.querySelectorAll('[data-writer-tab]')) {
      if (gap.textContent !== '\t' || !gap.firstElementChild) {
        const fill = gap.firstElementChild;
        if (fill?.hasAttribute('data-writer-leader')) fill.replaceWith(...fill.childNodes);
        gap.replaceWith(...gap.childNodes);
      }
    }
    const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT);
    const raw = [];
    for (let n; (n = walker.nextNode());) {
      if (n.data.includes('\t') && n.parentElement.closest('[data-writer-tabs]') === p &&
          !n.parentElement.closest('[data-writer-numbering],[data-writer-tab]')) raw.push(n);
    }
    for (let node of raw) {
      let offset;
      while ((offset = node.data.indexOf('\t')) !== -1) {
        const tab = offset ? node.splitText(offset) : node;
        node = tab.splitText(1);
        const gap = document.createElement('span');
        gap.dataset.writerTab = p.dir || p.style.direction || 'ltr';
        const fill = document.createElement('span');
        tab.before(gap);
        gap.append(fill);
        fill.append(tab);
      }
    }
  }
  function extent(node, start, end, size) {
    range.setStart(node, start);
    range.setEnd(node, end);
    let total = 0;
    for (const rect of range.getClientRects()) total += rect[size];
    return total;
  }
  // Each column has its own paragraph fragment. The inline block's leading
  // edge includes line wrapping, numbering, indent and any float exclusions.
  function fragmentAt(fragments, x, y) {
    for (const rect of fragments) {
      if (rect.left <= x && x <= rect.right && rect.top <= y && y <= rect.bottom) return rect;
    }
    return fragments[0];
  }
  const symbols = new Intl.NumberFormat().formatToParts(12345.6);
  const decimal = symbols.find(p => p.type === 'decimal')?.value || '.';
  const group = symbols.find(p => p.type === 'group')?.value;
  function decimalAnchor(field, rtl, size) {
    const text = field.parts.map(part => part.text).join('');
    // Word uses the implicit separator after the first number for integers.
    let left = text.indexOf(decimal);
    if (left < 0) {
      const digits = /\p{Nd}+/gu;
      const first = digits.exec(text);
      if (!first) return field.width;
      left = digits.lastIndex;
      while (group && text.startsWith(group, left)) {
        digits.lastIndex = left + group.length;
        const next = digits.exec(text);
        if (!next || next.index !== left + group.length) break;
        left = digits.lastIndex;
      }
    }
    let before = 0;
    for (const part of field.parts) {
      if (left <= part.text.length) {
        if (left) before += extent(part.node, 0, left, size);
        break;
      }
      before += part.width;
      left -= part.text.length;
    }
    return rtl ? field.width - before : before;
  }
  function fields(p, implicit, size) {
    const items = [];
    const next = gap => {
      const item = {gap, parts:[], width:0};
      items.push(item);
      return item;
    };
    let field = implicit ? next(null) : null;
    const walker = document.createTreeWalker(p, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
    for (let node; (node = walker.nextNode());) {
      if (node.nodeType === Node.ELEMENT_NODE) {
        if (node.matches('br,[data-writer-run-break]')) field = null;
        continue;
      }
      const parent = node.parentElement;
      if (parent.closest('[data-writer-tabs]') !== p || parent.closest('[data-writer-numbering]')) continue;
      if (parent.parentElement?.hasAttribute('data-writer-tab')) {
        field = next(parent);
        continue;
      }
      if (!field) continue;
      const end = node.data.indexOf('\n');
      const text = end < 0 ? node.data : node.data.slice(0, end);
      if (text) {
        const w = extent(node, 0, text.length, size);
        field.parts.push({node, text, width:w});
        field.width += w;
      }
      if (end >= 0) field = null;
    }
    return items;
  }
  return (root, defaultTab) => {
    const cleared = wrap?.clear(root);
    const rotated = rotateText(root);
    const paragraphs = root.querySelectorAll('[data-writer-tabs]');
    if (!paragraphs.length) return wrap?.(root) || cleared || rotated;
    for (const p of paragraphs) prepare(p);
    const step = Math.max(1, Math.min(31680, defaultTab || 720)) / 15;
    // An earlier tab can move the text before the next stop onto another
    // line. Remeasure only those paragraphs, in batches, after writing widths.
    let pending = paragraphs;
    for (let pass = 0; pending.length && pass < 4; pass++) {
      const changes = [];
      for (const p of pending) {
        const style = getComputedStyle(p);
        const rtl = style.direction === 'rtl';
        const vertical = style.writingMode !== 'horizontal-tb';
        // Sideways-lr reverses the physical inline axis, independently of bidi.
        const reverse = rtl !== (style.writingMode === 'sideways-lr');
        const size = vertical ? 'height' : 'width';
        const origin = vertical ? (reverse ? 'bottom' : 'top') : (reverse ? 'right' : 'left');
        const [low, high] = vertical ? ['left','right'] : ['top','bottom'];
        const start = parseFloat(style.marginInlineStart) || 0;
        const indent = parseFloat(style.textIndent) || 0;
        const tabs = JSON.parse(p.dataset.writerTabs);
        // Bars mark the whole paragraph, even before its indent. They never
        // consume a tab character or participate in the default grid.
        const bars = tabs.filter(t => t.kind === 'bar')
          .map(t => {
            const offset = ((t.position / 15 - start) * (reverse ? -1 : 1)) + 'px';
            return (vertical ? '0 ' + offset : offset + ' 0') + ' currentColor';
          }).join(',');
        const stops = tabs.filter(t => t.kind !== 'clear' && t.kind !== 'bar');
        const fragments = p.getClientRects();
        if (!fragments.length) continue;
        // A single decimal stop in a cell needs no tab character. CSS keeps
        // the gap out of selections, editor patches and the saved document.
        const implicit = stops.length === 1 && stops[0].kind === 'decimal' &&
          p.closest('td,th') && !p.querySelector('[data-writer-tab]');
        const items = fields(p, implicit, size);
        const offset = implicit && items[0].width ? Math.max(0,
          stops[0].position / 15 - start - indent - decimalAnchor(items[0], rtl, size)) : 0;
        const gaps = [];
        let previous, column, shift = 0, i = 0;
        for (const field of items) {
          if (!field.gap) continue;
          const box = field.gap.getBoundingClientRect();
          const edge = box[origin];
          const mid = (box[low] + box[high]) / 2;
          const fragment = vertical ? fragmentAt(fragments, mid, edge) : fragmentAt(fragments, edge, mid);
          if (!previous || fragment !== column || box[low] >= previous[high] || box[high] <= previous[low]) {
            column = fragment;
            shift = i = 0;
          }
          const cursor = start + shift + (edge - fragment[origin]) * (reverse ? -1 : 1);
          while (i < stops.length && stops[i].position / 15 <= cursor + 0.01) i++;
          const stop = stops[i++];
          const target = stop ? stop.position / 15 : (Math.floor((cursor + 0.01) / step) + 1) * step;
          let anchor = 0;
          switch (stop?.kind) {
            case 'right': case 'end': anchor = field.width; break;
            case 'center': anchor = field.width / 2; break;
            case 'decimal': anchor = decimalAnchor(field, rtl, size); break;
          }
          const gap = Math.max(0, target - cursor - anchor);
          gaps.push([field.gap, gap, stop?.leader || 'none']);
          // Later gaps on the same line are still measured at their old
          // positions until this batch is committed.
          shift += gap - box[size];
          previous = box;
        }
        changes.push({p, offset, gaps, bars, vertical});
      }
      pending = [];
      for (const {p, offset, gaps, bars, vertical} of changes) {
        if (bars) {
          p.dataset.writerBars = '';
          p.style.setProperty('--writer-bars', bars);
        } else if (p.hasAttribute('data-writer-bars')) {
          delete p.dataset.writerBars;
          p.style.removeProperty('--writer-bars');
        }
        let recheck = false;
        if (offset && parseFloat(p.style.getPropertyValue('--writer-gap')) !== offset) {
          p.dataset.writerImplicit = '';
          p.style.setProperty('--writer-gap', offset + 'px');
        } else if (!offset && p.hasAttribute('data-writer-implicit')) {
          delete p.dataset.writerImplicit;
          p.style.removeProperty('--writer-gap');
          recheck = true;
        }
        for (const [span, gap, leader] of gaps) {
          if (Math.abs((parseFloat(span.style.inlineSize) || 0) - gap) > 0.01) {
            span.style.inlineSize = gap + 'px';
            recheck = true;
          }
          if (span.hasAttribute('data-vertical') !== vertical) span.toggleAttribute('data-vertical', vertical);
          if (span.dataset.writerLeader !== leader) span.dataset.writerLeader = leader;
        }
        if (recheck) pending.push(p);
      }
    }
    return wrap?.(root) || cleared || rotated;
  };
}
