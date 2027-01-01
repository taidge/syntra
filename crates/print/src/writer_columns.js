// Native multicol fragmentation supplies the actual breaks (including font
// substitution and wrapped lines). The screen grid stacks each sheet below
// the previous one, even on engines without column-wrap or break-before:column.
export function writerColumns() {
  if (!document.getElementById('writer-column-style')) {
    const style = document.createElement('style');
    style.id = 'writer-column-style';
    // Do not rely on CSS page-height rounding to advance a grid row.
    // A fractional remainder can put two lines at the next page's origin.
    style.textContent = '@media print{[data-writer-balance]{row-gap:0!important}' +
      '[data-writer-balance]>[data-writer-new-sheet]{break-before:page}}' +
      '[data-writer-stacked]{display:block!important;writing-mode:horizontal-tb!important;height:auto!important}' +
      '[data-writer-balance]>div>table>tbody{break-inside:avoid}' +
      // Raise the reference without enlarging a line inside the cell.
      '[data-writer-balance] td :is([data-writer-note],sup.writer-footnote,sup.writer-endnote){' +
      'vertical-align:baseline;position:relative;top:-.25em;line-height:1}' +
      '[data-writer-column-flow]>[data-writer-track]{position:relative}' +
      '[data-writer-column-flow]>[data-writer-column]:not([data-writer-column="0"])::before{' +
      'content:"";position:absolute;inset-block:0;left:calc(var(--writer-column-gap) / -2);border-left:var(--writer-divider)}';
    document.head.append(style);
  }
  // Keep fields, note references, pictures and list labels indivisible.
  // Locate the first character of each new sheet in the unmodified flow.
  const cuts = (block, column, first, last, count) => {
    const points = [];
    let next = first - first % count + count;
    if (next > last || !block.matches('p,h1,h2,h3,h4,h5,h6')) return points;
    const range = document.createRange();
    const visit = node => {
      if (next > last) return;
      if (node.nodeType === Node.TEXT_NODE) {
        const end = rects => rects.length && column(rects[rects.length-1]) >= next;
        let low = 0;
        while (next <= last && low < node.length) {
          // Bound each search by the size of this page's text, even
          // when the same text node spans many pages.
          range.setStart(node, low);
          let high = Math.min(node.length, low + 128);
          range.setEnd(node, high);
          while (!end(range.getClientRects())) {
            if (high === node.length) return;
            high = Math.min(node.length, low + 2 * (high - low));
            range.setEnd(node, high);
          }
          while (low + 1 < high) {
            const mid = (low + high) >>> 1;
            range.setEnd(node, mid);
            if (end(range.getClientRects())) high = mid;
            else low = mid;
          }
          points.push({node, offset:low, start:next});
          low = high;
          next += count;
        }
      } else if (node.nodeType === Node.ELEMENT_NODE) {
        // An absolute drawing can extend into a different column without
        // moving its anchor. It never starts a new fragment of the text.
        if (node.style.position === 'absolute') return;
        if (node.matches('br,img,[data-writer-inline],.writer-ref,[contenteditable=false],[data-writer-numbering]')) {
          const boxes = node.getClientRects();
          if (boxes.length && column(boxes[0]) >= next) {
            points.push({node, offset:0, start:next});
            next += count;
          }
        } else {
          for (const child of node.childNodes) visit(child);
        }
      }
    };
    for (const child of block.childNodes) visit(child);
    return points;
  };

  // Extract from right to left so all measured offsets stay valid. Only
  // split ancestors are cloned. Unbroken inline objects retain their nodes.
  const owners = new WeakMap();
  function copyHead(table, tail) {
    // Print and standalone HTML use thead. In the editor the first tbody
    // can also contain data rows joined to the header by a vertical merge.
    const rows = table.tHead?.rows ?? table.rows;
    const count = table.tHead?.rows.length ?? Number(table.dataset.writerHead);
    if (!count) return;
    const copy = tail.createTHead();
    copy.dataset.writerRepeated = '';
    if (table.dataset.writerHead) copy.inert = true;
    for (let i = 0; i < count; i++) {
      const row = rows[i].cloneNode(true);
      for (const cell of row.cells) cell.rowSpan = Math.min(cell.rowSpan, count - i);
      copy.append(row);
    }
    // Preserve the visible reference and its link. Only the original row
    // owns identities, fields, note numbering and a share of the footer.
    for (const attr of ['id', 'data-writer-block-id', 'data-writer-field', 'data-writer-note-height']) {
      for (const node of copy.querySelectorAll('[' + attr + ']')) node.removeAttribute(attr);
    }
    for (const marker of copy.querySelectorAll('[data-writer-note]')) {
      marker.textContent = marker.dataset.writerLabel ?? '';
      delete marker.dataset.writerNote;
    }
  }

  function continuation(block) {
    const tail = block.cloneNode(false);
    tail.removeAttribute('id');
    tail.style.setProperty('margin-block-start', '0', 'important');
    owners.set(tail, owners.get(block) ?? block);
    return tail;
  }

  function takeTail(node, after = false) {
    const range = document.createRange();
    range.selectNodeContents(node.parentNode);
    if (after) range.setStartAfter(node);
    else range.setStartBefore(node);
    return range.extractContents();
  }

  // Move each inner table's remainder separately. A DOM Range across
  // cells would also take the entire contents of every cell to its right.
  function splitTable({table, group, cells}) {
    const tail = continuation(table);
    tail.dataset.writerTablePart = '';
    const cols = table.querySelector(':scope > colgroup');
    if (cols) tail.append(cols.cloneNode(true));
    copyHead(table, tail);
    let first = group;
    if (cells) {
      const body = continuation(group);
      tail.append(body);
      // Move whole rows when a merge crosses the break. Only a cut
      // inside a single physical row needs a second copy of the row.
      const {boundary, parts} = cells;
      if (boundary) body.append(takeTail(boundary));
      else {
        const row = group.rows[0].cloneNode(false);
        // Once a kept row has outgrown a full track, its remainder is
        // splittable even if a later page could hold that remainder intact.
        // The inert balancing probe clones the DOM, not the owner map.
        row.dataset.writerRowPart = '';
        row.style.removeProperty('height');
        owners.set(row, group.rows[0]);
        body.append(row);
      }
      for (const {cell, frame, next, inner, line, span, before} of parts) {
        const part = cell.cloneNode(false);
        owners.set(part, owners.get(cell) ?? cell);
        if (boundary) {
          part.rowSpan = cell.rowSpan - span;
          cell.rowSpan = span;
        }
        body.rows[0].insertBefore(part, before ?? null);
        // The print renderer paints cell borders with an absolute SVG.
        const border = cell.querySelector(':scope > svg[aria-hidden]');
        border?.remove();
        // Keep exact rows clipped on every track, even when the
        // content ends before the last physical row of the merge.
        const content = frame ? frame.cloneNode(false) : part;
        if (frame) part.append(content);
        if (next) {
          if (inner) content.append(splitTable(inner));
          if (line) content.append(split(next, line));
          content.append(takeTail(next, !!(inner || line)));
        }
        if (border) {
          cell.append(border);
          part.append(border.cloneNode(true));
        }
      }
      first = group.nextElementSibling;
    }
    if (first) tail.append(takeTail(first));
    return tail;
  }

  function split(block, {node, offset}) {
    const range = document.createRange();
    range.selectNodeContents(block);
    if (offset) range.setStart(node, offset);
    else {
      while (node.parentNode !== block && !node.previousSibling) node = node.parentNode;
      range.setStartBefore(node);
    }
    const tail = continuation(block);
    tail.dataset.writerParagraphPart = '';
    tail.style.setProperty('text-indent', '0', 'important');
    tail.append(range.extractContents());
    return tail;
  }
  const restore = root => {
    let changed = false;
    for (const grid of root.querySelectorAll('[data-writer-stacked]')) {
      for (const sheet of grid.querySelectorAll(':scope > [data-writer-vertical-sheet]')) {
        sheet.replaceWith(...sheet.children);
      }
      delete grid.dataset.writerStacked;
      changed = true;
    }
    for (const note of root.querySelectorAll('[data-writer-column] > .writer-foot')) {
      const marker = owners.get(note);
      if (!marker) continue;
      marker.append(note);
      note.style.left = note.style.top = '0';
      changed = true;
    }
    for (const tail of root.querySelectorAll('[data-writer-paragraph-part],[data-writer-table-part]')) {
      const block = owners.get(tail);
      if (!block || !root.contains(block)) continue;
      // Document order restores outer cells before their inner fragments.
      // Each partial row points back to the first copy, even after many cuts.
      if (tail.tagName === 'TABLE') {
        for (const group of Array.from(tail.tBodies)) {
          const source = owners.get(group);
          if (!source) {
            block.append(group);
            continue;
          }
          const row = group.rows[0];
          const moved = !owners.has(row);
          for (const cell of Array.from(row.cells)) {
            const original = owners.get(cell);
            if (!original) continue;
            if (moved) original.rowSpan += cell.rowSpan;
            cell.remove();
            const frame = fixedFrame(original);
            if (frame) {
              frame.append(...fixedFrame(cell).childNodes);
              continue;
            }
            const border = original.querySelector(':scope > svg[aria-hidden]');
            if (border) {
              cell.querySelector(':scope > svg[aria-hidden]')?.remove();
              border.before(...cell.childNodes);
            } else original.append(...cell.childNodes);
          }
          if (moved) source.append(...group.rows);
        }
      } else block.append(...tail.childNodes);
      tail.remove();
      changed = true;
    }
    return changed;
  };

  // Read all cells against the same bottom edge before moving any nodes.
  // A short neighbour can finish on an earlier track. Do not repeat it.
  const fixedFrame = cell => cell.querySelector(':scope > [data-writer-fixed]');
  // A single paragraph may be taller than an entire track. Use the same
  // inline breakpoints as body text and require a visible line before the
  // cut, otherwise an empty continuation could keep spilling indefinitely.
  function paragraphCut(block, bottom) {
    if (!block.matches('p,h1,h2,h3,h4,h5,h6')) return;
    const top = block.getBoundingClientRect().top;
    const pitch = parseFloat(getComputedStyle(block).lineHeight);
    const edge = pitch > 0 ? top + Math.floor((bottom-top)/pitch)*pitch : bottom;
    if (edge <= top) return;
    const point = cuts(block, r => Number(r.bottom > edge+.01), 0, 1, 1)[0];
    if (!point) return;
    const prefix = document.createRange();
    prefix.selectNodeContents(block);
    if (point.offset) prefix.setEnd(point.node, point.offset);
    else prefix.setEndBefore(point.node);
    if (Array.from(prefix.getClientRects()).some(r => r.width && r.height && r.bottom <= edge+.01)) return point;
  }

  function cellCut(cell, bottom, keepThrough, boundary) {
    const frame = fixedFrame(cell);
    // A sliver of remaining track space cannot extend an exact-height
    // cell. Move blocks below the last complete row before clipping.
    if (frame && boundary) bottom = Math.min(bottom, boundary.getBoundingClientRect().top + .01);
    const content = frame ?? cell;
    const style = getComputedStyle(content);
    const limit = bottom - parseFloat(style.paddingBottom) - parseFloat(style.borderBottomWidth)/2;
    const blocks = Array.from(content.children).filter(n => n.style.position !== 'absolute');
    const next = blocks.find(n => n.getBoundingClientRect().bottom > limit);
    const first = blocks[0] === next;
    const inner = next?.tagName === 'TABLE' && planTable(next, limit, first ? keepThrough : Infinity);
    const line = next && !frame && !boundary && paragraphCut(next, limit);
    return {cell, frame, next, inner, line, leading:inner || line || (blocks.length && !first)};
  }

  function rowCut(group, bottom, keepThrough) {
    const rows = group.rows, row = rows[0];
    if (rows.length === 1) {
      // Move a kept row intact until it starts a fresh track. Balancing
      // a short final page must not make an otherwise fitting row split.
      if (row.style.breakInside === 'avoid' && !row.hasAttribute('data-writer-row-part') &&
          row.getBoundingClientRect().height <= keepThrough) return;
      if (row.querySelector(':scope > td > [data-writer-fixed]')) return;
      const parts = Array.from(row.cells, cell => cellCut(cell, bottom, keepThrough));
      if (parts.some(p => p.leading) && parts.some(p => p.next)) return {parts};
      return;
    }
    // Preserve a compact merge when the entire group can move to a
    // fresh track. On an oversized merge keep every complete source row.
    if (group.getBoundingClientRect().height <= bottom - group.parentNode.getBoundingClientRect().top) return;
    let index = 0;
    while (index < rows.length && rows[index].getBoundingClientRect().bottom <= bottom) index++;
    if (index === rows.length) return;
    // A very tall spanning cell can stretch even the first row past
    // the edge. It shrinks when the rest of its inner table is moved.
    if (!index && (row.style.breakInside === 'avoid' || row.style.height ||
        Array.from(row.cells).some(c => c.rowSpan === 1 && cellCut(c, bottom, keepThrough).next))) return;
    const cut = Math.max(1, index);
    const boundary = rows[cut];
    const parts = [];
    const direction = getComputedStyle(group).direction === 'rtl' ? -1 : 1;
    const position = c => direction * c.getBoundingClientRect().left;
    const slots = Array.from(boundary.cells);
    for (let i = 0; i < cut; i++) {
      for (const cell of rows[i].cells) {
        const span = cut - i;
        if (cell.rowSpan <= span) continue;
        const part = cellCut(cell, bottom, i ? Infinity : keepThrough, boundary);
        if (!index && !part.leading) return;
        parts.push({...part, span, position:position(cell)});
      }
    }
    parts.sort((a,b) => a.position - b.position);
    for (const part of parts) part.before = slots.find(c => position(c) > part.position);
    return {boundary, parts};
  }

  function planTable(table, bottom, keepThrough) {
    const groups = table.tBodies;
    let low = 0, high = groups.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (groups[mid].getBoundingClientRect().bottom > bottom) high = mid;
      else low = mid + 1;
    }
    if (low === groups.length) return;
    const group = groups[low];
    if (!low && !table.tHead && table.dataset.writerHead) return;
    const cells = rowCut(group, bottom, low ? Infinity : keepThrough);
    if (!cells) {
      // A header cannot end a track without its first data row.
      if (!low || groups[low-1].classList.contains('writer-covered')) return;
      if (low === 1 && !table.tHead && groups[0].rows.length === Number(table.dataset.writerHead)) return;
    }
    return {table, group, cells};
  }

  function tableCut(table, track, box, keepThrough) {
    // Gecko keeps a table in one oversized fragment or moves it whole.
    // Measure unfragmented rows at the real width of this track.
    const count = track.style.columnCount;
    track.style.columnCount = 'auto';
    try {
      return planTable(table, box.bottom + .01, table === track.firstElementChild ? keepThrough : Infinity);
    } finally {
      track.style.columnCount = count;
    }
  }

  function spill(track, keepThrough = 0, vertical = '') {
    const box = track.getBoundingClientRect();
    // Gecko shifts the whole sideways-lr fragment stack above the
    // container. Measure the next column relative to its first fragment.
    const reverse = vertical === 'sideways-lr';
    const start = reverse && (track.firstElementChild?.getClientRects()[0]?.top ?? box.top);
    const over = reverse ? r => Number(r.bottom <= start - 8)
      : vertical ? r => Number(r.top >= box.bottom + 8)
      : r => Number(r.left >= box.right + 8);
    for (const block of track.children) {
      const rects = block.getClientRects();
      const table = block.tagName === 'TABLE';
      if (!rects.length) continue;
      const last = rects[rects.length-1];
      const tallTable = table && !vertical && last.bottom > box.bottom + .01;
      if (!over(last) && !tallTable) continue;
      const children = [];
      let next = block;
      const point = table ? !vertical && tableCut(block, track, box, keepThrough)
        : !over(rects[0]) && cuts(block, over, 0, 1, 1)[0];
      if (point) {
        if (table) children.push(splitTable(point));
        else children.push(split(block, point));
        next = block.nextSibling;
      }
      while (next) {
        children.push(next);
        next = next.nextSibling;
      }
      return children;
    }
    return [];
  }

  function noteHeight(root) {
    let sum = 0;
    for (const ref of root.querySelectorAll('[data-writer-note-height]')) {
      sum += Number(ref.dataset.writerNoteHeight);
    }
    return sum;
  }

  function footer(points) {
    return points ? (points + 6) * 4 / 3 : 0;
  }

  // A long footnote starts below the last vertical body grid. Reclaim
  // unused inline space there, without changing line breaks. Use the
  // measured track fractions, including explicit widths and fixed gaps.
  function verticalExtent(grid, track, reverse) {
    const box = track.getBoundingClientRect();
    const range = document.createRange();
    let extent = 0;
    for (const block of track.children) {
      if (!block.matches('p,h1,h2,h3,h4,h5,h6')) return Infinity;
      range.selectNodeContents(block);
      for (const r of range.getClientRects()) {
        extent = Math.max(extent, reverse ? box.bottom - r.top : r.bottom - box.top);
      }
    }
    const sizes = getComputedStyle(grid).gridTemplateColumns.split(' ').map(parseFloat);
    const gaps = sizes.reduce((sum,width,i) => i % 2 ? sum+width : sum, 0);
    const total = grid.getBoundingClientRect().height - gaps;
    return gaps + (Math.ceil(extent)+1)*total/box.height;
  }

  // A forced break ends its track immediately. Only the last section on
  // the last page balances the space that remains after forced breaks.
  function trackHeight(grid, original, column, count, available, following, inherited = 0, rewrap, prior) {
    const vertical = grid.style.writingMode;
    let limit = available - footer(inherited);
    if (limit <= 0) return 0;
    // Only a later column has already paid for this sheet's footnotes.
    if (column && column + 1 === count) return limit;
    // A hard turn consumes at least one physical column. Look ahead only
    // as far as this sheet can reach. Its footer applies to every track.
    const sources = [original, ...following];
    if ((count === 1 || following.length) && !sources.some(s => s.querySelector('[data-writer-note-height]'))) {
      return limit;
    }
    const probe = original.cloneNode(false);
    Object.assign(probe.style, {gridRow:'1', visibility:'hidden', alignSelf:vertical ? 'stretch' : 'start'});
    // Clone into an inert document first. Cloning live images in each
    // height probe starts fresh loads and can stall headless printing.
    // Absolute ink has no line metrics. Inline pictures keep their frames.
    const inert = document.createElement('template').content.ownerDocument;
    const segments = sources.map(source => {
      const content = inert.importNode(source, true);
      for (const node of content.querySelectorAll('[style]')) {
        if (node.style.position === 'absolute' && !node.hasAttribute('data-writer-fixed')) node.remove();
      }
      return content;
    });
    // The first column has already paid for all notes when balancing
    // the remaining space after a hard turn.
    const totals = segments.map(content => column ? 0 : noteHeight(content));
    const head = vertical && original.querySelector('[data-writer-note-head]');
    let reserved, used;
    const fits = (height, keepThrough = 0) => {
      reserved = used = 0;
      let next = 0, rest = [];
      const cross = prior?.slice();
      // In a vertical section the physical height is the combined inline
      // extent of all columns, including unequal fractions and fixed gaps.
      (vertical ? grid : probe).style.height = height+'px';
      for (let i = column; i < count; i++) {
        if (!rest.length) {
          reserved += totals[next];
          rest = segments[next++].cloneNode(true).childNodes;
        }
        probe.replaceChildren(...rest);
        probe.style.gridColumn = String(1 + i*2);
        rewrap?.(probe,cross);
        rest = spill(probe, keepThrough, vertical);
        if (head) {
          // Unsplit following blocks are still children until the next
          // iteration. Measure only the material kept on this track.
          for (const node of rest) node.remove();
          used = Math.max(used, verticalExtent(grid, probe, vertical === 'sideways-lr'));
        }
        if (keepThrough && rest.length && rest[0] === probe.firstChild) return false;
        if (!rest.length && next === segments.length) return !!vertical || probe.scrollHeight <= height + 1;
      }
      // If the old section ends in the last column, nextColumn starts
      // a new sheet. Balance this section without charging the next one.
      if (height === limit && next === 1 && !rest.length && segments.length > 1
          && original.querySelector('[data-writer-section-end]')) {
        segments.length = 1;
        return true;
      }
      if (reserved && rest.length) {
        probe.replaceChildren(...rest);
        reserved -= noteHeight(probe);
      }
      return false;
    };
    grid.append(probe);
    try {
      // Reflow before counting references. A note in the spilled tail
      // belongs to the next sheet, even when it is in the same paragraph.
      const complete = fits(limit);
      if (reserved) {
        const room = () => available - footer(inherited + reserved);
        let low = Math.max(1, room()), high = limit;
        if (!fits(low)) {
          // Keep as much text as fits together with its own footnotes.
          while (high - low > 0.5) {
            const mid = (low + high) / 2;
            fits(mid);
            if (mid <= room()) low = mid;
            else high = mid;
          }
          return low;
        }
        limit = low;
      } else if (!complete) {
        return limit;
      }
      if (head && used > 0 && used < limit) {
        const compact = used;
        if (fits(compact)) return compact;
      }
      if (vertical || count === 1 || segments.length > 1) return limit;
      let low = 0, high = limit;
      while (high - low > 1) {
        const mid = Math.floor((low + high) / 2);
        if (fits(mid, limit)) high = mid;
        else low = mid;
      }
      return high;
    } finally {
      probe.remove();
    }
  }

  // Native multicol cannot advance from a narrow column into a wide one.
  // Measure the break at the actual grid width. Only the final pass moves
  // editable nodes. Section heads stay attached to their original tracks.
  function variableFlow(grid, previous, carry, rewrap) {
    const joined = grid.hasAttribute('data-writer-column-flow');
    const tracks = [];
    for (const child of Array.from(grid.children)) {
      if (child.hasAttribute('data-writer-continuation')) {
        tracks.at(-1).append(...child.childNodes);
        child.remove();
      } else if (child.hasAttribute('data-writer-extra')) {
        child.remove();
      } else if (child.classList.contains('writer-column-break') || child.dataset.writerDecoration) {
        child.style.display = 'none';
      } else if (child.tagName === 'DIV') {
        tracks.push(child);
      }
    }
    const count = Number(grid.dataset.writerBalance);
    if (!tracks.length || !(count >= 1 && count <= 45) || !grid.offsetWidth) return;
    const margins = 'var(--writer-margin-top) + var(--writer-margin-bottom)';
    const height = 'calc(var(--writer-page-height) - (' + margins + '))';
    const vertical = grid.style.writingMode;
    if (vertical || !grid.querySelector('[style*="--writer-wrap-x:"]')) rewrap = null;
    const cross = [];
    if (joined || vertical || rewrap) grid.style.width = 'calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right))';
    grid.style.rowGap = 'calc(' + margins + ')';
    grid.style.gridTemplateRows = '';
    const ruler = document.createElement('div');
    Object.assign(ruler.style, {position:'absolute', height});
    grid.append(ruler);
    const limit = ruler.getBoundingClientRect().height;
    ruler.remove();
    if (!(limit > 0)) return;
    // Continuous sections balance separately. Only the last physical
    // row of the preceding grid occupies this page. Charge its notes
    // once, including a single separator for all sections on the page.
    // The physical page stack always advances downwards. Only the inner
    // sheet changes writing mode, so a bottom-up track never reverses pages.
    if (vertical) grid.dataset.writerStacked = '';
    let sheet = grid;
    let occupied = previous?.body ?? 0, inherited = previous?.notes ?? 0;
    const last = [];
    let cursor = 0, rowHeight = limit;
    if (previous) grid.style.removeProperty('break-before');
    for (const [index, original] of tracks.entries()) {
      let track = original;
      for (;;) {
        const column = cursor % count, row = 1 + Math.floor(cursor / count);
        if (vertical) {
          if (!column) {
            sheet = document.createElement('div');
            sheet.dataset.writerVerticalSheet = String(row-1);
            sheet.toggleAttribute('data-writer-new-sheet', row > 1);
            Object.assign(sheet.style, {
              display:'grid', writingMode:vertical, width:'100%', gridTemplateRows:'minmax(0,1fr)',
              gridTemplateColumns:grid.style.gridTemplateColumns
            });
            grid.append(sheet);
          }
          sheet.append(track);
        }
        const gridRow = vertical ? 1 : row;
        track.dataset.writerColumn = String(column);
        track.toggleAttribute('data-writer-new-sheet', !vertical && row > 1 && column === 0);
        if (column && grid.style.getPropertyValue('--writer-rule')) {
          const rule = document.createElement('div');
          rule.dataset.writerDecoration = 'column';
          rule.dataset.writerExtra = '';
          rule.contentEditable = 'false';
          rule.style.cssText = 'inline-size:1px;justify-self:center;background:var(--writer-rule)';
          // Stop above a shared footer even when the grid itself fills
          // the printable sheet to keep subsequent columns aligned.
          if (!vertical) rule.style.maxHeight = rowHeight + 'px';
          rule.style.gridArea = gridRow + ' / ' + (column*2);
          track.before(rule);
        }
        Object.assign(track.style, {
          gridArea:gridRow + ' / ' + (1+column*2), minWidth:'0', minHeight:'0',
          columnCount:'1', columnFill:'auto', columnGap:'32px', position:'relative'
        });
        if (!column) {
          cross.length = 0;
          const following = tracks.slice(index+1, index+count);
          const shared = row === 1 && previous;
          rowHeight = trackHeight(sheet, track, column, count,
            shared ? limit - occupied : limit, following, shared ? inherited : 0, rewrap, cross);
          if (shared) {
            const first = track.firstElementChild;
            const line = first && parseFloat(getComputedStyle(first).lineHeight);
            if (rowHeight + .5 < (line || 1)) {
              grid.style.breakBefore = 'page';
              occupied = inherited = 0;
              rowHeight = trackHeight(sheet, track, column, count, limit, following, 0, rewrap, cross);
            }
          }
          last.length = 0;
        } else if (!vertical && track === original && original === tracks.at(-1)) {
          rowHeight = trackHeight(sheet, track, column, count, rowHeight, [], 0, rewrap, cross);
        }
        if (carry) last.push(track);
        (vertical ? sheet : track).style.height = rowHeight+'px';
        rewrap?.(track,cross);
        const rest = spill(track, 0, vertical);
        // A native multicol clipping boundary would hide the drawing
        // past the gutter after the text has been split into real tracks.
        if (rewrap) track.style.columnCount = 'auto';
        track.style.removeProperty('height');
        cursor++;
        if (!rest.length || rest[0] === track.firstChild) break;
        const next = original.cloneNode(false);
        next.dataset.writerContinuation = '';
        next.dataset.writerExtra = '';
        track.after(next);
        next.append(...rest);
        track = next;
      }
    }
    const full = Math.floor((cursor-1)/count);
    if (full && !vertical) {
      const first = occupied ? (limit - occupied) + 'px ' : '';
      const rest = full - Number(occupied > 0);
      grid.style.gridTemplateRows = first + (rest ? 'repeat(' + rest + ',' + height + ')' : '');
    }

    // A printed footer belongs to the page, outside the exact cell's
    // clipping frame. Keep the transform relative to its measured marker.
    const notes = [];
    for (const note of grid.querySelectorAll('[data-writer-fixed] .writer-ref > .writer-foot')) {
      const track = note.closest('[data-writer-column]');
      if (!track || note.style.position !== 'absolute') continue;
      const anchor = note.parentElement.getBoundingClientRect();
      const origin = track.getBoundingClientRect();
      notes.push({note, track, x:anchor.left-origin.left, y:anchor.top-origin.top});
    }
    for (const {note, track, x, y} of notes) {
      owners.set(note, note.parentElement);
      note.style.left = x+'px';
      note.style.top = y+'px';
      track.append(note);
    }
    if (carry) {
      return {
        body:(full ? 0 : occupied) + (vertical ? sheet : last[0]).getBoundingClientRect().height,
        notes:last.reduce((sum, track) => sum + noteHeight(track), full ? 0 : inherited)
      };
    }
  }

  const layout = (root, positionTabs, rewrap) => {
    let moved = restore(root);
    // A tab and the text it aligns can straddle two visual fragments.
    positionTabs?.(root);
    const grids = root.querySelectorAll('[data-writer-balance]');
    let previous;
    for (const [i, grid] of grids.entries()) {
      const carry = grids[i+1]?.matches('[data-writer-continuous] > :first-child, [data-writer-carry]');
      // A continuation can leave a footer on the next page without a
      // preceding grid. Its physical page plan supplies both extents in pt.
      if (grid.dataset.writerOccupied !== undefined) {
        const body = Number(grid.dataset.writerOccupied);
        const notes = Number(grid.dataset.writerInherited);
        previous = body || notes ? {body:body * 4 / 3, notes} : undefined;
      }
      previous = variableFlow(grid, previous, carry, rewrap);
      moved = true;
    }
    for (const grid of root.querySelectorAll('[data-writer-column-flow]')) {
      if (grid.dataset.writerBalance) continue;
      const vertical = grid.dataset.writerColumnFlow === 'vertical';
      const count = vertical ? 1 : Number(grid.style.columnCount);
      if (!vertical && !(count > 1)) continue;
      const gap = vertical ? '32px' : grid.style.columnGap;
      const rule = grid.style.columnRule;
      grid.style.setProperty('--writer-column-gap', gap);
      grid.style.setProperty('--writer-divider', rule || 'none');
      const margins = 'var(--writer-margin-top) + var(--writer-margin-bottom)';
      Object.assign(grid.style, {
        width:'calc(var(--writer-page-width) - var(--writer-margin-left) - var(--writer-margin-right))',
        display:'grid', gridTemplateColumns:'repeat(' + count + ',minmax(0,1fr))',
        gridAutoRows:'calc(var(--writer-page-height) - (' + margins + '))',
        rowGap:'calc(' + margins + ')', alignItems:'stretch'
      });
      const tracks = [];
      for (const child of Array.from(grid.children)) {
        if (child.hasAttribute('data-writer-continuation')) {
          tracks.at(-1).append(...child.childNodes);
          child.remove();
          moved = true;
        } else if (child.hasAttribute('data-writer-track')) {
          tracks.push(child);
          Object.assign(child.style, {
            minWidth:'0', minHeight:'0', columnFill:'auto', columnGap:gap, columnRule:rule,
            gridColumn:'auto', gridRow:'auto', columnCount:'1'
          });
        } else {
          child.style.display = 'none';
        }
      }
      if (!tracks.length || !grid.offsetWidth) continue;
      const rect = tracks[0].getBoundingClientRect();
      const step = (vertical ? rect.height : rect.width) + parseFloat(getComputedStyle(tracks[0]).columnGap);
      if (!(step > 0)) continue;
      // Read all fragments before changing grid spans. One logical track
      // may contain several physical columns, or continue on another page.
      let cursor = 0;
      const parts = [];
      for (const track of tracks) {
        // Native columns advance along the inline axis. In sideways-lr
        // Gecko can shift the entire fragmented box, including its first
        // line. Measure from the first fragment and stack pages top-down.
        const reverse = vertical && track.style.writingMode === 'sideways-lr';
        const axis = vertical ? r => reverse ? -r.bottom : r.top : r => r.left;
        let origin = vertical ? undefined : axis(track.getBoundingClientRect());
        let part = {track, start:cursor, end:cursor, children:[]};
        parts.push(part);
        for (const block of track.children) {
          const boxes = block.getClientRects();
          if (!boxes.length) continue;
          origin ??= axis(boxes[0]);
          const column = box => cursor + Math.max(0, Math.floor((axis(box) - origin + .5) / step));
          const first = column(boxes[0]);
          const last = column(boxes[boxes.length-1]);
          if (Math.floor(first/count) > Math.floor(part.start/count)) {
            part = {start:first, end:first, children:[]};
            parts.push(part);
          }
          if (!part.track) part.children.push(block);
          for (const point of cuts(block, column, first, last, count)) {
            part.end = point.start-1;
            part = {...point, block, end:point.start, children:[]};
            parts.push(part);
          }
          part.end = Math.max(part.end, last);
        }
        cursor = part.end + 1;
      }
      for (let i = parts.length-1; i >= 0; i--) {
        const part = parts[i];
        if (part.block) part.children.unshift(split(part.block, part));
      }
      let previous;
      for (const part of parts) {
        let track = part.track;
        if (!track) {
          track = previous.cloneNode(false);
          track.dataset.writerContinuation = '';
          previous.after(track);
          track.append(...part.children);
          moved = true;
        }
        const column = part.start % count;
        const span = Math.min(count-column, part.end-part.start+1);
        track.dataset.writerColumn = String(column);
        Object.assign(track.style, {
          gridRow:String(1 + Math.floor(part.start/count)),
          gridColumn:(column+1) + ' / span ' + span,
          columnCount:vertical ? 'auto' : String(span)
        });
        previous = track;
      }
    }
    // Standalone HTML has no paper container. Resolve each page axis from
    // its physical row, leaving column and paragraph axes local to the text.
    for (const grid of root.querySelectorAll('section[data-writer-columns]')) {
      const origin = grid.getBoundingClientRect();
      const first = Number(grid.style.getPropertyValue('--writer-even'));
      for (const frame of grid.querySelectorAll('[data-page-anchor]')) {
        const anchor = frame.parentElement.getBoundingClientRect();
        const track = frame.closest('[data-writer-column]');
        const sheet = frame.closest('[data-writer-vertical-sheet]');
        const row = sheet ? Number(sheet.dataset.writerVerticalSheet) : track ? Number(track.style.gridRowStart) - 1 : 0;
        const top = (sheet ?? track)?.getBoundingClientRect().top ?? origin.top;
        frame.style.setProperty('--writer-even', String((first + row) % 2));
        frame.style.setProperty('--writer-dx', origin.left - anchor.left + 'px');
        frame.style.setProperty('--writer-dy', top - anchor.top + 'px');
      }
    }
    return moved;
  };
  layout.restore = restore;
  return layout;
}
