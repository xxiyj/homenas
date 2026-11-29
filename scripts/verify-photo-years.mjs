import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { withBrowser } from './headless-browser.mjs';

const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS photo year navigation '));
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNQaDiAFTEMLQkAOsZYAYJCUNYAAAAASUVORK5CYII=', 'base64');
const items = [2026, 2025, 2024].flatMap((year, group) => Array.from({ length: [245, 397, 238][group] }, (_, i) => ({
  rootId: 1, path: `${year}-${i}.png`, name: `${year}-${i}.png`, takenAt: new Date(Date.UTC(year, 5, 15) - i * 60000).toISOString(), thumbnail: '/fixture.png', favorite: true,
})));
const requests = [];
let slowPage = null, failPage = null;
const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname === '/api/albums') { res.setHeader('Content-Type', 'application/json'); res.end('{"albums":[]}'); return; }
  if (url.pathname === '/api/photos') {
    const q = url.searchParams, limit = Number(q.get('limit') || 96), offset = Number(q.get('cursor') || Number(q.get('page') || 0) * limit);
    const page = offset / limit;
    requests.push(Object.fromEntries(q));
    if (page === slowPage) await new Promise(resolve => setTimeout(resolve, 500));
    if (page === failPage) { res.writeHead(503, { 'Content-Type': 'application/json' }).end('{"error":"fixture failure"}'); return; }
    const filtered = items.filter(item => (!q.get('from') || item.takenAt >= q.get('from')) && (!q.get('before') || item.takenAt < q.get('before')));
    const counts = new Map();
    for (const item of filtered) { const year = new Date(item.takenAt).getFullYear(); counts.set(year, (counts.get(year) || 0) + 1); }
    res.setHeader('Content-Type', 'application/json');
    res.end(JSON.stringify({ items: filtered.slice(offset, offset + limit), total: filtered.length, nextCursor: offset + limit < filtered.length ? String(offset + limit) : null, years: [...counts].map(([year, count]) => ({ year, count })) }));
    return;
  }
  if (url.pathname === '/fixture.png') { res.writeHead(200, { 'Content-Type': 'image/png' }).end(png); return; }
  if (url.pathname === '/') {
    res.setHeader('Content-Type', 'text/html');
    res.end(`<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/styles.css"><body class="photos-mode"><div class="main-area"><header class="topbar">HomeNAS · 照片</header><main id="container" style="margin:100px 60px 30px 30px"></main><script type="module">
      import {createPhotoTimeline} from '/photo-timeline.js';
      window.state={view:'photos',photos:[],albums:[]};window.errors=[];window.toasts=[];
      addEventListener('error',e=>errors.push(e.message));addEventListener('unhandledrejection',e=>errors.push(String(e.reason)));
      const esc=s=>String(s).replaceAll('&','&amp;').replaceAll('"','&quot;').replaceAll('<','&lt;');
      const api=async(url,options)=>{const r=await fetch(url,options);if(!r.ok)throw Error('HTTP '+r.status);return r.json()};
      window.timeline=createPhotoTimeline({state,api,esc,icon:()=>'',empty:()=>'',toast:s=>toasts.push(s),openPhoto:()=>{},createAlbum:()=>{},loadView:()=>timeline.render(container)});
      window.visiblePhotos=()=>[...container.querySelectorAll('[data-photo-id]')].filter(n=>{const r=n.getBoundingClientRect();return r.bottom>0&&r.top<innerHeight});
      window.visibleYear=y=>visiblePhotos().some(n=>n.dataset.photoId.startsWith('1:'+y+'-'));
      window.years=()=>[...container.querySelectorAll('[data-year]')].map(n=>n.dataset.year);
      window.ready=timeline.render(container);
    </script></div>`);
    return;
  }
  try {
    const name = url.pathname.slice(1);
    if (!/^[\w/-]+\.(js|css)$/.test(name)) throw Error('Not found');
    res.setHeader('Content-Type', name.endsWith('.js') ? 'text/javascript' : 'text/css');
    res.end(await fs.readFile(path.join('public', name)));
  } catch { res.writeHead(404).end(); }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
try {
  const results = [];
  for (const [width, height] of [[1366, 900], [390, 844]]) {
    requests.length = 0;
    const result = await withBrowser(`http://127.0.0.1:${server.address().port}`, width, height, async call => {
      const evaluate = async expression => {
        const r = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
        if (r.result.exceptionDetails) throw Error(JSON.stringify(r.result.exceptionDetails));
        return r.result.result.value;
      };
      const until = async expression => {
        for (let i = 0; i < 200; i++) { if (await evaluate(expression)) return; await new Promise(r => setTimeout(r, 25)); }
        throw Error('Timed out: ' + expression + ' ' + await evaluate('JSON.stringify({years:years(),photos:state.photos.length,toasts,errors,scrollY})'));
      };
      const click = year => evaluate(`document.querySelector('[data-year="${year}"]').click()`);
      const checkHeading = async year => {
        await evaluate('new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))');
        const position = await evaluate(`(()=>{const n=[...container.querySelectorAll('.photo-day-heading')].find(n=>n.querySelector('time')?.dateTime.startsWith('${year}-'));const h=document.querySelector('.topbar').getBoundingClientRect();const r=n?.getBoundingClientRect();return {top:r?.top,bottom:r?.bottom,toolbarBottom:h.bottom}})()`);
        assert.ok(position.top >= position.toolbarBottom + 5 && position.bottom <= height, 'Date title hidden after year jump: '+JSON.stringify(position));
        return position;
      };

      await until('!!window.ready'); await evaluate('ready');
      const allYears = ['', '2026', '2025', '2024'];
      assert.deepEqual(await evaluate('years()'), allYears);
      const beforeJump = requests.length;
      await click(2024);
      await until('visibleYear(2024) && state.photos.some(p=>p.path.startsWith("2024-"))');
      const headingPosition = await checkHeading(2024);
      assert.deepEqual(await evaluate('years()'), allYears, 'Jump removed other year buttons');
      assert.equal(await evaluate('state.year'), null, 'Year navigation set a query filter');
      assert.ok(requests.slice(beforeJump).some(q => q.page === '6'), 'Jump did not seek directly to the target page');
      assert.ok(requests.slice(beforeJump).length <= 5, 'Jump fetched all preceding metadata');
      assert.ok(requests.every(q => !q.from && !q.before), 'Year navigation added a date filter');
      // A jump page includes the end of the preceding year. Loading newer pages
      // must preserve the current image position while making that year browsable.
      await until('!!document.querySelector("#timeline-previous button")');
      const firstBeforePrepend = await evaluate('state.photos[0].path');
      const beforePrepend = await evaluate(`(()=>{const n=visiblePhotos()[0];window.anchorId=n.dataset.photoId;return n.getBoundingClientRect().top})()`);
      await evaluate('document.querySelector("#timeline-previous button").click()');
      await until(`state.photos[0].path!==${JSON.stringify(firstBeforePrepend)}`);
      const afterPrepend = await evaluate('[...container.querySelectorAll("[data-photo-id]")].find(n=>n.dataset.photoId===anchorId)?.getBoundingClientRect().top');
      assert.ok(Math.abs(beforePrepend - afterPrepend) < 2, `Prepending moved the visible image: ${beforePrepend} -> ${afterPrepend}`);
      await evaluate(`document.querySelector('.photo-timeline').scrollIntoView()`);
      await until('visibleYear(2025)');
      await click(2025); await until('visibleYear(2025) && state.photos.some(p=>p.path==="2025-0.png")');
      await checkHeading(2025);
      assert.deepEqual(await evaluate('years()'), allYears);
      // The "all" entry returns to the newest page; stale delayed jumps cannot
      // replace it after the user has chosen another destination.
      await click(''); await until('scrollY===0 && state.photos[0]?.path==="2026-0.png"');
      slowPage = 6;
      await click(2024); await new Promise(r => setTimeout(r, 50)); await click('');
      await new Promise(r => setTimeout(r, 600));
      assert.equal(await evaluate('state.photos[0].path'), '2026-0.png');
      slowPage = null;
      failPage = 6;
      const beforeFailure = await evaluate('toasts.length');
      await click(2024); await until(`toasts.length>${beforeFailure}`);
      assert.equal(await evaluate('document.querySelector("[data-year].active").dataset.year'), '');
      failPage = null;
      await click(2024); await until('visibleYear(2024)');
      // Real collection/date filters remain active while navigating their years.
      await evaluate(`state.favoriteOnly=true;state.albumId='9';state.personId='2';state.from='2024-01-01T00:00:00.000Z';state.before='2026-01-01T00:00:00.000Z';window.scrollTo(0,0);timeline.render(container)`);
      await until('years().length===3 && years().includes("2025") && !years().includes("2026")');
      await click(2024); await until('visibleYear(2024)');
      const filteredJump = requests.findLast(q => q.page);
      assert.equal(filteredJump.favorite, '1'); assert.equal(filteredJump.albumId, '9'); assert.equal(filteredJump.personId, '2');
      assert.equal(filteredJump.from, '2024-01-01T00:00:00.000Z'); assert.equal(filteredJump.before, '2026-01-01T00:00:00.000Z');
      assert.deepEqual(await evaluate('errors'), []);
      const screenshot = await call('Page.captureScreenshot', { format: 'png' });
      await fs.writeFile(path.join(work, `years-${width}.png`), Buffer.from(screenshot.result.data, 'base64'));
      await evaluate('timeline.dispose()');
      return { width, height, passed: true, jumpPage: 6, headingPosition, anchorShift: afterPrepend - beforePrepend, checks: ['Date heading stays below sticky toolbar', 'Year jumps preserve all year navigation', 'Direct target-page seek without year date filters', 'Newer-page prepend preserves viewport anchor', 'Newer and older years remain browsable', 'All returns to newest page', 'Fast destination changes cancel stale jumps', 'Failed jump preserves data and supports retry', 'Existing collection and date filters survive year navigation'] };
    });
    results.push(result);
  }
  const report = { passed: true, fixture: '880 photos across three years; real browser modules with paginated mock API', results };
  await fs.writeFile(path.join(work, 'report.json'), JSON.stringify(report, null, 2));
  console.log(JSON.stringify({ ...report, work }, null, 2));
} finally { server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
