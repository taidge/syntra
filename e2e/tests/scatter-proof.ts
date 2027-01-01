import { expect, type Locator, type TestInfo } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';

export function scatterProof(info: TestInfo, browser: string, version: string, source: string) {
  async function capture(image: Locator, name: string, changed = false) {
    await expect(image).toBeVisible();
    await expect.poll(() => image.evaluate((img: HTMLImageElement) => {
      const svg = new DOMParser().parseFromString(atob(img.src.split(',')[1]), 'image/svg+xml');
      const points = Array.from(svg.querySelectorAll('circle'), p =>
        [Number(p.getAttribute('cx')), Number(p.getAttribute('cy'))]);
      if (points.length !== 5) return points;
      const [[x, y], , [x2, y2]] = points;
      if (x <= x2 || y <= y2) return points;
      return points.map(([u,v]) => [Math.round(8*(x-u)/(x-x2)), Math.round(6*(y-v)/(y-y2))]);
    })).toEqual([[0,0],[4,3],[8,6],[changed ? 6 : 12,2],[2,4]]);
    const png = await image.evaluate(async (img: HTMLImageElement) => {
      await img.decode();
      const canvas = document.createElement('canvas');
      canvas.width = img.naturalWidth;
      canvas.height = img.naturalHeight;
      canvas.getContext('2d')!.drawImage(img,0,0);
      return canvas.toDataURL().split(',')[1];
    });
    await info.attach(name+'.png', { body:Buffer.from(png,'base64'), contentType:'image/png' });
  }
  async function finish(pdf: Buffer) {
    await info.attach(source, { body:await readFile(resolve(__dirname,'../../crates/export/tests/fixtures',source)), contentType:'application/octet-stream' });
    await info.attach('scatter.pdf', { body:pdf, contentType:'application/pdf' });
    await info.attach('browser-scatter.json', { body:JSON.stringify({source,browser,browser_version:version,result:'passed'}), contentType:'application/json' });
  }
  return {capture,finish};
}
