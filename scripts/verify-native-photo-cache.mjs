// Real native HTTP responses through a counting proxy: no mocked image/cache headers.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import http from 'node:http';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS HTTP photo cache '));
const root = path.join(work, 'photos'); await fs.mkdir(root);
const image = path.join(root, 'photo.png');
await fs.writeFile(image, Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNQaDiAFTEMLQkAOsZYAYJCUNYAAAAASUVORK5CYII=', 'base64'));
const listener = net.createServer(); await new Promise(r => listener.listen(0, '127.0.0.1', r));
const port = listener.address().port; await new Promise(r => listener.close(r));
const native = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'data'), '--port', String(port)], { windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] });
let logs = '', stage = 'startup';
child.stdout.on('data', chunk => { logs += chunk; }); child.stderr.on('data', chunk => { logs += chunk; });
const pause = ms => new Promise(r => setTimeout(r, ms));
let urls = [], hits = [];
const proxy = http.createServer((req, res) => {
  if (req.url === '/cache-fixture') {
    res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' });
    res.end(`<!doctype html><title>Photo cache verification</title>${urls.map(url => `<img src="${url.replaceAll('&', '&amp;')}">`).join('')}`); return;
  }
  const hit = /\/(thumbnail|preview)\?/.test(req.url) ? { url: req.url } : null;
  if (hit) hits.push(hit);
  const upstream = http.request(native + req.url, { method: req.method, headers: { ...req.headers, host: `127.0.0.1:${port}` } }, response => {
    if (hit) { hit.status = response.statusCode; hit.policy = response.headers['cache-control']; }
    res.writeHead(response.statusCode, response.headers); response.pipe(res);
  });
  upstream.on('error', error => { res.writeHead(502); res.end(String(error)); }); req.pipe(upstream);
});
try {
  for (let i = 0;; i++) { try { if ((await fetch(native + '/api/setup/status')).ok) break; } catch {} if (i === 149) throw Error('Startup timeout'); await pause(100); }
  stage = 'setup';
  const setup = await fetch(native + '/api/setup', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ username: 'owner', password: 'PhotoCacheTest12345!', rootName: 'Photos', rootPath: root, autostart: false }) });
  assert.equal(setup.status, 201);
  const cookie = setup.headers.get('set-cookie').split(';')[0];
  const api = async (url, method = 'GET', body) => {
    stage = method + ' ' + url;
    let r;
    for (let i = 0;; i++) {
      try { r = await fetch(native + url, { method, headers: { Cookie: cookie, 'Content-Type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) }); break; }
      catch (error) { if (i === 29) throw error; await pause(100); }
    }
    assert.ok(r.ok, `${url}: ${r.status}`); return r.json();
  };
  await api('/api/settings/photo-locations', 'PUT', { rootIds: [1] });
  let photo;
  for (let i = 0; i < 150; i++) { photo = (await api('/api/photos')).items[0]; if (photo) break; await pause(100); }
  assert.ok(photo);
  const version = new URL(photo.thumbnail, native).searchParams.get('v');
  urls = [photo.thumbnail, `/api/photos/1/preview?path=photo.png&v=${version}`];
  await new Promise(r => proxy.listen(0, '127.0.0.1', r));
  const origin = `http://127.0.0.1:${proxy.address().port}`;
  const profileDirectory = path.join(work, 'browser-profile');
  const report = await withBrowser('about:blank', 1000, 700, async call => {
    await call('Page.enable');
    await call('Network.enable');
    await call('Network.setCookie', { name: 'homenas_rust', value: cookie.slice(cookie.indexOf('=') + 1), url: origin, httpOnly: true, sameSite: 'Strict' });
    const evaluate = async expression => { const r = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r.result.exceptionDetails) throw Error(JSON.stringify(r.result.exceptionDetails)); return r.result.result.value; };
    const loaded = async () => { for (let i = 0; i < 150; i++) { if (await evaluate(`location.pathname==='/cache-fixture' && document.images.length===2 && [...document.images].every(i=>i.complete && i.naturalWidth)`)) return; await pause(100); } throw Error('Images failed to load'); };
    await call('Page.navigate', { url: origin + '/cache-fixture' }); await loaded();
    assert.equal(hits.length, 2); assert.ok(hits.every(h => h.policy === 'private, max-age=31536000, immutable'));
    await call('Page.reload', { ignoreCache: false }); await pause(200); await loaded();
    const refreshHits = hits.length - 2;
    assert.equal(refreshHits, 0, 'Normal reload contacted native image endpoints');
    await call('Page.navigate', { url: 'about:blank' });
    await call('Page.navigate', { url: origin + '/cache-fixture' }); await loaded();
    assert.equal(hits.length, 2, 'Reopening contacted native image endpoints');
    // A fresh renderer document must receive a new source version and image bytes.
    const changed = new Date(Date.now() + 3000); await fs.utimes(image, changed, changed);
    let updated;
    for (let i = 0; i < 400; i++) { updated = (await api('/api/photos')).items[0]; if (updated.thumbnail !== photo.thumbnail) break; await pause(100); }
    assert.notEqual(updated.thumbnail, photo.thumbnail);
    const nextVersion = new URL(updated.thumbnail, native).searchParams.get('v');
    urls = [updated.thumbnail, `/api/photos/1/preview?path=photo.png&v=${nextVersion}`];
    await call('Page.navigate', { url: 'about:blank' }); await call('Page.navigate', { url: origin + '/cache-fixture' }); await loaded();
    assert.equal(hits.length, 4); assert.ok(hits.slice(2).every(h => h.status === 200));
    // Switch Cookie identity in a fresh document; the private cached variant must not bypass auth.
    await call('Network.deleteCookies', { name: 'homenas_rust', url: origin });
    await call('Page.navigate', { url: 'about:blank' }); await call('Page.navigate', { url: origin + '/cache-fixture' });
    for (let i = 0; i < 150 && hits.length < 6; i++) await pause(100);
    assert.equal(hits.length, 6); assert.ok(hits.slice(4).every(h => h.status === 401));
    return { passed: true, exe, normalReloadImageRequests: refreshHits, reopenImageRequests: 0, changedVersionImageRequests: 2, loggedOutRequestsRejected: 2, hits };
  }, { profileDirectory });
  // Restart the browser with the same profile to exercise persistent disk cache.
  const beforeRestart = hits.length;
  await withBrowser('about:blank', 1000, 700, async call => {
    await call('Page.enable');
    await call('Network.setCookie', { name: 'homenas_rust', value: cookie.slice(cookie.indexOf('=') + 1), url: origin, httpOnly: true, sameSite: 'Strict' });
    await call('Page.navigate', { url: origin + '/cache-fixture' });
    for (let i = 0;; i++) {
      const r = await call('Runtime.evaluate', { expression: `location.pathname==='/cache-fixture' && document.images.length===2 && [...document.images].every(i=>i.complete && i.naturalWidth)`, returnByValue: true });
      if (r.result.result.value) break;
      if (i === 149) throw Error('Restarted browser images failed');
      await pause(100);
    }
    assert.equal(hits.length, beforeRestart, 'Browser restart missed persistent image cache');
  }, { profileDirectory });
  report.browserRestartImageRequests = hits.length - beforeRestart;
  await fs.rm(profileDirectory, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
  await fs.writeFile(path.join(work, 'report.json'), JSON.stringify(report, null, 2)); console.log(JSON.stringify({ ...report, work }, null, 2));
} catch (error) {
  console.error('Failed stage:', stage, 'native exit:', child.exitCode, logs); throw error;
} finally { child.kill(); proxy.close(); await fs.writeFile(path.join(work, 'process.log'), logs); console.log('Cache artifacts:', work); }
