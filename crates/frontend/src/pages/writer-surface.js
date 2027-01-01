// Writer owns this contenteditable subtree. Imported text is always assigned
// through textContent; neither imported HTML nor document URLs become markup.
const clone = value => value === undefined ? undefined : JSON.parse(JSON.stringify(value));
const finite = (value, fallback = 0, min = -10000, max = 10000) =>
  value != null && Number.isFinite(Number(value)) ? Math.min(max, Math.max(min, Number(value))) : fallback;
const key = value => JSON.stringify(value, (_name, item) => item && typeof item === 'object' && !Array.isArray(item)
  ? Object.keys(item).sort().reduce((out, name) => { out[name] = item[name]; return out; }, {}) : item);
const freshId = () => crypto.randomUUID();
const isElement = node => node?.nodeType === Node.ELEMENT_NODE;
const safeLink = value => typeof value === 'string' && /^(https?:|mailto:)/i.test(value) && !/[\u0000-\u0020]/.test(value);
const plainRun = text => ({text, bold:false, italic:false, underline:false, strikethrough:false,
  font_family:null, font_size:null, color:null, background_color:null, link:null, superscript:false, subscript:false});
const paragraph = () => ({type:'Paragraph', id:freshId(), runs:[], alignment:'Left',
  spacing:{before:0, after:8, line_height:1.15}});
const inlineObject = run => run?.note || run?.picture || run?.field;
const renderedBlocks = new WeakMap();
const generatedBlocks = new WeakMap();

function imageSource(value) {
  if (typeof value !== 'string') return null;
  if (/^data:image\/(png|jpeg|gif|webp);base64,[a-z0-9+/=\s]+$/i.test(value)) return value;
  try {
    const url = new URL(value, location.href);
    if (url.origin === location.origin && /^\/(api\/v1\/files\/|assets\/|icons\/)/.test(url.pathname)) return url.href;
  } catch (_) { /* show the supplied alternative text */ }
  return null;
}
function applyFontFamily(element, family) {
  if (typeof family === 'string' && family.trim()) {
    element.style.fontFamily = `${family}, "Microsoft YaHei", "Noto Sans CJK SC", sans-serif`;
  }
}
function applyRunStyle(element, run) {
  if (run.rtl) element.dir = 'rtl';
  element.style.fontWeight = run.bold ? '700' : '400';
  element.style.fontStyle = run.italic ? 'italic' : 'normal';
  element.style.textDecoration = [run.underline && 'underline', run.strikethrough && 'line-through'].filter(Boolean).join(' ') || 'none';
  applyFontFamily(element, run.font_family);
  if (run.font_size != null) element.style.fontSize = `${finite(run.font_size, 12, 1, 400)}pt`;
  element.style.color = typeof run.color === 'string' && CSS.supports('color', run.color) ? run.color : '#000000';
  if (typeof run.background_color === 'string' && CSS.supports('color', run.background_color)) element.style.backgroundColor = run.background_color;
  if (run.superscript) element.style.verticalAlign = 'super';
  else if (run.subscript) element.style.verticalAlign = 'sub';
}
function styleLineRun(element, offset) {
  if (offset == null) return;
  element.style.verticalAlign = 'top';
  element.style.position = 'relative';
  element.style.top = `${offset}pt`;
  element.style.lineHeight = 'inherit';
}
const pictures = new WeakMap();
const noteBodies = new WeakMap();
// Calculated text stays out of the editable model. Drafts keep paragraph IDs
// when rows move, so moving a cell cannot give its field a neighbor's result.
const noteFields = new WeakMap();

function updateNoteFields(container, results) {
  for (const span of container.querySelectorAll('[data-writer-field]')) {
    const paragraph = renderedBlocks.get(span.closest('p'))?.model;
    const text = results?.get(paragraph?.id + '/' + span.dataset.writerRun) ?? '?';
    if (span.textContent !== text) span.textContent = text;
  }
}

// Keep images, runs and child tables out of the grid sent to Rust. Each
// nested table has its own defaults and its own list of real (non-gap) cells.
function paintTables(tables, measure) {
  if (!tables.length) return;
  const grids = tables.map(({block,painted}) => ({
    id:block.id, sizing:block.sizing, borders:block.borders, column_widths:block.column_widths || [],
    rows:!painted ? [] : block.rows.map(({grid_before, grid_after, cells}) => ({
      grid_before, grid_after,
      cells:cells.map(({layout, col_span, row_span}) => ({layout, col_span, row_span, blocks:[]}))
    }))
  }));
  const styles = JSON.parse(measure('tables:' + JSON.stringify(grids)));
  styles.forEach(([[style, widths], borders], i) => {
    const {element, cells} = tables[i];
    element.style.cssText += ';' + style;
    if (widths.length) {
      const columns = document.createElement('colgroup');
      for (const width of widths) {
        const column = document.createElement('col');
        column.style.width = width;
        columns.append(column);
      }
      element.prepend(columns);
    }
    borders.forEach((css, j) => {
      if (css) cells[j].style.cssText += css;
    });
  });
}

// A draft uses the same nested blocks as the preview. Only individual text
// runs are editable, so a selection cannot erase a cell, marker, or picture.
function noteContent(container, note, measure, source = note) {
  const formats = formatMap(note.paragraph_formats);
  const batch = {tables:[], markers:[]};
  for (const block of note.blocks) container.append(renderBlock(block, formats, 0, null, batch));
  paintTables(batch.tables, measure);
  updateNoteFields(container, noteFields.get(source));
  layoutPictures(container, measure, true);
}

function editNote(surface, marker, note, measure) {
  if (surface.noteDialog || !surface.enabled || surface.composing) return;
  const generation = surface.generation;
  const labels = surface.noteLabels;
  const tracking = surface.tracking;
  const dialog = document.createElement('dialog');
  dialog.className = 'writer-note-editor';
  const title = document.createElement('h2');
  title.textContent = labels[note.kind] + ' ' + marker.dataset.writerLabel;
  dialog.setAttribute('aria-label', title.textContent);
  const body = document.createElement('div');
  const draft = clone(note);
  const tools = document.createElement('div');
  tools.className = 'writer-note-tools';
  body.className = 'writer-note-content';
  const message = document.createElement('div');
  message.setAttribute('role', 'status');
  const actions = document.createElement('footer');
  const cancel = document.createElement('button');
  const apply = document.createElement('button');
  cancel.textContent = labels.cancel;
  apply.textContent = labels.apply;
  cancel.onclick = () => dialog.close();
  actions.append(cancel, apply);
  dialog.append(title, tools, body, message, actions);
  let dirty = false, selected = null, merging = false;
  const address = td => {
    const table = renderedBlocks.get(td.closest('table')).model;
    const tr = td.parentElement;
    const row = tr.rowIndex;
    const cell = td.cellIndex - (tr.cells[0].hasAttribute('data-writer-gap') ? 1 : 0);
    return {table, row, cell, owner:table.rows[row].cells[cell]};
  };
  const buttons = {};
  const select = td => {
    selected?.removeAttribute('data-selected');
    selected = td;
    if (td) td.dataset.selected = '';
    merging = false;
    message.textContent = '';
    if (!buttons.merge) return;
    buttons.merge.setAttribute('aria-pressed', 'false');
    for (const button of Object.values(buttons)) button.disabled = !td;
    if (!td) return;
    const {table,owner} = address(td);
    buttons.split.disabled = owner.row_span === 1 && owner.col_span === 1;
    buttons.delete_row.disabled = table.rows.length === 1;
    buttons.delete_column.disabled = table.column_widths.length === 1;
  };
  const change = (op, end) => {
    if (!selected || surface.tracking) return;
    if (op === 'merge' && !end) {
      merging = !merging;
      buttons.merge.setAttribute('aria-pressed', String(merging));
      message.textContent = merging ? labels.opposite : '';
      return;
    }
    const {table, row, cell} = address(selected);
    const command = {op};
    if (end) {
      const target = address(end);
      if (target.table !== table) {
        message.textContent = labels.opposite;
        return;
      }
      command.end_row = target.row;
      command.end_cell = target.cell;
    }
    const result = surface.editTable(JSON.stringify({table, row, cell, command}));
    if (!result) {
      select(selected);
      message.textContent = labels.invalid;
      return;
    }
    Object.assign(table, JSON.parse(result));
    dirty = true;
    const scroll = body.scrollTop;
    render();
    surface.refreshNoteFields?.();
    body.scrollTop = scroll;
    const node = [...body.querySelectorAll('table')].find(t => renderedBlocks.get(t).model === table);
    const nextRow = node.rows[Math.min(row, node.rows.length - 1)];
    const cells = [...nextRow.cells].filter(c => !c.hasAttribute('data-writer-gap'));
    const next = cells[Math.min(cell, cells.length - 1)] || node.querySelector('td:not([data-writer-gap])');
    if (next) {
      select(next);
      next.focus({preventScroll:true});
    }
  };
  function render() {
    body.replaceChildren();
    noteContent(body, draft, measure, note);
    for (const p of body.querySelectorAll('p')) {
      const model = renderedBlocks.get(p)?.model;
      const runs = model?.runs ?? [];
      if (runs.every(inlineObject)) {
        const empty = document.createElement('span');
        empty.dataset.writerRun = String(runs.length);
        p.append(empty);
      }
      for (const span of p.children) {
        const index = Number(span.dataset.writerRun);
        if (!Number.isInteger(index) || inlineObject(runs[index])) continue;
        if (span.hasAttribute('href')) {
          span.title = span.getAttribute('href');
          span.removeAttribute('href');
        }
        span.contentEditable = 'plaintext-only';
        span.setAttribute('role', 'textbox');
        span.setAttribute('aria-label', labels.edit);
        span.oninput = () => {
          if (!model && !runs.length) {
            const empty = paragraph();
            empty.runs = runs;
            address(p.closest('td')).owner.blocks.push(empty);
          }
          const run = runs[index] ??= plainRun('');
          // Browsers leave a placeholder break when the last character is deleted.
          const placeholder = span.childNodes.length === 1 && span.firstChild.nodeName === 'BR';
          run.text = placeholder ? '' : span.innerText.replace(/\r\n?/g, '\n');
          if (!surface.tracking && body.querySelector('[style*="--writer-float:"]')) surface.positionTabs(body);
          dirty = true;
        };
      }
    }
    if (dialog.open) surface.positionTabs(body);
    if (!surface.tracking) {
      for (const td of body.querySelectorAll('td:not([data-writer-gap])')) td.tabIndex = 0;
    }
  }
  render();
  if (!surface.tracking && body.querySelector('table')) {
    for (const op of ['row_before','row_after','delete_row','column_before','column_after','delete_column','merge','split']) {
      const button = buttons[op] = document.createElement('button');
      button.textContent = labels[op];
      button.onclick = () => change(op);
      tools.append(button);
    }
    select(null);
    body.onfocusin = body.onclick = body.onkeydown = event => {
      const td = event.target.closest('td:not([data-writer-gap])');
      if (!td) return;
      if (event.type === 'keydown' && (event.target !== td || event.key !== 'Enter')) return;
      if (merging) {
        if (event.type !== 'focusin') {
          event.preventDefault();
          change('merge', td);
        }
      } else if (selected !== td) {
        select(td);
      }
    };
  }
  if (surface.tracking) {
    message.textContent = labels.tracked;
  }
  apply.onclick = () => {
    if (!dirty || key(note) === key(draft)) return dialog.close();
    // A body edit can replace the current model without recreating the
    // marker. Resolve its part-local ID against the live snapshot on commit.
    let count = 0;
    const payload = JSON.stringify(surface.model, (name, value) => {
      if (name !== 'note' || value?.kind !== note.kind || value.id !== note.id) return value;
      count++;
      return draft;
    });
    if (count !== 1 || !surface.enabled || tracking !== surface.tracking || !surface.root.contains(marker)
        || surface.generation !== generation || surface.changed(payload, generation) === generation) {
      message.textContent = labels.stale;
      apply.disabled = true;
      return;
    }
    dialog.close();
  };
  dialog.onclose = () => {
    surface.noteDialog = null;
    dialog.remove();
  };
  noteBodies.set(dialog, note);
  surface.noteDialog = dialog;
  document.body.append(dialog);
  dialog.showModal();
  surface.positionTabs(body);
  surface.refreshNoteFields?.();
}

// Previews and drafts stay outside the editable DOM and paragraph offsets.
function bindNote(surface, marker, measure) {
  const note = noteBodies.get(marker);
  if (!note) return;
  marker.tabIndex = 0;
  marker.setAttribute('aria-haspopup', 'dialog');
  marker.setAttribute('aria-description', surface.noteLabels.edit);
  const hide = () => {
    if (surface.noteMarker !== marker) return;
    surface.preview?.remove();
    surface.preview = surface.noteMarker = surface.placePreview = null;
  };
  const show = () => {
    if (surface.noteMarker === marker || surface.noteDialog) return;
    surface.preview?.remove();
    const popup = document.createElement('div');
    popup.className = 'writer-note-preview';
    popup.setAttribute('role', 'tooltip');
    noteContent(popup, note, measure);
    document.body.append(popup);
    surface.positionTabs(popup);
    surface.placePreview = () => {
      const rect = marker.getBoundingClientRect();
      popup.style.left = Math.max(8, Math.min(rect.left, innerWidth - popup.offsetWidth - 8)) + 'px';
      popup.style.top = (rect.bottom + 8 + popup.offsetHeight <= innerHeight
        ? rect.bottom + 8 : Math.max(8, rect.top - popup.offsetHeight - 8)) + 'px';
    };
    surface.placePreview();
    noteBodies.set(popup, note);
    surface.preview = popup;
    surface.noteMarker = marker;
    surface.refreshNoteFields?.();
  };
  const open = event => {
    event.preventDefault();
    hide();
    editNote(surface, marker, note, measure);
  };
  marker.onfocus = marker.onmouseenter = show;
  marker.onblur = marker.onmouseleave = hide;
  marker.onclick = open;
  marker.onkeydown = event => {
    if (event.key === 'Escape') hide();
    if (event.key === 'Enter' || event.key === ' ') open(event);
  };
}
// The popup has no physical margins. Show paper-relative pictures on
// scaled sheets from the saved layout, keeping the original runs editable.
function notePaper(container, boxes) {
  const frames = container.querySelectorAll('[data-note-box]');
  if (!frames.length) return false;
  container.querySelector(':scope > .writer-note-sheets')?.remove();
  const strip = document.createElement('div');
  strip.className = 'writer-note-sheets';
  const pages = new Map();
  for (const frame of frames) {
    const box = boxes?.[frame.dataset.noteBox];
    frame.style.display = box ? 'none' : 'inline-block';
    if (!box) continue;
    const {page, paper:[width,height], rect:[x,y,w,h]} = box;
    let sheet = pages.get(page);
    if (!sheet) {
      sheet = document.createElement('div');
      sheet.dataset.writerNoteSheet = page;
      sheet.style.aspectRatio = width + '/' + height;
      pages.set(page, sheet);
    }
    const crop = document.createElement('span');
    crop.style.cssText = 'position:absolute;overflow:hidden';
    crop.style.left = 100*x/width + '%';
    crop.style.top = 100*y/height + '%';
    crop.style.width = 100*w/width + '%';
    crop.style.height = 100*h/height + '%';
    crop.style.zIndex = frame.style.zIndex;
    crop.append(frame.firstElementChild.cloneNode());
    sheet.append(crop);
  }
  if (pages.size) {
    for (const page of [...pages.keys()].sort((a,b) => a-b)) {
      const tile = document.createElement('div');
      tile.append(pages.get(page), String(page));
      strip.append(tile);
    }
    container.prepend(strip);
  }
  return true;
}

function layoutPictures(fragment, measure, note = false) {
  let leftInset = 0, topInset = 0;
  const frames = [...fragment.querySelectorAll('[data-writer-picture]')];
  if (note) {
    fragment.style.removeProperty('--note-left');
    fragment.style.removeProperty('--note-top');
  }
  if (note) {
    for (const p of fragment.querySelectorAll('p')) {
      const margin = p.dir === 'rtl' ? p.style.marginInlineEnd : p.style.marginInlineStart;
      if (margin.endsWith('pt')) leftInset = Math.max(leftInset, -parseFloat(margin) * 4 / 3);
    }
  }
  if (!frames.length && !leftInset) return;
  // Measure only geometry. Bitmap bytes stay on the JS side.
  const batch = frames.map(frame => {
    const picture = pictures.get(frame);
    return {...picture, image:{...picture.image, url:'', alt_text:''}};
  });
  const styles = batch.length ? JSON.parse(measure((note ? 'note-pictures:' : '') + JSON.stringify(batch))) : [];
  const pictureCounts = new Map();
  frames.forEach((frame, i) => {
    if (!styles[i]) return;
    frame.style.cssText = styles[i][0];
    frame.firstElementChild.style.cssText = styles[i][1];
    frame.toggleAttribute('data-binding-wrap', styles[i][3]);
    if (!note) return;
    const p = frame.closest('p');
    const ordinal = pictureCounts.get(p) || 0;
    pictureCounts.set(p, ordinal + 1);
    if (styles[i][4]) {
      frame.dataset.noteBox = p.dataset.writerBlockId + '/' + ordinal;
      // Until layout is available show the crop inline, never stale coordinates.
      frame.style.position = 'relative';
      frame.style.inset = 'auto';
      frame.style.margin = '0';
    } else if (styles[i][2]) {
      const [left, top, right, bottom] = styles[i][2];
      leftInset = Math.max(leftInset, -left);
      topInset = Math.max(topInset, -top);
      // Give the column its own positioning box. The paragraph keeps its
      // signed margins and remains the editable owner of all runs.
      let column = p.parentElement;
      if (!column.classList.contains('writer-note-anchor')) {
        column = document.createElement('div');
        column.className = 'writer-note-anchor';
        column.style.position = 'relative';
        p.style.position = 'static';
        p.replaceWith(column);
        column.append(p);
      }
      column.style.minWidth = Math.max(parseFloat(column.style.minWidth) || 0, right) + 'px';
      column.style.setProperty('--note-bottom', Math.max(parseFloat(column.style.getPropertyValue('--note-bottom')) || 0, bottom) + 'px');
    }
  });
  // The editor has no paper margins. Make room outside the column without
  // shifting any image relative to its anchor or changing the saved offset.
  if (leftInset) fragment.style.setProperty('--note-left', leftInset + 'px');
  if (topInset) fragment.style.setProperty('--note-top', topInset + 'px');
}
function noteText(blocks, fields) {
  return blocks.map(block => block.type === 'Table'
    ? block.rows.map(row => row.cells.map(cell => noteText(cell.blocks, fields)).join('\t')).join('\n')
    : block.runs.map((r, i) => {
      if (!r.field) return r.picture ? '[' + r.picture.image.alt_text + ']' : r.text;
      const key = block.id + '/' + i;
      if (!fields.has(key)) fields.set(key, '?');
      return fields.get(key);
    }).join('')
  ).join('\n');
}
function appendRuns(parent, runs) {
  for (const [index, run] of (Array.isArray(runs) ? runs : []).entries()) {
    const element = document.createElement(safeLink(run.link) ? 'a' : 'span');
    element.className = 'writer-surface-run';
    element.dataset.writerRun = String(index);
    if (safeLink(run.link)) element.href = run.link;
    if (run.field) {
      applyRunStyle(element, run);
      element.dataset.writerField = JSON.stringify(run.field);
      element.contentEditable = 'false';
      element.textContent = '1';
    } else if (run.note) {
      element.dataset.writerNote = run.note.kind;
      if (run.note.language) element.lang = run.note.language;
      element.contentEditable = 'false';
      const fields = new Map();
      const label = noteText(run.note.blocks, fields);
      if (fields.size) noteFields.set(run.note, fields);
      noteBodies.set(element, run.note);
      element.setAttribute('aria-label', label);
      element.setAttribute('role', 'doc-noteref');
    } else if (run.picture) {
      parent.style.position = 'relative';
      parent.style.isolation = 'isolate';
      element.dataset.writerPicture = '';
      element.contentEditable = 'false';
      pictures.set(element, run.picture);
      const img = document.createElement('img');
      const source = imageSource(run.picture.image.url);
      if (source) img.src = source;
      img.alt = run.picture.image.alt_text || '';
      element.append(img);
    } else {
      applyRunStyle(element, run);
      const text = String(run.text ?? '');
      if (!/[\f\v]/.test(text)) element.textContent = text;
      else {
        for (const part of text.split(/([\f\v])/)) {
          if (!part) continue;
          if (part !== '\f' && part !== '\v') { element.append(part); continue; }
          const marker = document.createElement('span');
          marker.contentEditable = 'false';
          marker.dataset.writerRunBreak = part === '\f' ? 'page' : 'column';
          marker.setAttribute('aria-label', part === '\f' ? 'Page break' : 'Column break');
          marker.style.display = 'block';
          marker.style.breakAfter = marker.dataset.writerRunBreak;
          element.append(marker);
        }
      }
    }
    parent.append(element);
  }
  if (!parent.childNodes.length) parent.append(document.createElement('br'));
}
function formatMap(formats = []) {
  return new Map(formats.map(f => [f.block_id, f]));
}
// Send a single compact batch per render. The shared Rust layout engine
// needs to know whether a run is empty, but does not need its actual text.
function measureParagraphs(batch, metrics, measure) {
  if (!batch.length) return;
  const describe = run => ({text:run.text ? 'x' : '', font_family:run.font_family, font_size:run.font_size});
  const paragraphs = batch.map(({runs, format, spacing, marker}) => ({
    runs:runs.map(describe), marker:marker && describe(marker),
    format:{line_height_pt:format.line_height_pt, line_height_at_least:!!format.line_height_at_least},
    spacing:{before:0, after:0, line_height:finite(spacing.line_height,1.15,.5,10)},
  }));
  const lines = JSON.parse(measure(JSON.stringify({metrics, paragraphs})));
  lines.forEach((line, i) => {
    if (!line) return;
    const {element, runs} = batch[i];
    element.style.fontFamily = line.family;
    element.style.fontSize = `${line.size}pt`;
    element.style.lineHeight = `${line.line}pt`;
    for (const child of element.children) {
      if (child.dataset.writerNumbering) styleLineRun(child, line.marker);
      const index = child.dataset.writerRun;
      if (index != null && !runs[index].picture && !runs[index].superscript && !runs[index].subscript) styleLineRun(child, line.offsets[index]);
    }
  });
}

function blockStyle(element, block, formats, batch, marker) {
  const format = formats.get(String(block.id)) || {};
  if (format.tabs?.length || block.runs?.some(r => r.text?.includes('\t'))) {
    element.dataset.writerTabs = JSON.stringify(format.tabs || []);
  }
  if (format.keep_next != null || block.type === 'Heading') {
    element.style.breakAfter = format.keep_next === false ? 'auto' : 'avoid';
  }
  const spacing = format.spacing || block.spacing || (block.type === 'Heading'
    ? {before:12, after:8, line_height:1.2} : {});
  const runs = block.runs || [];
  // em indents and relative line height resolve on the paragraph itself.
  // A mixed paragraph must not restyle text with no explicit size.
  // Match the print paragraph's baseline. Mixing the default paragraph
  // font with a single run font can grow every exact line by a pixel.
  const exact = format.line_height_pt != null && !format.line_height_at_least;
  const text = runs.filter(r => !r.picture && !(exact && (r.note ||
    (r.field && r.font_size == null && r.font_family == null))));
  const size = text[0]?.font_size;
  if (size != null && text.every(r => r.font_size === size)) element.style.fontSize = finite(size,11,1,400)+'pt';
  const family = text[0]?.font_family;
  if (exact && family && text.every(r => r.font_family === family)) applyFontFamily(element, family);
  batch?.lines?.push({element, runs, format, spacing, marker});
  element.style.marginBlockStart = `${finite(spacing.before, 0, 0, 1000)}pt`;
  element.style.marginBlockEnd = `${finite(spacing.after, 8, 0, 1000)}pt`;
  element.style.lineHeight = format.line_height_pt != null
    ? `${finite(format.line_height_pt, 14, 1, 1000)}pt`
    : spacing.line_height === 1 ? 'normal' : String(finite(spacing.line_height, 1.15, 0.5, 10));
  const alignment = String(format.alignment || block.alignment || 'Left').toLowerCase();
  const rtl = !!format.direction?.rtl;
  if (format.direction) element.dir = rtl ? 'rtl' : 'ltr';
  const side = rtl ? {left:'right', right:'left'} : {};
  element.style.textAlign = ['left','center','right','justify'].includes(alignment)
    ? side[alignment] || alignment : 'start';
  const distance = (chars, points) => chars == null
    ? `${finite(points, 0, -1000, 1000)}pt`
    : `${finite(chars, 0, -100, 100)}em`;
  element.style.marginInlineStart = distance(format.start_indent_chars, format.start_indent_pt);
  element.style.marginInlineEnd = distance(format.end_indent_chars, format.end_indent_pt);
  element.style.textIndent = distance(format.first_line_indent_chars, format.first_line_indent_pt);
  if (format.numbering_label) {
    const label = document.createElement('span');
    label.dataset.writerNumbering = 'true';
    label.contentEditable = 'false';
    label.className = 'writer-numbering-label';
    label.textContent = format.numbering_label;
    element.append(label);
  }
}
function renderListItems(parent, items, batch) {
  const imported = (items || []).some(item => item.layout);
  if (imported) { parent.style.paddingLeft = '0'; parent.style.margin = '0'; }
  for (const [index, item] of (items || []).entries()) {
    const li = document.createElement('li');
    li.className = 'writer-surface-list-item';
    const text = document.createElement('div');
    text.dataset.writerListText = 'true';
    if (item.layout) {
      li.style.listStyle = 'none';
      const format = item.layout.format || {};
      if (format.block_id) text.dataset.writerListId = format.block_id;
      const label = item.layout.label_font_family ? {text:format.numbering_label,font_family:item.layout.label_font_family,font_size:item.layout.label_font_size} : null;
      blockStyle(text, {id:format.block_id, spacing:item.layout.spacing,runs:item.runs}, new Map([[String(format.block_id),format]]), batch, label);
      if (format.contextual_spacing && items[index + 1]?.layout?.format?.contextual_spacing) text.style.marginBottom = '0pt';
      const marker = text.querySelector('[data-writer-numbering]');
      if (marker && item.layout.label_font_family) {
        marker.style.fontFamily = item.layout.label_font_family;
        if (item.layout.label_font_size != null) marker.style.fontSize = `${finite(item.layout.label_font_size,12,1,1000)}pt`;
      }
      if (marker) batch.markers.push([marker, item.layout]);
    }
    appendRuns(text, item.runs);
    li.append(text);
    if (item.children?.length) {
      const nested = document.createElement(parent.tagName.toLowerCase());
      renderListItems(nested, item.children, batch);
      li.append(nested);
    }
    parent.append(li);
  }
}
const writingModes = {
  VerticalRl:'vertical-rl', BottomUp:'sideways-lr',
  VerticalRlRotated:'vertical-rl', VerticalLrRotated:'vertical-lr',
};

function applyFlow(element, flow) {
  if (!Object.hasOwn(writingModes, flow)) return;
  element.style.writingMode = writingModes[flow];
  if (flow.endsWith('Rotated')) element.style.textOrientation = 'sideways';
}

function renderBlock(block, formats, depth = 0, index = null, batch) {
  if (depth > 32) return document.createTextNode('Document nesting limit reached');
  let element;
  switch (block.type) {
    case 'Paragraph': case 'Heading': {
      element = document.createElement(block.type === 'Heading' ? `h${finite(block.level, 1, 1, 6)}` : 'p');
      blockStyle(element, block, formats, batch);
      appendRuns(element, block.runs);
      if (formats.get(String(block.id))?.line_height_at_least) {
        // A minimum is the paragraph strut; each run also contributes its natural line box.
        for (const run of element.children) run.style.lineHeight = 'normal';
        element.style.lineHeight = `max(1em, ${element.style.lineHeight})`;
      }
      break;
    }
    case 'List':
      element = document.createElement(block.ordered ? 'ol' : 'ul');
      renderListItems(element, block.items, batch);
      break;
    case 'Table': {
      element = document.createElement('table');
      element.className = 'writer-surface-table';
      element.style.writingMode = 'horizontal-tb';
      element.style.textOrientation = 'mixed';
      const rows = block.rows || [];
      const cells = [];
      let painted = !!block.borders;
      let headers = 0;
      while (rows[headers]?.repeat_header) headers++;
      // Never put a tbody boundary inside a vertical merge. A second
      // merge can start in the last row of the first one.
      let tbody, end = 0;
      for (const [i, row] of rows.entries()) {
        if (i === end) {
          tbody = document.createElement('tbody');
          element.append(tbody);
          end = Math.max(headers, i + 1);
        }
        const tr = document.createElement('tr');
        const gap = width => {
          if (!width) return;
          const td = document.createElement('td');
          td.dataset.writerGap = '';
          td.setAttribute('aria-hidden', 'true');
          td.contentEditable = 'false';
          td.colSpan = width;
          td.style.cssText = 'border:0;padding:0';
          tr.append(td);
        };
        if (row.keep_together) tr.style.breakInside = 'avoid';
        if (row.height) tr.style.height = finite(row.height.twips, 0, 0, 31680) / 20 + 'pt';
        gap(row.grid_before);
        for (const cell of row.cells || []) {
          const td = document.createElement('td');
          cells.push(td);
          painted ||= !!(cell.layout?.borders || cell.layout?.continuation_borders);
          td.colSpan = finite(cell.col_span, 1, 1, 1000);
          td.rowSpan = finite(cell.row_span, 1, 1, 65534);
          end = Math.max(end, i + td.rowSpan);
          // Merges that touch an auto/minimum row still size the table.
          let content = td;
          if (row.height?.exact && rows.slice(i, i + td.rowSpan).every(r => r.height?.exact)) {
            td.style.cssText = 'position:relative;padding:0;vertical-align:top';
            content = document.createElement('div');
            content.dataset.writerFixed = '';
            content.style.cssText = 'position:absolute;inset:0;overflow:clip;display:flow-root';
            td.append(content);
          }
          if (cell.layout) {
            if (cell.layout.text_flow === 'HorizontalRotated') td.dataset.writerRotate = '';
            applyFlow(content, cell.layout.text_flow);
            const align = cell.layout.vertical_alignment;
            if (content === td) td.style.verticalAlign = ({Center:'middle',Bottom:'bottom'})[align] || 'top';
            else content.style.alignContent = ({Center:'safe center',Bottom:'safe end'})[align] || 'start';
            content.style.padding = (cell.layout.padding || [0,5.4,0,5.4]).map(v=>`${finite(v,0,0,1000)}pt`).join(' ');
          }
          if (cell.background_color && CSS.supports('color', cell.background_color)) td.style.backgroundColor = cell.background_color;
          for (const [index, nested] of (cell.blocks || []).entries()) content.append(renderBlock(nested, formats, depth + 1, index, batch));
          if (!content.childNodes.length) content.append(document.createElement('p'));
          tr.append(td);
        }
        gap(row.grid_after);
        tbody.append(tr);
      }
      batch.tables.push({block, element, cells, painted});
      if (headers) element.dataset.writerHead = String(headers);
      break;
    }
    case 'Image': {
      element = document.createElement('figure');
      element.contentEditable = 'false';
      element.style.textAlign = String(block.alignment || 'Left').toLowerCase();
      const source = imageSource(block.url);
      if (source) {
        const image = document.createElement('img');
        image.src = source;
        image.alt = String(block.alt_text || 'Document image');
        if (block.width != null) image.style.width = `${finite(block.width, 100, 1, 10000)}px`;
        if (block.height != null) image.style.height = `${finite(block.height, 100, 1, 10000)}px`;
        image.style.maxWidth = '100%';
        image.style.display = 'inline-block';
        element.append(image);
      } else {
        element.className = 'writer-image-placeholder';
        element.textContent = String(block.alt_text || 'Image not loaded');
      }
      break;
    }
    case 'CodeBlock':
      element = document.createElement('pre');
      element.textContent = String(block.code || '');
      break;
    case 'Blockquote':
      element = document.createElement('blockquote');
      for (const [index, nested] of (block.blocks || []).entries()) element.append(renderBlock(nested, formats, depth + 1, index, batch));
      break;
    case 'HorizontalRule': element = document.createElement('hr'); element.contentEditable = 'false'; break;
    case 'ColumnBreak':
      element = document.createElement('div');
      element.className = 'writer-column-break';
      element.style.cssText = 'break-after:column;height:0;min-height:0';
      element.contentEditable = 'false';
      element.setAttribute('aria-label', 'Column break');
      break;
    case 'PageBreak':
      element = document.createElement('div');
      element.className = 'writer-page-break';
      element.contentEditable = 'false';
      element.setAttribute('aria-label', 'Page break');
      break;
    default:
      element = document.createElement('div');
      element.contentEditable = 'false';
      element.textContent = `Unsupported block: ${String(block.type || '')}`;
  }
  element.classList.add('writer-surface-block');
  element.dataset.writerBlockId = String(block.id || '');
  if (index != null) element.dataset.writerBlockIndex = String(index);
  element.dataset.writerType = block.type || 'Paragraph';
  renderedBlocks.set(element, {model:block});
  return element;
}
function applyInlineStyle(run, element, original = null) {
  const tag = element.tagName;
  if (tag === 'B' || tag === 'STRONG') run.bold = true;
  if (tag === 'I' || tag === 'EM') run.italic = true;
  if (tag === 'U') run.underline = true;
  if (tag === 'S' || tag === 'STRIKE' || tag === 'DEL') run.strikethrough = true;
  if (tag === 'SUP') { run.superscript = true; run.subscript = false; }
  if (tag === 'SUB') { run.subscript = true; run.superscript = false; }
  if (tag === 'A') run.link = safeLink(element.getAttribute('href')) ? element.getAttribute('href') : null;
  if (element.dataset.writerUnlink) run.link = null;
  if (tag === 'FONT' && element.getAttribute('face')) run.font_family = element.getAttribute('face');
  const style = element.style;
  let expected = null;
  if (original) {
    const normalized = document.createElement('span');
    applyRunStyle(normalized, original);
    expected = normalized.style;
  }
  const changed = name => !expected || style[name] !== expected[name];
  if (style.fontWeight) run.bold = style.fontWeight === 'bold' || Number(style.fontWeight) >= 600;
  if (style.fontStyle) run.italic = style.fontStyle === 'italic';
  if (style.fontFamily && changed('fontFamily')) run.font_family = style.fontFamily;
  if (style.fontSize && changed('fontSize')) {
    const size = parseFloat(style.fontSize);
    if (Number.isFinite(size)) {
      const points = style.fontSize.endsWith('pt') ? size : size * 0.75;
      // Chrome can rewrite 22pt to 29.3333px during editing. This is a CSSOM
      // representation change, not an intentional document size edit.
      if (run.font_size == null || Math.abs(points - Number(run.font_size)) >= 0.01) run.font_size = points;
    }
  }
  if (style.color && changed('color')) run.color = style.color;
  if (style.backgroundColor && changed('backgroundColor')) {
    const fill = style.backgroundColor;
    run.background_color = fill === 'transparent' || fill === 'rgba(0, 0, 0, 0)' ? null : fill;
  }
  if (style.textDecorationLine || style.textDecoration) {
    const decoration = style.textDecorationLine || style.textDecoration;
    run.underline = decoration.includes('underline');
    run.strikethrough = decoration.includes('line-through');
  }
  if (style.verticalAlign) { run.superscript = style.verticalAlign === 'super'; run.subscript = style.verticalAlign === 'sub'; }
  return run;
}
function readRuns(element, originals) {
  const result = [];
  const origins = [];
  const walk = (node, inherited, depth = 0, origin = null) => {
    if (depth > 64) return;
    if (node.nodeType === Node.TEXT_NODE) {
      if (node.nodeValue) {
        const run = clone(inherited);
        run.text = node.nodeValue;
        const last = result[result.length - 1];
        if (last && origins[origins.length - 1] === origin && key({...last, text:''}) === key({...run, text:''})) last.text += run.text;
        else { result.push(run); origins.push(origin); }
      }
      return;
    }
    if (!isElement(node) || node.dataset.writerNumbering) return;
    if (node.dataset.writerRunBreak) {
      result.push({...inherited, text:node.dataset.writerRunBreak === 'page' ? '\f' : '\v'});
      origins.push(origin);
      return;
    }
    if (node.matches('[data-writer-picture],[data-writer-note],[data-writer-field]')) {
      const original = originals?.[Number(node.dataset.writerRun)];
      if (inlineObject(original)) {
        result.push(original);
        origins.push(Number(node.dataset.writerRun));
      }
      return;
    }
    if (node.contentEditable === 'false') return;
    let run = clone(inherited);
    const index = node.dataset.writerRun;
    const original = index !== undefined ? originals?.[Number(index)] : null;
    if (original) run = clone(original);
    if (original) origin = Number(index);
    run.text = '';
    applyInlineStyle(run, node, original);
    if (node.tagName === 'BR') { result.push({...run, text:'\n'}); origins.push(origin); return; }
    for (const child of node.childNodes) walk(child, run, depth + 1, origin);
  };
  const base = clone(originals?.find(run => !inlineObject(run)) || plainRun(''));
  for (const child of element.childNodes) walk(child, base);
  // An empty paragraph's placeholder BR is not document text.
  if (result.length === 1 && result[0].text === '\n' && element.textContent === '') result[0].text = '';
  return result.length ? result : [{...base, text:''}];
}
function readListItems(element, originals) {
  return Array.from(element.children).filter(child => child.tagName === 'LI').map((li, index) => {
    const item = clone(originals?.[index] || {runs:[], children:[]});
    const text = Array.from(li.children).find(child => child.dataset.writerListText);
    item.runs = readRuns(text || li, item.runs);
    const nested = Array.from(li.children).find(child => child.tagName === 'UL' || child.tagName === 'OL');
    item.children = nested ? readListItems(nested, item.children) : [];
    return item;
  });
}
function readBlocks(container, originals, seen = new Set(), depth = 0, formatCopies = []) {
  if (depth > 32) return clone(originals || []);
  const byId = new Map((originals || []).filter(item => item.id).map(item => [String(item.id), item]));
  const result = [];
  const nodes = depth ? container.childNodes : Array.from(container.childNodes)
    .flatMap(node => node.dataset?.writerColumns ? Array.from(node.childNodes) : [node])
    .flatMap(node => node.dataset?.writerTrack ? Array.from(node.childNodes) : [node]);
  for (const node of nodes) {
    if (node.nodeType === Node.TEXT_NODE) {
      if (node.nodeValue) result.push({...paragraph(), runs:[plainRun(node.nodeValue)]});
      continue;
    }
    if (!isElement(node) || node.dataset.writerNumbering || node.dataset.writerDecoration) continue;
    const id = node.dataset.writerBlockId;
    const original = generatedBlocks.get(node) || byId.get(id) || originals?.[Number(node.dataset.writerBlockIndex)];
    const rendered = renderedBlocks.get(node);
    if (rendered && node.outerHTML === rendered.html && (!rendered.model.id || !seen.has(rendered.model.id))) {
      if (rendered.model.id) seen.add(rendered.model.id);
      result.push(rendered.model);
      continue;
    }
    const block = clone(original || paragraph());
    const duplicatesId = block.id && seen.has(block.id);
    if (duplicatesId || !original) {
      const sourceId = duplicatesId ? block.id : node.previousElementSibling?.dataset.writerBlockId;
      if (duplicatesId) block.id = freshId();
      // Enter may clone both the original identity and its noneditable number
      // label. A new paragraph gets its own stable identity and layout record,
      // while the original paragraph keeps its original numbering label.
      node.dataset.writerBlockId = block.id;
      for (const label of node.querySelectorAll('[data-writer-numbering]')) label.remove();
      generatedBlocks.set(node, clone(block));
      if (sourceId) formatCopies.push({sourceId:String(sourceId), targetId:String(block.id)});
    }
    if (block.id) seen.add(block.id);
    if (original && node.contentEditable === 'false') {
      // Untouched images, page breaks and unknown block types are opaque.
    } else if (node.tagName === 'TABLE' && block.type === 'Table') {
      const rows = Array.from(node.rows);
      block.rows = rows.map((row, r) => {
        const source = clone(block.rows?.[r] || {cells:[]});
        source.cells = Array.from(row.cells).filter(td => !td.hasAttribute("data-writer-gap")).map((cell, c) => {
          const value = clone(source.cells?.[c] || {blocks:[], col_span:1, row_span:1, background_color:null});
          const content = cell.querySelector(':scope > [data-writer-fixed]') || cell;
          value.blocks = readBlocks(content, value.blocks, seen, depth + 1, formatCopies);
          return value;
        });
        return source;
      });
    } else if ((node.tagName === 'OL' || node.tagName === 'UL') && block.type === 'List') {
      block.ordered = node.tagName === 'OL';
      block.items = readListItems(node, block.items);
    } else if (block.type === 'Image' || block.type === 'ColumnBreak' || block.type === 'PageBreak' || block.type === 'HorizontalRule') {
      // Non-editable structures retain their canonical data and unknown fields.
    } else if (block.type === 'CodeBlock') block.code = node.textContent || '';
    else if (block.type === 'Blockquote' && node.dataset.writerType === 'Blockquote') block.blocks = readBlocks(node, block.blocks, seen, depth + 1, formatCopies);
    else {
      block.type = /^H[1-6]$/.test(node.tagName) ? 'Heading' : 'Paragraph';
      if (block.type === 'Heading') block.level = Number(node.tagName.slice(1));
      else {
        block.alignment ||= 'Left';
        block.spacing ||= {before:0, after:8, line_height:1.15};
      }
      block.runs = readRuns(node, original?.runs);
    }
    result.push(block);
  }
  return result;
}
// Visual header copies contribute no characters to the saved story.
function storyLength(root, range) {
  let length = range ? range.toString().length : root.textContent.length;
  for (const copy of root.querySelectorAll('[data-writer-repeated]')) {
    if (!range || range.intersectsNode(copy)) length -= copy.textContent.length;
  }
  return length;
}
function selectionOffsets(root) {
  const selection = document.getSelection();
  if (!selection?.rangeCount || !root.contains(selection.anchorNode) || !root.contains(selection.focusNode)) return null;
  const offset = (node, position) => {
    const range = document.createRange(); range.selectNodeContents(root); range.setEnd(node, position);
    return storyLength(root, range);
  };
  return [offset(selection.anchorNode, selection.anchorOffset), offset(selection.focusNode, selection.focusOffset)];
}
function selectionCoversText(root) {
  const selection = document.getSelection();
  if (!selection || selection.isCollapsed) return false;
  const offsets = selectionOffsets(root);
  return !!offsets && !selection?.isCollapsed && Math.min(...offsets) === 0 &&
    Math.max(...offsets) === storyLength(root);
}
function restoreOffsets(root, offsets) {
  if (!offsets) return;
  const locate = position => {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    let remaining = position; let last = root;
    while (walker.nextNode()) {
      if (walker.currentNode.parentElement.closest('[data-writer-repeated]')) continue;
      last = walker.currentNode;
      if (remaining <= last.length) return [last, remaining];
      remaining -= last.length;
    }
    return [last, last === root ? 0 : last.length];
  };
  const [anchor, a] = locate(offsets[0]); const [focus, f] = locate(offsets[1]);
  try { document.getSelection()?.setBaseAndExtent(anchor, a, focus, f); } catch (_) { /* changed structure */ }
}

// Use CSS pixels throughout. A landscape page may already have its axes swapped.
function sheetSize(settings = {}) {
  const px = 96 / 25.4;
  let width = finite(settings.width_mm, 210, 20, 2000) * px;
  let height = finite(settings.height_mm, 297, 20, 2000) * px;
  if (settings.orientation === 'Landscape' && width < height) [width, height] = [height, width];
  const margin = edge => Math.abs(finite(settings['margin_' + edge], 25.4,
    edge === 'top' || edge === 'bottom' ? -2000 : 0, 2000)) * px;
  return {width, height, top:margin('top'), bottom:margin('bottom'), left:margin('left'), right:margin('right')};
}

function setSheet(element, sheet) {
  for (const [name, value] of Object.entries(sheet)) {
    const prefix = name === 'width' || name === 'height' ? 'page' : 'margin';
    element.style.setProperty('--writer-' + prefix + '-' + name, value + 'px');
  }
}

// Keep a flat editing surface. Widths must be set before measuring line breaks
// and before recording the original DOM used by the structured edit reader.
function sizeSections(surface, fragment) {
  const paper = surface.root.closest('.writer-page');
  if (!paper) return;
  const base = surface.firstSheet;
  let width = base.width;
  for (const section of surface.sectionHeads.values()) width = Math.max(width, section.sheet.width);
  setSheet(paper, base);
  paper.style.width = paper.style.minWidth = width + 'px';
  paper.toggleAttribute('data-mixed-paper', width !== base.width ||
    [...surface.sectionHeads.values()].some(s => s.sheet.width !== width));
  paper.style.paddingLeft = paper.style.paddingRight = '';
  if (!surface.sectionHeads.size) return;
  // Share only the common horizontal padding. Each block retains its indent
  // within the centered sheet, including groups with explicit column widths.
  const inset = (sheet, side) => (width - sheet.width) / 2 + sheet[side];
  const padding = {left:base.left, right:base.right};
  for (const side of ['left','right']) {
    for (const {sheet} of surface.sectionHeads.values()) padding[side] = Math.min(padding[side], inset(sheet, side));
    paper.style.setProperty('padding-' + side, padding[side] + 'px');
  }
  let sheet = base;
  for (const block of fragment.children) {
    sheet = surface.sectionHeads.get(block)?.sheet || sheet;
    if (sheet !== base) setSheet(block, sheet);
    let extra = 0;
    for (const side of ['left','right']) {
      const offset = inset(sheet, side) - padding[side];
      if (!offset) continue;
      const prop = 'margin-' + side;
      block.style.setProperty(prop, 'calc(' + (block.style.getPropertyValue(prop) || '0px') + ' + ' + offset + 'px)');
      extra += offset;
    }
    if (extra && block.matches('table,figure')) block.style.maxWidth = 'calc(100% - ' + extra + 'px)';
  }
}

// Reserve the bottom and top margins of each intervening page with one
// shaped float. The browser keeps the original inline formatting context,
// including shaping, bidi order and selection across a line wrap.
function flowLines(block, top, pageY, sheet, limit, markers = [], placeBreak) {
  const usable = sheet.height - sheet.top - sheet.bottom;
  const polygon = ['0 0'];
  let bottom = pageY + sheet.height - sheet.bottom - top;
  const margin = sheet.bottom + sheet.top;
  let count = 0;
  // Keep exclusions already measured before a forced break. Counting the
  // intervening margins as new content would add empty sheets at the end.
  const extend = () => {
    let height = block.getBoundingClientRect().height;
    if (usable < 1 || !height || height <= bottom + 0.5 ||
        parseFloat(getComputedStyle(block).lineHeight) > usable) return;
    // Recheck the estimate when intact lines leave unused space.
    while (height > bottom + 0.5 && count < limit) {
      const extra = Math.min(limit - count, Math.ceil((height - bottom) / usable));
      for (let i = 0; i < extra; i++) {
        const start = Math.max(0, bottom);
        const end = bottom + margin;
        polygon.push('0 ' + start + 'px', '100% ' + start + 'px', '100% ' + end + 'px', '0 ' + end + 'px');
        bottom += sheet.height;
      }
      count += extra;
      block.dataset.writerFlow = '';
      block.style.setProperty('--writer-flow-height', bottom - usable + 'px');
      block.style.setProperty('--writer-flow-shape', 'polygon(' + polygon.join(',') + ')');
      const measured = block.getBoundingClientRect().height;
      if (measured <= height) break;
      height = measured;
    }
  };
  for (const marker of markers) marker.style.height = '0px';
  for (const marker of markers) {
    extend();
    if (!placeBreak(marker)) return;
  }
  extend();
}

// Repetitions are visual furniture. They must not participate in editing,
// field ordinals, the table's DOM row indices or the saved model.
function tableHead(table, paper) {
  const count = Math.min(table.rows.length, Number(table.dataset.writerHead));
  if (!count) return null;
  const rect = table.getBoundingClientRect();
  const wrapper = document.createElement('div');
  wrapper.className = 'writer-repeat writer-body';
  wrapper.inert = true;
  wrapper.style.left = rect.left - paper.getBoundingClientRect().left + 'px';
  wrapper.style.width = rect.width + 'px';
  const copy = document.createElement('table');
  copy.style.cssText = 'width:100%;table-layout:fixed';
  if (table.firstElementChild.tagName === 'COLGROUP') copy.append(table.firstElementChild.cloneNode(true));
  const rows = copy.createTBody();
  // A header cell can own slots in data rows. Keep that merge intact in
  // the editor, and restrict only the visual copy to the marked rows.
  for (let i = 0; i < count; i++) {
    const original = table.rows[i];
    const row = original.cloneNode(true);
    for (const cell of row.cells) {
      cell.rowSpan = Math.min(cell.rowSpan, count - i);
      cell.style.boxSizing = 'border-box';
      cell.style.width = original.cells[cell.cellIndex].getBoundingClientRect().width + 'px';
    }
    rows.append(row);
  }
  for (const node of rows.querySelectorAll('[id]')) node.removeAttribute('id');
  wrapper.append(copy);
  // Clamping a merge can make the repeated row taller than its source.
  // Measure once per table, then reuse the detached template on every page.
  wrapper.style.top = '0';
  paper.append(wrapper);
  const height = rows.getBoundingClientRect().height;
  wrapper.remove();
  return {wrapper, height, count};
}

// First measure content pages without parity sheets. The shared Rust page
// plan then inserts blank pages and resolves logical numbers and fields.
function layoutPages(surface, measure, seen = new Set()) {
  if (!surface.root || !surface.model || surface.destroyed) return;
  const root = surface.root;
  for (const node of root.querySelectorAll('[data-writer-flow]')) {
    delete node.dataset.writerFlow;
    node.style.removeProperty('--writer-flow-height');
    node.style.removeProperty('--writer-flow-shape');
  }
  for (const group of root.querySelectorAll('[data-writer-row-gap]')) {
    delete group.dataset.writerRowGap;
    group.style.removeProperty('--writer-row-gap');
  }
  for (const table of root.querySelectorAll('table')) table.style.removeProperty('clip-path');
  if (root.querySelector('[data-writer-column-flow],[data-writer-balance]')) {
    const offsets = selectionOffsets(root);
    if (surface.layoutColumns(root, surface.positionTabs)) restoreOffsets(root, offsets);
  } else surface.positionTabs();
  const paper = root.closest('.writer-page');
  if (!paper) return;
  for (const gap of root.querySelectorAll('[data-writer-decoration="gap"]')) gap.remove();
  // Restoring scroll position can move the paper as we resize each break.
  // Measure both rectangles in the same layout, including on field reflow.
  const offsetY = rect => rect.top - paper.getBoundingClientRect().top;
  const layout = surface.model.professional || {};
  const sections = [[0, layout.first_section || {}, false]];
  const sectionOf = new WeakMap();
  const heads = [];
  const pages = [];
  const limit = 500;
  let current;
  const advance = (sheet, spacer) => {
    const y = current ? current.y + current.sheet.height : 0;
    current = {sheet, y, spacer};
    pages.push(current);
  };
  advance(surface.firstSheet);
  const advanceTo = (sheet, end) => {
    while (end > current.y + sheet.height - sheet.bottom + 1 && pages.length < limit) advance(sheet);
  };
  const gapBefore = block => {
    const gap = document.createElement('div');
    gap.dataset.writerDecoration = 'gap';
    gap.contentEditable = 'false';
    gap.setAttribute('aria-hidden', 'true');
    gap.style.display = 'flow-root';
    block.before(gap);
    return gap;
  };
  const reach = (spacer, y) => {
    spacer.style.height = Math.max(0, current.y + current.sheet.top - y) + 'px';
  };
  const repeat = [];
  // Sibling cells start on the same physical page. Each nested table has
  // its own cursor and reserves space below all its ancestors' headers.
  const flowTable = (table, sheet) => {
    const usable = sheet.height - sheet.top - sheet.bottom;
    if (usable < 1 || !table.rows.length) return;
    const groups = Array.from(table.tBodies, group => {
      const rect = group.getBoundingClientRect();
      return {group, top:offsetY(rect), height:rect.height};
    });
    const firstPage = pages.length - 1;
    const remaining = limit - pages.length;
    const indexAt = pos => Math.max(0, Math.floor((pos - current.y - sheet.top) / sheet.height));
    let index = indexAt(groups[0].top);
    const pageY = () => current.y + index * sheet.height;
    const head = tableHead(table, paper);
    const next = showHead => {
      index++;
      if (showHead) repeat.push([firstPage + index, sheet.top, head.wrapper]);
    };
    const cuts = ['0 0', '100% 0'];
    let added = 0;
    for (const [i, {group, top, height}] of groups.entries()) {
      if (index >= remaining) break;
      const y = top + added;
      const onlyHead = !i && head && head.count === group.rows.length;
      const first = onlyHead && groups[1] && height + groups[1].height <= usable;
      const required = first ? height + groups[1].height : height;
      const bottom = pageY() + sheet.height - sheet.bottom;
      if (y + required <= bottom + 0.5) continue;
      if (required <= usable) {
        const showHead = i && head && height + head.height <= usable;
        next(showHead);
        const gap = pageY() + sheet.top - y + (showHead ? head.height : 0);
        group.dataset.writerRowGap = '';
        group.style.setProperty('--writer-row-gap', gap + 'px');
        added += gap;
        continue;
      }
      // Do not process a nested paragraph twice. Its nearest table owns
      // both its line exclusions and its row-group boundaries.
      const blocks = Array.from(group.querySelectorAll('table,p,h1,h2,h3,h4,h5,h6'))
        .filter(node => node.parentElement.closest('table') === table);
      const header = !onlyHead && head && blocks.every(node => node.tagName === 'TABLE' ||
        head.height + parseFloat(getComputedStyle(node).lineHeight) <= usable) ? head.height : 0;
      const inset = {...sheet, top:sheet.top + header};
      for (const block of blocks) {
        if (block.tagName === 'TABLE') {
          flowTable(block, inset);
        } else {
          const pos = offsetY(block.getBoundingClientRect());
          const start = Math.max(index, Math.floor((pos - current.y - inset.top) / sheet.height));
          flowLines(block, pos, current.y + start * sheet.height, inset, remaining - start);
        }
      }
      const end = group.getBoundingClientRect().height + y;
      added += end - y - height;
      // Clip continuous cell borders and fills out of running margins.
      const origin = offsetY(table.getBoundingClientRect());
      while (end > pageY() + sheet.height - sheet.bottom + 0.5 && index < remaining) {
        next(header);
        const from = pageY() - sheet.bottom - origin, to = pageY() + inset.top - origin;
        cuts.push('100% ' + from + 'px', '0 ' + from + 'px', '0 ' + to + 'px', '100% ' + to + 'px');
      }
    }
    if (cuts.length > 2) table.style.clipPath = 'polygon(' + cuts.join(',') + ',100% 100%,0 100%)';
  };
  const blocks = Array.from(root.children);
  for (const block of blocks) {
    if (pages.length >= limit) break;
    const head = surface.sectionHeads.get(block);
    const hard = block.classList.contains('writer-page-break');
    if (hard) block.style.height = '0px';
    if (head) {
      if (head.newPage && !block.previousElementSibling?.classList.contains('writer-page-break')) {
        const gap = gapBefore(block);
        advance(head.sheet, gap);
        reach(gap, offsetY(block.getBoundingClientRect()));
      }
      heads.push([block, pages.length - 1, head]);
      sections.push([pages.length - 1, head.layout, false]);
    }
    sectionOf.set(block, sections.length - 1);
    if (block.dataset.writerColumns) {
      for (const track of block.children) {
        const layout = surface.columnHeads.get(track);
        if (layout) {
          heads.push([track, pages.length - 1, {joined:track.dataset.writerColumn !== '0', newPage:true}]);
          sections.push([pages.length - 1, layout, true]);
        }
        sectionOf.set(track, sections.length - 1);
      }
    }
    const rect = block.getBoundingClientRect();
    const y = offsetY(rect);
    const sheet = current.sheet;
    if (hard) {
      const next = surface.sectionHeads.get(block.nextElementSibling);
      advance(next?.sheet || sheet, block);
      reach(block, y);
      continue;
    }
    // During review a break belongs to its run. Do not split the editable
    // paragraph or change revision offsets just to show the accepted layout.
    const inline = block.querySelectorAll('[data-writer-run-break="page"]');
    let end = y + rect.height;
    const usable = sheet.height - sheet.top - sheet.bottom;
    if (inline.length) {
      flowLines(block, y, current.y, sheet, limit - pages.length, inline, marker => {
        const at = offsetY(marker.getBoundingClientRect());
        advanceTo(sheet, at);
        if (pages.length >= limit) return false;
        advance(sheet, marker);
        reach(marker, at);
        return true;
      });
      end = y + block.getBoundingClientRect().height;
    } else if (usable >= 1 && end > current.y + sheet.height - sheet.bottom + 0.5) {
      if (block.tagName === 'TABLE' && block.rows.length) {
        flowTable(block, sheet);
        const last = y + block.getBoundingClientRect().height;
        advanceTo(sheet, last);
        continue;
      }
      if (rect.height > usable && block.matches('p,h1,h2,h3,h4,h5,h6')) {
        flowLines(block, y, current.y, sheet, limit - pages.length);
        end = y + block.getBoundingClientRect().height;
      }
    }
    if (!inline.length && end > current.y + sheet.height - sheet.bottom + 1 &&
        rect.height <= sheet.height - sheet.top - sheet.bottom && y > current.y + sheet.top + 1) {
      const gap = gapBefore(block);
      advance(sheet, gap);
      reach(gap, offsetY(block.getBoundingClientRect()));
    } else {
      // Oversized blocks remain editable as a single continuous DOM subtree.
      advanceTo(sheet, end);
    }
  }
  const {theme, font_charsets} = layout.styles || {};
  const symbols = layout.field_symbols || {};
  const fields = Array.from(root.querySelectorAll('[data-writer-field]'));
  const pageAt = node => {
    const y = offsetY(node.getBoundingClientRect());
    return Math.max(0, pages.findLastIndex(page => page.y <= y));
  };
  // A head may have moved to a fresh sheet during automatic pagination.
  // A field on a shared sheet still belongs to its own logical section.
  heads.forEach(([block, before, head], i) => {
    const start = pageAt(block);
    sections[i+1][0] = start;
    sections[i+1][2] = head.joined || (!head.newPage &&
      start === before && !block.previousElementSibling?.classList.contains('writer-page-break'));
  });
  const position = node => {
    let block = node;
    while (block.parentElement && !sectionOf.has(block)) block = block.parentElement;
    return [sectionOf.get(block) ?? 0, pageAt(node)];
  };
  // Section ownership and physical pages are independent. Re-evaluate after
  // a wrap or edit, including a continuous boundary in the middle of a sheet.
  const markers = Array.from(root.querySelectorAll('[data-writer-note]'));
  if (markers.length) {
    const settings = sections.map(([, section]) => section.note_numbering || {});
    const refs = markers.map(marker => [...position(marker), marker.dataset.writerNote,
      marker.lang || layout.language || layout.east_asia_language || null]);
    const numbers = JSON.parse(measure('notes:' + JSON.stringify([settings, refs])));
    if (markers.some((marker, i) => marker.dataset.writerLabel !== numbers[i])) {
      const key = 'notes:' + JSON.stringify(numbers);
      if (numbers.length === markers.length && !seen.has(key) && seen.size < 8) {
        markers.forEach((marker, i) => { marker.dataset.writerLabel = numbers[i]; });
        seen.add(key);
        return layoutPages(surface, measure, seen);
      }
    }
  }
  const positions = fields.map(position);
  // Same story order as WriterDocument::field_stories. The local pass
  // evaluates bookmarks and sequences. Only print knows where a note splits.
  const notes = [];
  for (const kind of ['footnote','endnote']) {
    for (const marker of root.querySelectorAll('[data-writer-note="' + kind + '"]')) {
      const note = noteBodies.get(marker);
      const results = noteFields.get(note);
      if (!results) continue;
      const page = kind === 'endnote' ? [sections.length - 1, pages.length - 1] : position(marker);
      for (const _ of results) positions.push(page);
      notes.push({marker, note, results});
    }
  }
  const bookmarks = layout.bookmarks || [];
  // Only page positions belong to the DOM. Rust walks the same edited body
  // as PDF and text export, with no image payloads or cached field labels.
  const body = positions.length || bookmarks.length ? surface.model.body : [];
  const [labels = [], values = [], physical = []] = JSON.parse(measure('running:' + JSON.stringify([
    pages.length, !!layout.even_and_odd_headers, sections, {theme, font_charsets}, symbols, positions, [bookmarks, bookmarks.length ? layout.list_series || [] : []], body,
  ], (key, value) => {
    if (key === 'url') return '';
    // Numeric field formats also have a 'picture' key, containing a string.
    if ((!notes.length && key === 'note') || (key === 'picture' && typeof value === 'object')) return undefined;
    return value;
  })));
  if (fields.some((node, i) => node.textContent !== values[i])) {
    const key = JSON.stringify(values);
    if (values.length === positions.length && !seen.has(key) && seen.size < 8) {
      fields.forEach((node, i) => { node.textContent = values[i]; });
      seen.add(key);
      return layoutPages(surface, measure, seen);
    }
    for (const node of fields) node.textContent = '?';
  }
  const paginated = new Set(physical);
  surface.refreshNoteFields = () => {
    const view = surface.noteDialog ?? surface.preview;
    const current = noteBodies.get(view);
    let ordinal = fields.length;
    const panel = view?.querySelector('.writer-note-content') ?? view;
    let needed = panel && notePaper(panel, surface.notePages?.pictures);
    for (const {marker, note, results} of notes) {
      let previous, index;
      for (const key of results.keys()) {
        const paragraph = key.split('/')[0];
        index = previous === paragraph ? index + 1 : 0;
        previous = paragraph;
        const measured = paginated.has(ordinal);
        if (measured && current === note) needed = true;
        results.set(key, (measured ? surface.notePages?.fields[paragraph]?.[index] : values[ordinal]) ?? '?');
        ordinal++;
      }
      marker.setAttribute('aria-label', noteText(note.blocks, results));
      if (current === note) {
        updateNoteFields(view, results);
        if (results.size) surface.positionTabs(panel);
      }
    }
    if (needed) requestNotePages(surface);
  };
  surface.refreshNoteFields();
  let furniture = paper.querySelector(':scope > .writer-page-furniture');
  if (!furniture) {
    furniture = document.createElement('div');
    furniture.className = 'writer-page-furniture';
    furniture.contentEditable = 'false';
    furniture.setAttribute('aria-hidden', 'true');
    paper.append(furniture);
  }
  furniture.replaceChildren();
  const paperWidth = paper.getBoundingClientRect().width;
  let shift = 0;
  const append = (sheet, y, pair) => {
    const page = document.createElement('div');
    page.className = 'writer-physical-page';
    page.style.top = y + 'px';
    page.style.left = (paperWidth - sheet.width) / 2 + 'px';
    page.style.width = sheet.width + 'px';
    page.style.height = sheet.height + 'px';
    if (pair === null) page.dataset.parityBlank = '';
    for (const [edge, kind] of ['header', 'footer'].entries()) {
      const [position, lines] = pair?.[edge] || [];
      if (!lines?.some(line => line.tabs || line.spans.some(([text]) => text))) continue;
      const item = document.createElement('div');
      item.className = 'writer-page-' + kind;
      item.style.cssText = position;
      item.style.left = sheet.left + 'px';
      item.style.right = sheet.right + 'px';
      item.style[edge ? 'bottom' : 'top'] = '0';
      item.style.height = (edge ? sheet.bottom : sheet.top) + 'px';
      for (const {css, tabs, spans} of lines) {
        const line = document.createElement('div');
        line.style.cssText = css;
        if (tabs) line.dataset.writerTabs = tabs;
        for (const [text, style] of spans) {
          const run = document.createElement('span');
          run.style.cssText = style;
          run.textContent = text;
          line.append(run);
        }
        item.append(line);
      }
      page.append(item);
    }
    furniture.append(page);
  };
  let index = 0;
  for (const page of pages) {
    const {sheet, spacer} = page;
    if (labels[index] === null && spacer) {
      append(sheet, page.y + shift, null);
      spacer.style.height = (parseFloat(spacer.style.height) + sheet.height) + 'px';
      shift += sheet.height;
      index++;
    }
    page.y += shift;
    page.even = index % 2;
    append(sheet, page.y, labels[index++]);
  }
  for (const [index, inset, template] of repeat) {
    if (!pages[index]) continue;
    const header = template.cloneNode(true);
    header.style.top = pages[index].y + inset + 'px';
    furniture.append(header);
  }
  surface.positionTabs(furniture);
  paper.style.minHeight = current.y + current.sheet.height + 'px';
  paper.style.paddingBottom = current.sheet.bottom + 'px';
  const wrapPages = [];
  let reflow = false;
  for (const frame of root.querySelectorAll('[data-writer-picture]')) {
    if (!pictures.get(frame)?.anchor) continue;
    const anchor = frame.parentElement.getBoundingClientRect();
    const box = paper.getBoundingClientRect();
    const page = pages.findLast(p => p.y <= anchor.top - box.top + .5) || pages[0];
    const left = box.left + (box.width - page.sheet.width) / 2 + page.sheet.left;
    if (frame.hasAttribute('data-binding-wrap')) {
      const previous = Number(frame.style.getPropertyValue('--writer-even'));
      wrapPages.push(page.even);
      reflow ||= previous !== page.even;
      frame.style.setProperty('--writer-inside', page.even ? 'right' : 'left');
      frame.style.setProperty('--writer-outside', page.even ? 'left' : 'right');
    }
    frame.style.setProperty('--writer-even', String(page.even));
    frame.style.setProperty('--writer-dx', left - anchor.left + 'px');
    frame.style.setProperty('--writer-dy', box.top + page.y + page.sheet.top - anchor.top + 'px');
  }
  if (reflow && seen.size < 8) {
    const key = 'wrap:' + wrapPages.join('');
    if (!seen.has(key)) {
      seen.add(key);
      return layoutPages(surface, measure, seen);
    }
  }
}

// Chromium inserts presentation spacing between adjacent P elements in
// innerText. A whole-surface replacement uses one model paragraph per DOM
// block, including genuinely empty paragraphs.
function replacementText(root) {
  if (root.childNodes.length === 1 && root.firstChild.nodeName === 'BR') return '';
  const lines = [];
  let inline = null;
  for (const node of root.childNodes) {
    if (isElement(node) && /^(P|DIV|H[1-6])$/.test(node.tagName)) {
      if (inline !== null) { lines.push(inline); inline = null; }
      lines.push(readRuns(node, []).map(run => run.text).join(''));
    } else {
      const text = node.nodeName === 'BR' ? '\n' : isElement(node)
        ? readRuns(node, []).map(run => run.text).join('') : node.textContent ?? '';
      inline = (inline ?? '') + text;
    }
  }
  if (inline !== null) lines.push(inline);
  return lines.join('\n');
}

const graphemes = new Intl.Segmenter(undefined, {granularity:'grapheme'});

// Some browsers target just the last combining mark on Backspace. Intervene
// only for partial graphemes, leaving explicit selections and IME edits alone.
function deletePartialGrapheme(event, root) {
  const selection = document.getSelection();
  if (!event.cancelable || event.isComposing || !selection?.isCollapsed) return false;
  const ranges = event.getTargetRanges();
  if (ranges.length !== 1) return false;
  const {startContainer:node, endContainer, startOffset, endOffset} = ranges[0];
  if (node !== endContainer || node.nodeType !== Node.TEXT_NODE || startOffset >= endOffset ||
      !root.contains(node) || !node.parentElement.closest('[data-writer-run]')) return false;
  const segments = graphemes.segment(node.data);
  const first = segments.containing(startOffset);
  const last = segments.containing(endOffset - 1);
  const end = last.index + last.segment.length;
  if (first.index === startOffset && end === endOffset) return false;
  event.preventDefault();
  node.deleteData(first.index, end - first.index);
  selection.collapse(node, first.index);
  return true;
}

// Intl provides the radix but no API for a customized list separator.
export function browserRadix() {
  return new Intl.NumberFormat().formatToParts(1.5).find(part => part.type === 'decimal')?.value || '.';
}

// The server reads exactly the saved version. Drop late results on local
// input, peer replacement, navigation or a newer save acknowledgement.
function setWriterVersion(surface, version) {
  if (surface.destroyed || surface.version === version) return;
  surface.version = version;
  surface.notePages = surface.noteRequest = null;
  surface.refreshNoteFields?.();
}

async function requestNotePages(surface) {
  if (!surface.version || surface.notePages || surface.noteRequest || surface.destroyed) return;
  const pending = surface.noteRequest = surface.notePreview(surface.version);
  try {
    const pages = JSON.parse(await pending);
    if (!surface.destroyed && surface.noteRequest === pending) {
      surface.notePages = pages;
      surface.refreshNoteFields?.();
      if (surface.preview) surface.placePreview();
    }
  } catch {
    // A conflict or unavailable print renderer leaves page fields unknown.
    // Reopening the note can retry without changing the document.
  } finally {
    if (surface.noteRequest === pending) surface.noteRequest = null;
  }
}

export function createWriterSurface(selector, changed, patch, measure, layoutTabs, layoutColumns, noteLabels, editTable, notePreview) {
  const surface = {selector, changed, editTable, notePreview, layoutColumns, noteLabels:JSON.parse(noteLabels), root:null, model:null, signature:'', enabled:false, destroyed:false,
    frame:0, selection:null, composing:false, wholeReplacement:false, pendingPlainDOM:null};
  surface.remember = () => {
    const selection = document.getSelection();
    if (surface.root && selection?.rangeCount && surface.root.contains(selection.anchorNode) && surface.root.contains(selection.focusNode)) {
      surface.selection = selection.getRangeAt(0).cloneRange();
    }
  };
  surface.positionTabs = (root = surface.root) => {
    const layout = surface.model?.professional;
    const offsets = root.querySelector('[data-writer-rotate],[data-writer-skip],[style*="--writer-wrap:"]') && selectionOffsets(root);
    if (layoutTabs(root, layout?.default_tab_twips)) restoreOffsets(root, offsets);
  };
  surface.joinFragments = () => {
    if (!surface.root.querySelector('[data-writer-paragraph-part],[data-writer-table-part]')) return;
    const offsets = selectionOffsets(surface.root);
    if (layoutColumns.restore(surface.root)) {
      restoreOffsets(surface.root, offsets);
      surface.layout();
    }
  };
  surface.layout = () => {
    cancelAnimationFrame(surface.layoutFrame);
    surface.layoutFrame = requestAnimationFrame(() => {
      layoutPages(surface, measure);
    });
  };
  // Record only changes made between beforeinput and input. Never infer an
  // isolated run edit from a selection alone (Enter, paste and IME can split DOM).
  const observer = surface.observer = new MutationObserver(() => observer.disconnect());
  surface.emit = (event, insertion) => {
    if (!surface.root || !surface.model || !surface.enabled || surface.composing) return;
    const records = observer.takeRecords();
    observer.disconnect();
    // Chromium may normalize a trailing space and insert its successor
    // as multiple character-data mutations of the same text node.
    if (records.length && event && !surface.wholeReplacement && surface.pendingPlainDOM == null &&
        records.every(record => record.type === 'characterData' && record.target === records[0].target)) {
      const node = records[0].target;
      const span = node.parentElement;
      const paragraph = span?.parentElement;
      const block = Number(paragraph?.dataset.writerBlockIndex);
      const run = Number(span?.dataset.writerRun);
      const model = surface.model.body?.[block];
      const original = model?.runs?.[run];
      if ((paragraph?.parentElement === surface.root || paragraph?.parentElement?.dataset.writerColumns || paragraph?.parentElement?.dataset.writerTrack) && span.childNodes.length === 1 &&
          model?.id && model.id === paragraph.dataset.writerBlockId &&
          original?.text && !inlineObject(original) && original.text === records[0].oldValue && node.data &&
          patch(JSON.stringify({generation:surface.generation, block, id:model.id, run,
            text:node.data, timestamp:event.timeStamp}))) {
        const runs = model.runs.slice();
        runs[run] = {...original, text:node.data};
        setWriterVersion(surface, 0);
        surface.model.body[block] = {...model, runs};
        surface.signature = null;
        surface.layout();
        surface.remember();
        return;
      }
    }
    // Screen fragments have one block identity. Rejoin them before the
    // structural reader interprets duplicate IDs as an Enter operation.
    surface.joinFragments();
    const dom = surface.root.outerHTML;
    // execCommand can synchronously dispatch input before the paste handler's
    // fallback emit; compositionend can likewise precede a final input. Until
    // the controlled source acknowledges a whole-text replacement, identical
    // DOM must not be reinterpreted as deletion of opaque native blocks.
    if (surface.pendingPlainDOM === dom) return;
    if (surface.pendingPlainDOM != null) surface.wholeReplacement = true;
    if (surface.wholeReplacement || !surface.root.querySelector('[data-writer-block-id]')) {
      surface.wholeReplacement = false;
      surface.pendingPlainDOM = dom;
      // Force the next controlled update to repair any opaque blocks removed
      // by a whole-text replacement, even when the replacement text is equal.
      surface.signature = '';
      surface.generation = surface.changed(
        JSON.stringify({__writer_plain_text:replacementText(surface.root)}), surface.generation);
      return;
    }
    const next = {...surface.model};
    const formatCopies = [];
    // data-writer-run indices refer to the last DOM render, not a newly split
    // canonical run list emitted by an earlier local keystroke or format.
    next.body = readBlocks(surface.root, surface.renderModel?.body || surface.model.body, new Set(), 0, formatCopies);
    if (formatCopies.length && next.professional) {
      next.professional = {...next.professional, paragraph_formats:clone(next.professional.paragraph_formats)};
    }
    if (insertion && next.professional) {
      const {index, count} = insertion;
      // The split paragraph remains in its original section. A block inserted
      // at the start of a section belongs to that section.
      const {sections, mail_merge_fields} = next.professional;
      next.professional = {...next.professional};
      if (sections) next.professional.sections = sections.map(section => section.start_block > index
        ? {...section, start_block:section.start_block + count} : section);
      if (mail_merge_fields) next.professional.mail_merge_fields = mail_merge_fields.map(field =>
        field.block_index >= insertion.at ? {...field, block_index:field.block_index + count} : field);
    }
    const formats = next.professional?.paragraph_formats;
    if (Array.isArray(formats)) {
      for (const copy of formatCopies) {
        const source = formats.find(format => String(format.block_id) === copy.sourceId);
        if (source && !formats.some(format => String(format.block_id) === copy.targetId)) {
          formats.push({...clone(source), block_id:copy.targetId, numbering_label:null});
        }
      }
    } else if (formats && typeof formats === 'object') {
      for (const copy of formatCopies) if (formats[copy.sourceId] && !formats[copy.targetId]) {
        formats[copy.targetId] = {...clone(formats[copy.sourceId]), block_id:copy.targetId, numbering_label:null};
      }
    }
    const signature = key(next);
    if (signature !== surface.signature) {
      surface.model = next; surface.signature = signature;
      surface.generation = surface.changed(JSON.stringify(next), surface.generation);
    }
    surface.layout();
    surface.remember();
  };
  surface.beforeInput = event => {
    if (!surface.enabled || !surface.root) return;
    observer.disconnect();
    if (!surface.composing && /^(insertText|deleteContentForward|deleteContentBackward)$/.test(event.inputType)) {
      observer.observe(surface.root, {subtree:true, childList:true, attributes:true, characterData:true, characterDataOldValue:true});
    }
    const replacesText = /^(insert|delete)/.test(event.inputType || '');
    const entireText = selectionCoversText(surface.root);
    // A local caret edit keeps the structured parser. Full selection + text
    // insertion/deletion uses the native model's lossless plain-text updater.
    // Keep that intent throughout IME composition until its final input emits.
    if (!surface.composing || !surface.wholeReplacement) surface.wholeReplacement = replacesText && entireText;
    if (!surface.composing && /^deleteContent(Backward|Forward)$/.test(event.inputType) &&
        deletePartialGrapheme(event, surface.root)) surface.emit(event);
  };
  surface.tab = event => {
    if (event.key !== 'Tab' || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
        !surface.enabled || surface.composing) return;
    const anchor = document.getSelection()?.anchorNode;
    const block = anchor?.parentElement?.closest('[data-writer-tabs]');
    if (!block || !surface.root.contains(block)) return;
    event.preventDefault();
    document.execCommand('insertText', false, '\t');
  };
  surface.paste = event => {
    if (!surface.enabled) return;
    event.preventDefault();
    const text = event.clipboardData?.getData('text/plain');
    if (text != null) {
      if (text.includes('\t')) {
        const block = document.getSelection()?.anchorNode?.parentElement?.closest('p,h1,h2,h3,h4,h5,h6,[data-writer-list-text]');
        if (block && surface.root.contains(block)) block.dataset.writerTabs ??= '[]';
      }
      // execCommand may dispatch input without beforeinput. Capture the full
      // selection while it still exists, before the command replaces its DOM.
      if (surface.root && selectionCoversText(surface.root)) surface.wholeReplacement = true;
      document.execCommand('insertText', false, text);
      surface.emit();
    }
  };
  surface.startComposition = () => { surface.composing = true; };
  surface.endComposition = () => { surface.composing = false; surface.emit(); };
  surface.drop = event => { event.preventDefault(); };
  surface.mount = () => {
    if (surface.destroyed) return;
    surface.root = document.querySelector(selector);
    if (!surface.root) { surface.frame = requestAnimationFrame(surface.mount); return; }
    surface.root.setAttribute('role', 'textbox');
    surface.root.setAttribute('aria-label', 'Document body');
    surface.root.setAttribute('aria-multiline', 'true');
    surface.root.spellcheck = false;
    surface.root.addEventListener('beforeinput', surface.beforeInput);
    surface.root.addEventListener('input', surface.emit);
    surface.root.addEventListener('keydown', surface.tab);
    surface.root.addEventListener('paste', surface.paste);
    surface.root.addEventListener('drop', surface.drop);
    surface.root.addEventListener('compositionstart', surface.startComposition);
    surface.root.addEventListener('compositionend', surface.endComposition);
    document.addEventListener('selectionchange', surface.remember);
    window.addEventListener('resize', surface.layout);
    surface.root.addEventListener('load', surface.layout, true);
    surface.render();
  };
  surface.render = () => {
    if (!surface.root || !surface.model || surface.destroyed) return;
    const offsets = selectionOffsets(surface.root);
    const formats = formatMap(surface.model?.professional?.paragraph_formats);
    surface.renderModel = {body:surface.model.body?.slice()};
    const metrics = surface.model.professional?.font_metrics;
    const batch = {lines:metrics && Object.keys(metrics).length ? [] : null, markers:[], tables:[]};
    const fragment = document.createDocumentFragment();
    surface.sectionHeads = new Map();
    surface.firstSheet = sheetSize(surface.model.page_settings);
    let sheet = surface.firstSheet;
    const sections = new Map(surface.model.professional?.sections?.map(s => [s.start_block, s]));
    const blocks = surface.model.body || [];
    surface.columnHeads = new WeakMap();
    const ranges = [];
    const inputs = [];
    for (let start = 0; start < blocks.length;) {
      const section = sections.get(start);
      const layout = section?.layout || surface.model.professional?.first_section;
      const next = section ? sheetSize(section.page_settings || surface.model.page_settings) : sheet;
      const same = Object.keys(next).every(k => next[k] === sheet[k]);
      const breaks = [];
      let end = start;
      do {
        const type = blocks[end].type;
        if (type === 'ColumnBreak' || type === 'PageBreak') breaks.push([end, type === 'PageBreak']);
        end++;
      } while (end < blocks.length && !sections.has(end));
      inputs.push([start, layout?.columns, same && layout?.break_kind === 'nextColumn', breaks]);
      ranges.push({start, end, layout, sheet:next, newPage:!same || layout?.break_kind !== 'continuous'});
      sheet = next;
      start = end;
    }
    const plan = JSON.parse(measure('column-plan:' + JSON.stringify(inputs)));
    const joins = new Set(plan.joins), wraps = new Set(plan.wraps);
    const flowing = new Set(plan.flowing);
    let group, track, flow, column, auto;
    const openTrack = (divider, layout) => {
      if (divider) {
        divider.style.cssText = 'width:1px;justify-self:center;background:var(--writer-rule,transparent)';
        group.append(divider);
        column++;
      }
      // Keep empty tracks between adjacent breaks. A divider on its own
      // would occupy the next content column and shift every later track.
      track = document.createElement('div');
      track.dataset.writerTrack = 'true';
      if (column === flow?.forced) track.style.cssText = flow.tail;
      if (layout) surface.columnHeads.set(track, layout);
      group.append(track);
    };
    for (const range of ranges) {
      const {start, end, layout} = range;
      const vertical = Object.hasOwn(writingModes, layout?.text_flow);
      const previous = fragment.lastElementChild;
      for (let i = start; i < end; i++) {
        const element = renderBlock(blocks[i], formats, 0, i, batch);
        if (layout?.text_flow === 'HorizontalRotated' && blocks[i].type !== 'Table') {
          element.dataset.writerRotate = '';
        }
        if (wraps.has(i)) {
          element.className = 'writer-surface-block writer-page-break';
          element.style.cssText = '';
        }
        const hard = blocks[i].type === 'PageBreak' || wraps.has(i);
        if (i in plan.starts) {
          auto = flowing.has(i);
          flow = layout?.columns && JSON.parse(measure('columns:' + JSON.stringify([layout.columns, plan.starts[i]])));
          column = 0;
          group = track = null;
        }
        if (joins.has(i)) {
          const rule = document.createElement('div');
          rule.dataset.writerDecoration = 'column';
          rule.contentEditable = 'false';
          openTrack(rule, layout);
        }
        if ((!flow?.css && !vertical) || hard) {
          fragment.append(element);
          group = track = null;
          continue;
        }
        if (!group) {
          group = document.createElement('section');
          group.dataset.writerColumns = 'true';
          group.style.cssText = flow?.css || '';
          if (vertical) {
            if (!flow?.css) {
              group.dataset.writerColumnFlow = 'vertical';
              openTrack();
            }
            const body = track || group;
            applyFlow(body, layout.text_flow);
            body.style.width = '100%';
            body.style.height = 'calc(var(--writer-page-height) - var(--writer-margin-top) - var(--writer-margin-bottom))';
          }
          fragment.append(group);
          if (auto) group.dataset.writerColumnFlow = '';
          if (flow?.balance) group.dataset.writerBalance = String(flow.balance);
          if (auto || flow?.forced || flow?.balance) openTrack();
        }
        if (!track) group.append(element);
        else if (blocks[i].type === 'ColumnBreak' && flow?.css) openTrack(element);
        else track.append(element);
      }
      if (previous && !joins.has(start)) surface.sectionHeads.set(previous.nextElementSibling, range);
    }
    if (!fragment.childNodes.length) fragment.append(renderBlock(paragraph(), formats));
    for (const marker of fragment.querySelectorAll('[data-writer-note]')) bindNote(surface, marker, measure);
    if (batch.markers.length) {
      const {list_series = [], default_tab_twips, ignore_numbering_indent = false} = surface.model.professional || {};
      const items = batch.markers.map(([, {numbering, format, label_bold, label_italic}]) => ({
        numbering, label_bold, label_italic,
        format:{tabs:format.tabs, start_indent_pt:format.start_indent_pt, first_line_indent_pt:format.first_line_indent_pt},
      }));
      const styles = JSON.parse(measure('markers:' + JSON.stringify([list_series, default_tab_twips, ignore_numbering_indent, items])));
      batch.markers.forEach(([marker], i) => {
        const [style, suffix] = styles[i] || ['', ' '];
        marker.style.cssText += style;
        if (suffix === '\t') {
          const text = document.createElement('span');
          text.style.display = 'inline-block';
          text.textContent = marker.textContent;
          marker.replaceChildren(text, suffix);
        } else marker.textContent += suffix;
      });
    }
    if (batch.lines) measureParagraphs(batch.lines, metrics, measure);
    paintTables(batch.tables, measure);
    layoutPictures(fragment, measure);
    sizeSections(surface, fragment);
    surface.preview?.remove();
    surface.preview = surface.noteMarker = surface.placePreview = null;
    surface.root.replaceChildren(fragment);
    // Firefox lacks calc-size(). Read the unscaled shaped label widths in
    // one layout pass and feed the same tab expression used by print.
    if (batch.markers.length && !CSS.supports('width', 'calc-size(max-content,size)')) {
      const tabs = batch.markers.map(([m]) => m).filter(m => m.firstElementChild);
      const measureTabs = () => {
        const inks = tabs.map(m => getComputedStyle(m.firstElementChild).width);
        tabs.forEach((m, i) => {
          m.style.setProperty('--ink', inks[i]);
          m.style.width = 'var(--advance)';
        });
      };
      measureTabs();
      if (document.fonts.status === 'loading') document.fonts.ready.then(() => {
        if (tabs[0]?.isConnected) measureTabs();
      });
    }
    surface.positionTabs();
    for (const element of surface.root.querySelectorAll('[data-writer-block-id]')) {
      renderedBlocks.get(element).html = element.outerHTML;
    }
    updateMode(surface);
    restoreOffsets(surface.root, offsets);
    surface.layout();
    document.fonts.ready.then(surface.layout);
    surface.remember();
  };
  surface.frame = requestAnimationFrame(surface.mount);
  return surface;
}
function updateMode(surface) {
  surface.root.contentEditable = String(surface.enabled);
  surface.root.setAttribute('aria-disabled', String(!surface.enabled));
  if (surface.tracking) surface.root.setAttribute('aria-description', surface.noteLabels.tracking);
  else surface.root.removeAttribute('aria-description');
}

export function updateWriterSurface(surface, serialized, enabled, generation, tracking, version) {
  if (surface.destroyed) return;
  surface.tracking = tracking;
  surface.generation = generation;
  surface.enabled = !!enabled;
  if (serialized != null) {
    surface.pendingPlainDOM = null;
    const model = JSON.parse(serialized);
    const signature = key(model);
    // A delayed acknowledgement may already include newer run patches.
    // Preserve the live DOM and selection when the models agree.
    const changed = signature !== (surface.signature ?? key(surface.model));
    surface.model = model;
    surface.signature = signature;
    if (changed) {
      surface.refreshNoteFields = null;
      if (!surface.composing) surface.render();
    }
  }
  setWriterVersion(surface, version);
  if (surface.root) updateMode(surface);
}
export function formatWriterSurface(surface, serialized) {
  if (!surface.root || !surface.enabled) throw new Error('Document is not ready for editing');
  const format = JSON.parse(serialized);
  const previous = surface.selection?.cloneRange();
  surface.root.focus();
  if (previous && surface.root.contains(previous.commonAncestorContainer)) {
    const selection = document.getSelection(); selection.removeAllRanges(); selection.addRange(previous);
  }
  surface.joinFragments();
  const selection = document.getSelection();
  const selected = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
  if (format.kind === 'page-break') {
    if (surface.composing) return;
    const root = surface.root;
    const blocks = surface.model.body || [];
    const marker = renderBlock({type:'PageBreak'}, new Map());
    generatedBlocks.set(marker, {type:'PageBreak'});
    let block = selected?.startContainer;
    while (block && block.parentNode !== root && !block.parentElement?.dataset.writerColumns &&
        !block.parentElement?.dataset.writerTrack) block = block.parentNode;
    const index = block?.dataset?.writerBlockId
      ? blocks.findIndex(b => b.id === block.dataset.writerBlockId) : -1;
    let at = index, count = 1;
    if (index < 0 || !root.contains(block)) {
      at = blocks.length;
      root.append(marker);
    } else if (block.matches('p,h1,h2,h3,h4,h5,h6')) {
      const left = document.createRange();
      left.selectNodeContents(block);
      left.setEnd(selected.startContainer, selected.startOffset);
      const prefix = left.cloneContents();
      prefix.querySelectorAll('[data-writer-numbering]').forEach(label => label.remove());
      if (!prefix.textContent && !prefix.querySelector('br,[data-writer-note],[data-writer-picture],[data-writer-field]')) {
        block.before(marker);
      } else {
        // Use the regular paragraph split reader to keep run attributes,
        // inline objects and the paragraph's native formatting on both sides.
        const tail = document.createRange();
        tail.selectNodeContents(block);
        tail.setStart(selected.startContainer, selected.startOffset);
        const right = block.cloneNode(false);
        right.append(tail.extractContents());
        if (!right.textContent && !right.querySelector('br,[data-writer-note],[data-writer-picture],[data-writer-field]')) {
          right.replaceChildren(document.createElement('br'));
        }
        block.after(marker, right);
        at++;
        count++;
      }
    } else {
      block.before(marker);
    }
    surface.emit(null, {index:index < 0 ? at : index, at, count});
    surface.render();
    const next = root.querySelector(`[data-writer-block-index="${at+1}"]`);
    if (next) {
      selection.collapse(next, 0);
      surface.remember();
    }
    return;
  }
  // Browser formatBlock can merge adjacent Office paragraphs. Retag only the
  // selected model blocks, keeping their identities, run spans and table cells.
  if (format.kind === 'block' && /^(p|h[1-6])$/.test(format.value)) {
    if (!selected) return;
    const offsets = selectionOffsets(surface.root);
    const targets = Array.from(surface.root.querySelectorAll('p,h1,h2,h3,h4,h5,h6')).filter(node => {
      if (!selected.intersectsNode(node) || node.closest('[contenteditable="false"]')) return false;
      if (selected.collapsed) return node.contains(selected.startContainer);
      const overlap = document.createRange();
      overlap.selectNodeContents(node);
      if (node.contains(selected.startContainer)) overlap.setStart(selected.startContainer, selected.startOffset);
      if (node.contains(selected.endContainer)) overlap.setEnd(selected.endContainer, selected.endOffset);
      return overlap.toString().length > 0;
    });
    for (const node of targets) {
      if (node.localName === format.value) continue;
      const replacement = document.createElement(format.value);
      for (const attr of node.attributes) replacement.setAttribute(attr.name, attr.value);
      if (generatedBlocks.has(node)) generatedBlocks.set(replacement, generatedBlocks.get(node));
      while (node.firstChild) replacement.append(node.firstChild);
      node.replaceWith(replacement);
    }
    restoreOffsets(surface.root, offsets);
    surface.emit();
    return;
  }
  // Insert an innermost style span so an existing data-run's explicit normal
  // weight cannot swallow a toolbar strong/em wrapper outside that run.
  if (selected && !selected.collapsed && ['bold','italic','code','link'].includes(format.kind)) {
    if (format.kind === 'link' && format.value != null && !safeLink(format.value)) throw new Error('Unsupported link');
    const offsets = selectionOffsets(surface.root);
    const walker = document.createTreeWalker(surface.root, NodeFilter.SHOW_TEXT);
    const pieces = [];
    while (walker.nextNode()) {
      const text = walker.currentNode;
      if (!selected.intersectsNode(text) || text.parentElement?.closest('[contenteditable="false"]')) continue;
      const from = text === selected.startContainer ? selected.startOffset : 0;
      const to = text === selected.endContainer ? selected.endOffset : text.length;
      if (from < to) pieces.push([text, from, to]);
    }
    for (const [text, from, to] of pieces) {
      text.splitText(to);
      const middle = text.splitText(from);
      const mark = document.createElement(format.kind === 'link' && format.value != null ? 'a' : 'span');
      if (format.kind === 'bold') mark.style.fontWeight = format.value ? '700' : '400';
      else if (format.kind === 'italic') mark.style.fontStyle = format.value ? 'italic' : 'normal';
      else if (format.kind === 'code') mark.style.fontFamily = format.value ? 'monospace' : 'serif';
      else if (format.value != null) mark.href = format.value;
      else mark.dataset.writerUnlink = 'true';
      middle.replaceWith(mark); mark.append(middle);
    }
    restoreOffsets(surface.root, offsets);
    surface.emit();
    return;
  }
  if (format.kind === 'bold' || format.kind === 'italic') {
    if (document.queryCommandState(format.kind) !== !!format.value) document.execCommand(format.kind, false);
  } else if (format.kind === 'code') document.execCommand('fontName', false, format.value ? 'monospace' : 'serif');
  else if (format.kind === 'block' && /^(p|h[1-6]|blockquote)$/.test(format.value)) document.execCommand('formatBlock', false, format.value);
  else if (format.kind === 'link') {
    if (format.value == null) document.execCommand('unlink', false);
    else if (safeLink(format.value)) document.execCommand('createLink', false, format.value);
    else throw new Error('Unsupported link');
  }
  surface.emit();
}
export function destroyWriterSurface(surface) {
  surface.destroyed = true;
  surface.noteDialog?.remove();
  surface.preview?.remove();
  surface.observer.disconnect();
  cancelAnimationFrame(surface.frame);
  cancelAnimationFrame(surface.layoutFrame);
  window.removeEventListener('resize', surface.layout);
  document.removeEventListener('selectionchange', surface.remember);
  if (surface.root) {
    surface.root.removeEventListener('load', surface.layout, true);
    surface.root.closest('.writer-page')?.querySelector(':scope > .writer-page-furniture')?.remove();
    surface.root.removeEventListener('beforeinput', surface.beforeInput);
    surface.root.removeEventListener('input', surface.emit);
    surface.root.removeEventListener('keydown', surface.tab);
    surface.root.removeEventListener('paste', surface.paste);
    surface.root.removeEventListener('drop', surface.drop);
    surface.root.removeEventListener('compositionstart', surface.startComposition);
    surface.root.removeEventListener('compositionend', surface.endComposition);
  }
  surface.changed = () => {};
  surface.selection = null;
  surface.root = null;
}
