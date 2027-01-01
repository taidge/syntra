import { expect, test, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';

declare global {
  interface Window {
    layoutTabs: (root: Document, grid: number) => void;
  }
}

async function setup(page: Page, html: string) {
  const script = await readFile(join(__dirname, '../../crates/print/src/writer_tabs.js'), 'utf8');
  await page.setContent('<body style="margin:0">' + html + '</body>');
  const code = Buffer.from(script + '\nwindow.layoutTabs = writerTabs();').toString('base64');
  await page.addScriptTag({type:'module', url:'data:text/javascript;base64,' + code});
}

for (const [locale, prefix, separator] of [
  ['en-US', '1,234', '.'],
  ['de-DE', '1.234', ','],
  ['fr-FR', '1\u202f234', ','],
  ['ar-EG', '١٬٢٣٤', '٫'],
]) {
  test('Writer measures localized tabs with the rendering locale ' + locale + ' @ui', async ({browser}) => {
    const page = await browser.newPage({locale});
    try {
      await setup(page, '<table style="width:100%"><tr><td><p></p></td></tr></table>');
      const observations = await page.evaluate(({prefix, separator}) => {
        // Deliberately disagree with the renderer, as imported font languages may.
        document.documentElement.lang = separator === ',' ? 'en-US' : 'de-DE';
        const p = document.querySelector('p')!;
        const results = [];
        p.dataset.writerTabs = JSON.stringify([{kind:'decimal',position:3600}]);
        const number = document.createElement('span');
        const fraction = document.createElement('strong');
        for (const explicit of [true, false]) {
          for (const dir of ['ltr', 'rtl']) {
            p.dir = dir;
            const label = explicit ? 'X\t' : '';
            p.replaceChildren(label, number, fraction);
            for (const suffix of [separator + '50', 'kg']) {
              fraction.textContent = suffix;
              for (const size of [12, 18, 12]) {
                p.style.fontSize = size + 'pt';
                number.textContent = size === 12 ? prefix : prefix.slice(-2);
                window.layoutTabs(document, 720);
                window.layoutTabs(document, 720);
                const decimal = document.createRange();
                decimal.setStart(fraction.firstChild!, 0);
                decimal.setEnd(fraction.firstChild!, 1);
                const left = decimal.getBoundingClientRect().left;
                const box = p.getBoundingClientRect();
                results.push({dir, size, explicit, suffix, count:p.querySelectorAll('[data-writer-tab]').length,
                  position: (dir === 'rtl' ? box.right-left : left-box.left)*0.75,
                  intact:p.textContent === label + number.textContent + suffix });
              }
            }
          }
        }
        return results;
      }, {prefix, separator});
      for (const row of observations) {
        expect(row.count).toBe(Number(row.explicit));
        expect(row.intact).toBe(true);
        expect(Math.abs(row.position-180), JSON.stringify(row)).toBeLessThan(.6);
      }
    } finally {
      await page.close();
    }
  });
}

test('Writer measures localized tabs again after replacing an implicit cell stop @ui', async ({page}) => {
  await setup(page, '<table><tr><td><p style="font:12pt Arial;width:420pt;margin:0"><b>42</b><i>kg</i></p></td></tr></table>');
  const rows = await page.evaluate(() => {
    const p = document.querySelector('p')!;
    const unit = p.querySelector('i')!;
    const decimal = {kind:'decimal',position:3600};
    const snapshots = [];
    for (const dir of ['ltr', 'rtl']) {
      p.dir = dir;
      for (const state of ['single', 'explicit', 'removed', 'two', 'none', 'restored']) {
        const stops = state === 'two' ? [decimal,{kind:'end',position:5400}]
          : state === 'none' ? [] : [decimal];
        p.dataset.writerTabs = JSON.stringify(stops);
        if (state === 'explicit') p.prepend('\t');
        if (state === 'removed') p.querySelector('[data-writer-tab] > span')!.textContent = '';
        window.layoutTabs(document, 720);
        const box = p.getBoundingClientRect();
        const left = unit.getBoundingClientRect().left;
        snapshots.push({dir, state, text:p.textContent,
          literal:p.querySelectorAll('[data-writer-tab]').length,
          implicit:p.hasAttribute('data-writer-implicit'),
          width:p.style.getPropertyValue('--writer-gap'),
          x:(dir === 'rtl' ? box.right-left : left-box.left)*.75});
      }
    }
    return snapshots;
  });
  for (const row of rows) {
    const explicit = row.state === 'explicit';
    const aligned = !['none', 'two'].includes(row.state);
    expect(row.text).toBe(explicit ? '\t42kg' : '42kg');
    expect(row.literal).toBe(Number(explicit));
    expect(row.implicit).toBe(aligned && !explicit);
    expect(Boolean(row.width)).toBe(row.implicit);
    if (aligned) expect(Math.abs(row.x-180), JSON.stringify(row)).toBeLessThan(.6);
    else expect(row.x).toBeLessThan(40);
  }
});

test('Writer measures localized tabs from the last wrapped line after resizing @ui', async ({page}) => {
  await setup(page, '<p style="font:12pt Arial;margin:0;text-indent:9pt"></p>');
  const results = await page.evaluate(() => {
    const p = document.querySelector('p')!;
    const rows = [];
    p.dataset.writerTabs = JSON.stringify([{kind:'start',position:2160},{kind:'start',position:6000}]);
    for (const dir of ['ltr','rtl']) {
      p.dir = dir;
      p.innerHTML = '<span>WWWWWWWWWWWWWWWWWWWWW </span><b>Next</b>\t<i>Last</i>';
      for (const width of [260, 550, 260]) {
        p.style.width = width + 'pt';
        window.layoutTabs(document, 720);
        const box = p.getBoundingClientRect();
        const last = p.querySelector('i')!.getBoundingClientRect();
        rows.push({dir, width, x: (dir === 'rtl' ? box.right-last.right : last.left-box.left)*.75});
      }
    }
    return rows;
  });
  for (const row of results) {
    expect(Math.abs(row.x - (row.width === 260 ? 108 : 300)), JSON.stringify(row)).toBeLessThan(.6);
  }
});

test('Writer measures localized tabs independently across column and line breaks @ui', async ({page}) => {
  await setup(page, '<section style="width:672px;column-count:2;column-gap:32px">' +
    '<p style="font:16px/24px Arial;margin:0;orphans:1;widows:1"></p></section>');
  const rows = await page.evaluate(() => {
    const p = document.querySelector('p')!;
    const result = [];
    p.dataset.writerTabs = JSON.stringify([{kind:'end',position:1800,leader:'dot'},
      {kind:'center',position:3600,leader:'hyphen'}]);
    for (const dir of ['ltr','rtl']) {
      p.dir = dir;
      for (const columns of [true, false]) {
        p.parentElement!.style.columnCount = columns ? '2' : '1';
        const br = columns ? '<span data-writer-run-break="column" style="display:block;break-after:column"></span>' : '<br>';
        p.innerHTML = 'First\t<b>One</b>\t<i>Middle</i>' + br + 'Next\t<u>Two</u>';
        window.layoutTabs(document, 720);
        const anchor = (selector:string, start:number, center=false) => {
          const {left,right} = p.querySelector(selector)!.getBoundingClientRect();
          const x = center ? (left+right)/2 : dir === 'rtl' ? left : right;
          return dir === 'rtl' ? start + (columns ? 320 : 672) - x : x - start;
        };
        result.push({dir, columns, x:[anchor('b',0),anchor('i',0,true),anchor('u',columns ? 352 : 0)],
          leaders:Array.from(p.querySelectorAll<HTMLElement>('[data-writer-leader]'), e => e.dataset.writerLeader)});
      }
    }
    return result;
  });
  for (const row of rows) {
    expect(row.leaders, JSON.stringify(row)).toEqual(['dot','hyphen','dot']);
    for (const [index, target] of [120,240,120].entries()) {
      expect(Math.abs(row.x[index]-target), JSON.stringify(row)).toBeLessThan(.5);
    }
  }
});

test('Writer measures localized tabs in the active column and beside floats @ui', async ({page}) => {
  await setup(page, '<section></section>');
  const rows = await page.evaluate(() => {
    const results = [];
    const host = document.querySelector('section')!;
    for (const dir of ['ltr', 'rtl']) {
      const rtl = dir === 'rtl';
      const side = rtl ? 'right' : 'left';
      for (const kind of ['column', 'automatic', 'square', 'contour', 'outside']) {
        const columns = kind === 'column' || kind === 'automatic';
        host.style.cssText = columns
          ? 'width:672px;column-count:2;column-gap:32px;column-fill:auto;height:24px'
          : 'width:320px';
        const p = document.createElement('p');
        p.dir = dir;
        p.style.cssText = 'font:16px/24px Arial;margin:0;margin-inline-start:12px;orphans:1;widows:1';
        p.dataset.writerTabs = JSON.stringify([
          {kind:'start', position:1350, leader:'dot'},
          {kind:'start', position:2790, leader:'hyphen'},
          {kind:'end', position:3810, leader:'underscore'},
        ]);
        const image = document.createElement('span');
        image.style.cssText = 'float:' + side + ';height:72px;width:80px';
        host.replaceChildren(p);
        if (!columns) {
          if (kind === 'outside') p.before(image);
          else p.append(image);
        }
        const first = document.createElement('span');
        first.textContent = kind === 'column' ? 'First' : 'W'.repeat(columns ? 20 : 14) + ' ';
        p.append(first);
        if (kind === 'column') {
          const br = document.createElement('span');
          br.dataset.writerRunBreak = 'column';
          br.style.cssText = 'display:block;break-after:column';
          p.append(br);
        }
        p.insertAdjacentHTML('beforeend', '<b>Next</b>\t<i>Last</i>\t<u>End</u>');
        for (const width of columns ? [80] : [80, 35, 80]) {
          image.style.width = width + 'px';
          if (!columns) first.textContent = 'W'.repeat((width === 80 ? 14 : 17) + (kind === 'contour' ? 2 : 0)) + ' ';
          const text = p.textContent;
          if (kind === 'contour') {
            const inset = width === 80 ? '40px' : '30px';
            image.style.shapeOutside = rtl ? 'inset(0 0 0 ' + inset + ')' : 'inset(0 ' + inset + ' 0 0)';
          }
          for (let pass = 0; pass < 2; pass++) {
            window.layoutTabs(document, 720);
            const box = (tag:string) => p.querySelector(tag)!.getBoundingClientRect();
            const start = columns ? 352 : 0;
            const offset = (rect:DOMRect, end=false) =>
              rtl ? start + 320 - (end ? rect.left : rect.right) : (end ? rect.right : rect.left) - start;
            results.push({kind, dir, width, pass, fragments:p.getClientRects().length,
              row:box('b').top - first.getClientRects()[0].top,
              cursor:offset(box('b'),true), last:offset(box('i')), next:offset(box('u')), end:offset(box('u'),true),
              sameLine:Math.abs(box('b').top-box('u').top) < 2,
              intact:p.textContent === text,
              leaders:Array.from(p.querySelectorAll<HTMLElement>('[data-writer-leader]'), e => e.dataset.writerLeader)});
          }
        }
      }
    }
    return results;
  });
  for (const row of rows) {
    const message = JSON.stringify(row);
    const columns = ['column','automatic'].includes(row.kind);
    expect(row.fragments, message).toBe(columns ? 2 : 1);
    expect(Math.abs(row.row - (columns ? 0 : 24)), message).toBeLessThan(2);
    expect(row.sameLine && row.intact, message).toBe(true);
    const occupied = !columns && row.kind !== 'contour' && row.width === 80;
    expect(row.cursor > 90, message).toBe(occupied);
    expect(Math.abs(row.last - (occupied ? 186 : 90)), message).toBeLessThan(.5);
    expect(row.leaders, message).toEqual(occupied ? ['hyphen','underscore'] : ['dot','hyphen']);
    expect(Math.abs(occupied ? row.end - 254 : row.next - 186), message).toBeLessThan(.5);
  }
});

test('Writer measures localized tabs along the vertical inline axis @ui', async ({page}) => {
  await setup(page, '<table><tr style="height:420pt"><td><p></p></td></tr></table>');
  const readings = await page.evaluate(() => {
    const p = document.querySelector('p')!;
    const result = [];
    const range = document.createRange();
    for (const mode of ['vertical-rl','vertical-lr','sideways-lr','horizontal-tb']) {
      const vertical = mode !== 'horizontal-tb';
      p.style.cssText = 'font:12pt Arial; margin:0; writing-mode:' + mode +
        '; margin-inline-start:12pt; text-indent:6pt; inline-size:390pt';
      for (const dir of ['ltr','rtl']) {
        const reverse = (dir === 'rtl') !== (mode === 'sideways-lr');
        p.dir = dir;
        for (const explicit of [true,false]) {
          p.dataset.writerTabs = JSON.stringify(explicit ? [
            {kind:'bar',position:960},{kind:'start',position:1440,leader:'dot'},
            {kind:'center',position:2880,leader:'hyphen'},{kind:'end',position:4320,leader:'underscore'},
            {kind:'decimal',position:5760,leader:'heavy'},
          ] : [{kind:'decimal',position:5760}]);
          p.innerHTML = (explicit ? 'A\t<b>BC</b>\t<b>DEF</b>\t<b>G</b>\t' : '') + '12<strong>.</strong>75';
          for (const fontSize of [12,16,12]) {
            p.style.fontSize = fontSize+'pt';
            window.layoutTabs(document,720);
            window.layoutTabs(document,720);
            const r = p.getBoundingClientRect();
            const origin = vertical ? reverse ? r.bottom : r.top : reverse ? r.right : r.left;
            const at = (x:number) => 12+(x-origin)*(reverse ? -.75 : .75);
            const anchors = Array.from(p.querySelectorAll('b,strong'), el => {
              range.selectNodeContents(el);
              const box = range.getBoundingClientRect();
              const a = at(vertical ? box.top : box.left), b = at(vertical ? box.bottom : box.right);
              return [Math.min(a,b), (a+b)/2, Math.max(a,b), dir==='rtl' ? Math.max(a,b) : Math.min(a,b)];
            });
            const position = explicit ? anchors.map((values,i) => values[i]) : [anchors[0][3]];
            result.push({mode, dir, explicit, fontSize, position, text:p.textContent,
              leaders:Array.from(p.querySelectorAll<HTMLElement>('[data-writer-leader]'), e=>e.dataset.writerLeader),
              bars:p.style.getPropertyValue('--writer-bars')});
          }
        }
      }
    }
    return result;
  });
  for (const row of readings) {
    const expected = row.explicit ? [72,144,216,288] : [288];
    expect(row.position).toHaveLength(expected.length);
    row.position.forEach((actual,i) => expect(Math.abs(actual-expected[i]), JSON.stringify(row)).toBeLessThan(.65));
    expect(row.text).toBe((row.explicit ? 'A\tBC\tDEF\tG\t' : '')+'12.75');
    expect(row.leaders).toEqual(row.explicit ? ['dot','hyphen','underscore','heavy'] : []);
    if (row.explicit) expect(row.bars).toContain(row.mode === 'horizontal-tb' ? 'px 0 ' : '0 ');
    else expect(row.bars).toBe('');
  }
});

test('Writer reflows vertical paragraphs without hard line breaks @ui', async ({page}) => {
  const script = await readFile(join(__dirname, '../../crates/print/src/writer_columns.js'), 'utf8');
  const code = Buffer.from(script + '\nwindow.layoutColumns = writerColumns();').toString('base64');
  await page.setContent('<body style="--writer-page-height:320px;--writer-margin-top:10px;--writer-margin-bottom:10px;--writer-margin-left:20px;--writer-margin-right:20px">');
  await page.addScriptTag({type:'module', url:'data:text/javascript;base64,' + code});
  const results = await page.evaluate(() => {
    const layout = (window as unknown as {layoutColumns:(root:Document)=>void}).layoutColumns;
    const text = Array.from({length:500}, (_,i)=>'w'+i).join(' ');
    const results = [];
    for (const mode of ['vertical-rl','vertical-lr','sideways-lr']) {
      document.body.innerHTML = '<section data-writer-column-flow="vertical"><div data-writer-track style="writing-mode:'+mode+
        ';width:100%;height:300px"><p style="margin:0;white-space:pre-wrap;font:14px/20px monospace"><b>'+text+'</b></p></div></section>';
      const sizes = [];
      for (const width of [240,440,240]) {
        document.body.style.setProperty('--writer-page-width',width+'px');
        layout(document);
        const pages = Array.from(document.querySelectorAll('[data-writer-track]'));
        const fits = pages.every(p => p.scrollWidth <= p.clientWidth+1 && p.scrollHeight <= p.clientHeight+1);
        sizes.push({fits, intact:pages.map(p=>p.textContent).join('')===text, count:pages.length});
      }
      results.push({mode,sizes});
    }
    return results;
  });
  for (const item of results) {
    const [small,large,again] = item.sizes;
    expect(small.count).toBeGreaterThan(large.count);
    expect(large.count).toBeGreaterThan(1);
    expect(small).toEqual(again);
    for (const size of item.sizes) expect(size,JSON.stringify(item)).toMatchObject({fits:true,intact:true});
  }
});

test('Writer rotates by grapheme and respects nested table direction @ui', async ({page}) => {
  const text = 'A漢\u{E0100}か\u3099한𠀀，ＢZ🙂';
  await setup(page, '<section data-writer-rotate><p>'+text+'</p><table><tr><td>平</td>'+
    '<td data-writer-rotate>文<table><tr><td>常</td></tr></table></td></tr></table></section>');
  const result = await page.evaluate(() => {
    window.layoutTabs(document,720);
    const glyphs = () => Array.from(document.querySelectorAll('[data-writer-glyph]'));
    const first = glyphs();
    window.layoutTabs(document,720);
    const stable = glyphs().every((g,i)=>g===first[i]);
    const original = first.map(g=>g.textContent);
    first[0].textContent += 'a中';
    window.layoutTabs(document,720);
    return {original,stable,after:glyphs().map(g=>g.textContent),text:document.querySelector('p')!.textContent};
  });
  const expected = ['漢\u{E0100}','か\u3099','한','𠀀','，','Ｂ','文'];
  expect(result).toEqual({original:expected,stable:true,after:[expected[0],'中',...expected.slice(1)],
    text:text.replace('か','a中か')});
});
