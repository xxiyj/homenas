// Replay actual native thumbnail payloads with a fresh browser and identical
// network conditions. Inputs contain only isolated generated image responses.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { withBrowser } from './headless-browser.mjs';

const [baselinePayloads, candidatePayloads, baselineScript, baselineStyles] = process.argv.slice(2);
assert(baselinePayloads && candidatePayloads && baselineScript && baselineStyles,
  'Usage: node scripts/verify-photo-first-viewport.mjs baseline-payloads candidate-payloads baseline-script baseline-styles');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS first viewport '));
const pause = ms => new Promise(r => setTimeout(r, ms));
const report = { fixture: '40 actual native thumbnail payloads, empty browser caches; Edge network emulation: 150 ms latency, 250000 bytes/sec download. Replay excludes native generation and live tunnel latency.' };

async function run(label, payloadDirectory, script, styles) {
  const names = (await fs.readdir(payloadDirectory)).sort((a, b) => Number(a) - Number(b));
  assert.equal(names.length, 40);
  const payloads = await Promise.all(names.map(name => fs.readFile(path.join(payloadDirectory, name))));
  let active = 0, peak = 0, attempts = 0;
  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://localhost');
    if (url.pathname.startsWith('/thumb/')) {
      const bytes = payloads[Number(url.pathname.split('/').pop())];
      attempts++; active++; peak = Math.max(peak, active);
      res.on('close', () => active--);
      res.writeHead(200, { 'Content-Type': bytes[0] === 255 ? 'image/jpeg' : 'image/webp', 'Content-Length': bytes.length, 'Cache-Control': 'private, max-age=31536000, immutable' }).end(bytes);
      return;
    }
    if (url.pathname === '/') {
      res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="/styles.css"><body class="photos-mode"><main style="margin:100px 30px"><div id="gallery" class="photo-timeline"></div></main>');
      return;
    }
    const file = url.pathname === '/styles.css' ? styles : script;
    res.writeHead(200, { 'Content-Type': url.pathname.endsWith('.css') ? 'text/css' : 'text/javascript' }).end(await fs.readFile(file));
  });
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  try {
    return await withBrowser(`http://127.0.0.1:${server.address().port}`, 1366, 900, async call => {
      const evaluate = async expression => {
        const r = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
        if (r.result.exceptionDetails) throw Error(JSON.stringify(r.result.exceptionDetails));
        return r.result.result.value;
      };
      for (let i = 0; !await evaluate('!!document.querySelector("#gallery")'); i++) { assert(i < 200); await pause(50); }
      await call('Network.enable');
      await call('Network.emulateNetworkConditions', { offline: false, latency: 150, downloadThroughput: 250000, uploadThroughput: 1000000 });
      await evaluate(`(async()=>{
        const {createVirtualPhotos}=await import('/core/virtual-photos.js');
        window.gallery=document.querySelector('#gallery');
        const photos=Array.from({length:40},(_,i)=>({rootId:1,path:String(i),name:String(i),takenAt:'2026-09-07T00:00:00Z',thumbnail:'/thumb/'+i+'?v=stable'}));
        window.virtual=createVirtualPhotos({gallery,photos:()=>photos,tileSize:()=>140,esc:s=>s,icon:()=>'',onEnd:()=>{}});
        window.started=performance.now(); window.loadedAt=[];
        gallery.addEventListener('load',e=>{if(e.target.tagName==='IMG')loadedAt.push(performance.now()-started)},true);
        virtual.update();
      })()`);
      let status;
      for (let i = 0; i < 900; i++) {
        status = await evaluate(`({count:gallery.querySelectorAll('img').length,loaded:loadedAt.length,errors:gallery.querySelectorAll('.image-error').length})`);
        if (status.loaded === 40 || status.errors) break;
        await pause(50);
      }
      assert.equal(status.loaded, 40, JSON.stringify(status));
      assert.equal(attempts, 40, 'Stable viewport should fetch every thumbnail exactly once');
      const timing = await evaluate('({firstImageMs:Math.round(loadedAt[0]),allImagesMs:Math.round(Math.max(...loadedAt))})');
      if (label === 'candidate') {
        await pause(250); // The stylesheet fades the final decoded image in over 200 ms.
        assert(await evaluate(`[...gallery.querySelectorAll('.photo-tile')].every(tile=>tile.classList.contains('image-ready')&&getComputedStyle(tile.querySelector('img')).opacity==='1')`));
      }
      const screenshot = await call('Page.captureScreenshot', { format: 'png' });
      await fs.writeFile(path.join(work, label+'.png'), Buffer.from(screenshot.result.data, 'base64'));
      await evaluate('virtual.dispose()');
      return { ...timing, imageCount: 40, requests: attempts, bytes: payloads.reduce((sum, b) => sum+b.length, 0), serverPeakConnections: peak };
    });
  } finally { server.closeAllConnections(); await new Promise(r => server.close(r)); }
}

report.baseline = await run('baseline', baselinePayloads, baselineScript, baselineStyles);
report.candidate = await run('candidate', candidatePayloads, 'public/core/virtual-photos.js', 'public/styles.css');
assert(report.candidate.bytes < report.baseline.bytes * .5, 'Upgrade must materially reduce payload size');
assert(report.candidate.allImagesMs < report.baseline.allImagesMs * .65, 'Constrained-network viewport did not improve');
report.passed = true;
await fs.writeFile(path.join(work, 'report.json'), JSON.stringify(report, null, 2));
console.log(JSON.stringify({ ...report, work }, null, 2));
