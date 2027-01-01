import { expect } from '@playwright/test';
import { readdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

// Bound the UTC read in the same monotonic clock used for the actions.
// Avoid converting FILETIME to a double until it fits in a safe integer.
let readWindowsTime: ((out: Buffer) => void) | undefined;
const fileTime = Buffer.alloc(8);
export function sampleUtc() {
  if (process.platform === 'win32') {
    readWindowsTime ??= require('koffi').load('kernel32.dll')
      .func('void __stdcall GetSystemTimePreciseAsFileTime(void *)');
    const utcStart = performance.now();
    readWindowsTime!(fileTime);
    const utcEnd = performance.now();
    return {utcStart, utcEnd, utcUs: Number(fileTime.readBigUInt64LE() / 10n - 11644473600000000n)};
  }
  const utcStart = performance.now();
  const utcUs = Date.now() * 1000;
  return {utcStart, utcEnd: performance.now(), utcUs};
}

// Each paired round has one worker per engine. Keep rendezvous and
// scheduled release outside the measured UI actions.
export async function waitForCalcPeer(slot: number, phase: 'load' | 'switch' | 'save' | 'filter' | 'undo' | 'redo') {
  const dir = process.env.SYNTRA_CALC_BARRIER;
  if (!dir) return null;
  const prefix = (index: number) => phase + '-ready-' + index + '-';
  const round = (await readdir(dir)).filter(file => file.startsWith(prefix(slot))).length;
  const mark = (file: string) => writeFile(resolve(dir, file), '', {flag: 'wx'});
  await mark(prefix(slot) + round);
  const find = async (match: (file: string) => boolean) => {
    let file: string | undefined;
    await expect.poll(async () => {
      file = (await readdir(dir)).find(match);
      return file;
    }, {timeout: 30_000, intervals: [10]}).toBeDefined();
    return file!;
  };
  await find(file => file === prefix(1 - slot) + round);
  if (phase === 'save') {
    // PUT completion can take less time than one directory poll. Publish
    // one absolute release time atomically through the marker's filename.
    const key = 'save-release-' + round + '-';
    if (slot === 0) await mark(key + (Date.now() + 250));
    const at = Number((await find(file => file.startsWith(key))).slice(key.length));
    // A Windows timer tick can outlast the whole PUT. Sleep through the
    // long wait, then align these two benchmark workers before measurement.
    const {utcStart, utcEnd, utcUs} = sampleUtc();
    const deadline = (utcStart + utcEnd) / 2 + (at - utcUs / 1000);
    await sleep(Math.max(0, deadline - performance.now() - 20));
    while (performance.now() < deadline) { /* at most one coarse tick */ }
  }
  return round;
}
