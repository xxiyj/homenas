import fs from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { withBrowser } from './headless-browser.mjs';
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS photo scroll '));
const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNQaDiAFTEMLQkAOsZYAYJCUNYAAAAASUVORK5CYII=', 'base64');
const attempts = new Map();
let hold = true, cancelled = 0, completed = 0, transientFailures = 0;
const held = new Set();
const release = () => { hold = false; for (const resume of held) resume(); held.clear(); };
const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname.startsWith('/thumb/')) {
    const n = (attempts.get(url.pathname) || 0) + 1; attempts.set(url.pathname, n);
    res.on('close', () => { if (!res.writableEnded) cancelled++; });
    if (hold) await new Promise(resolve => { held.add(resolve); res.once('close', () => { held.delete(resolve); resolve(); }); });
    await new Promise(resolve => setTimeout(resolve, 130));
    if (res.destroyed) return;
    completed++;
    if (url.pathname === '/thumb/0' && transientFailures++ === 0 || url.pathname === '/thumb/1399') res.writeHead(503).end();
    else res.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'no-store' }).end(png);
    return;
  }
  if (url.pathname === '/') { res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/styles.css"><body class="photos-mode"><main style="margin:100px 30px"><div id="gallery" class="photo-timeline"></div></main>'); return; }
  try { const bytes=await fs.readFile(path.join('public', url.pathname)); res.writeHead(200, { 'Content-Type': url.pathname.endsWith('.js') ? 'text/javascript' : 'text/css' }).end(bytes); }
  catch { res.writeHead(404).end(); }
});
await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
try {
  const report = await withBrowser(origin, 1366, 900, async call => {
    const evaluate = async expression => { const r = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r.result.exceptionDetails) throw Error(JSON.stringify(r.result.exceptionDetails)); return r.result.result.value; };
    const until = async (expression, timeout=10000) => { const begin = Date.now(); while (Date.now() - begin < timeout) { if (await evaluate(expression)) return Date.now() - begin; await new Promise(r => setTimeout(r, 50)); } throw Error('Timeout: ' + expression); };
    await until('!!document.querySelector("#gallery")');
    await evaluate(`(async()=>{
      const {createVirtualPhotos}=await import('/core/virtual-photos.js');
      window.gallery=document.querySelector('#gallery'); window.errors=[];addEventListener('error',e=>{if(e.message)errors.push(e.message)});
      window.all=Array.from({length:1400},(_,i)=>({rootId:1,path:i+'.png',name:i+'.png',takenAt:'2026-09-19T00:00:00Z',thumbnail:'/thumb/'+i}));
      window.photos=all.slice(0,96);window.size=140;
      window.virtual=createVirtualPhotos({gallery,photos:()=>photos,tileSize:()=>size,esc:s=>String(s).replaceAll('&','&amp;').replaceAll('"','&quot;').replaceAll('<','&lt;'),icon:()=>'',onEnd:()=>{}});virtual.update();
      window.visibleImages=()=>[...gallery.querySelectorAll('img')].filter(img=>{const r=img.getBoundingClientRect();return r.bottom>0&&r.top<innerHeight});
      window.visibleReady=()=>visibleImages().length>0&&visibleImages().every(img=>img.complete&&img.naturalWidth);
      window.admission=()=>({visible:visibleImages().length,missing:visibleImages().filter(img=>!img.hasAttribute('src')).length,offscreen:[...gallery.querySelectorAll('img[src]')].filter(img=>!visibleImages().includes(img)&&!img.naturalWidth).length});
      window.painted=()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)));
    })()`);
    const initialAdmission = await evaluate('(async()=>{await painted();return admission()})()');
    if(initialAdmission.visible<=16 || initialAdmission.missing || initialAdmission.offscreen>2)throw Error('First viewport admission failed: '+JSON.stringify(initialAdmission));
    const receivedStart=Date.now();
    while(!attempts.size&&Date.now()-receivedStart<3000)await new Promise(r=>setTimeout(r,25));
    if(!attempts.size)throw Error('Initial image requests were not received');
    await evaluate('window.scrollTo(0,500)');
    const nearbyAdmission=await evaluate('(async()=>{await painted();return admission()})()');
    if(nearbyAdmission.missing || nearbyAdmission.offscreen>2)throw Error('Old requests inside overscan were not reclaimed: '+JSON.stringify(nearbyAdmission));
    await evaluate('window.blockedImages=[...gallery.querySelectorAll("img[src]")];window.photos=all;virtual.update();window.scrollTo(0,5000)');
    const jumpAdmission=await evaluate('(async()=>{await painted();return admission()})()');
    if(jumpAdmission.missing || jumpAdmission.offscreen>2)throw Error('New viewport waited for blocked old images: '+JSON.stringify(jumpAdmission));
    if(!await evaluate('blockedImages.every(img=>!img.hasAttribute("src"))'))throw Error('Old viewport retained pending image sources');
    const newPaths=await evaluate('visibleImages().map(img=>new URL(img.src).pathname)');
    const newRequestStart=Date.now();
    while(!newPaths.some(p=>attempts.has(p))&&Date.now()-newRequestStart<3000)await new Promise(r=>setTimeout(r,25));
    if(!newPaths.some(p=>attempts.has(p)) || !cancelled || completed)throw Error('New viewport network requests did not bypass blocked old requests: '+JSON.stringify({cancelled,completed}));
    const blockedScroll={initialAdmission,nearbyAdmission,jumpAdmission,cancelledBeforeRelease:cancelled,newViewportRequestedBeforeRelease:true};
    await evaluate('window.size=40;virtual.update();window.scrollTo(0,0)');
    const cappedAdmission=await evaluate('(async()=>{await painted();return {...admission(),scheduled:gallery.querySelectorAll("img[src]").length}})()');
    if(cappedAdmission.visible<=300 || cappedAdmission.scheduled!==300 || cappedAdmission.offscreen!==0)throw Error('Dense viewport did not respect the 300-image cap: '+JSON.stringify(cappedAdmission));
    await evaluate(`window.peakPending=0;window.pendingObserver=new MutationObserver(()=>{window.peakPending=Math.max(peakPending,[...gallery.querySelectorAll('img[src]')].filter(img=>!img.complete).length)});pendingObserver.observe(gallery,{subtree:true,attributes:true,attributeFilter:['src']})`);
    release();
    await until('visibleReady()',30000);
    const peakPending=await evaluate('pendingObserver.disconnect();peakPending');
    if(peakPending>300)throw Error('Refilling requests exceeded the 300-image cap: '+peakPending);
    await evaluate('window.size=140;');
    await evaluate('window.photos=all.slice(0,96);virtual.update();window.scrollTo(0,0)');
    await evaluate('painted()');
    await until('visibleReady()');
    const loadedTopAttempts = attempts.get('/thumb/1');
    await evaluate('window.firstImage=gallery.querySelector("img");window.saved=[...gallery.querySelectorAll("img")];window.photos=all;virtual.update()');
    await evaluate('painted()');
    await until('gallery.style.height !== "0px" && visibleReady()');
    if (!await evaluate('gallery.querySelector("img")===firstImage && saved.every(img=>img.isConnected)')) throw Error('Appending metadata replaced existing image nodes');
    await evaluate('window.scrollTo(0,500)'); await until('visibleReady()');
    if (!await evaluate('firstImage.isConnected')) throw Error('Overlapping scroll replaced loaded image');
    const fastStart=Date.now();
    for (const y of [2000,4200,6500,9000,12500]) { await evaluate(`window.scrollTo(0,${y})`); await new Promise(r=>setTimeout(r,35)); }
    await until('visibleReady()');
    const fastScrollReadyMs=Date.now()-fastStart;
    const renderedTiles=await evaluate('gallery.querySelectorAll(".photo-tile").length');
    if(renderedTiles>250)throw Error('Unbounded rendered photo nodes: '+renderedTiles);
    await evaluate('window.lastImages=visibleImages();window.scrollTo(0,0)'); await until('visibleReady()');
    if(!await evaluate('gallery.querySelector("img")===firstImage'))throw Error('Returning to top discarded cached image nodes');
    // Retry only the intentionally failed thumbnail; cached top photos need no second request.
    if(attempts.get('/thumb/1')!==loadedTopAttempts)throw Error('Returning to top requested a loaded thumbnail again');
    await evaluate('window.scrollTo(0,12500)');await until('visibleReady()');
    if(!await evaluate('lastImages.every(img=>img.isConnected&&img.naturalWidth)'))throw Error('Returning to recent rows lost loaded nodes');
    await evaluate('window.size=188;virtual.update()');await until('visibleReady()');
    await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});await until('visibleReady()');
    hold=true;
    await evaluate('window.scrollTo(0,8000);');
    const mobileAdmission=await evaluate('(async()=>{await painted();return admission()})()');
    if(!mobileAdmission.visible || mobileAdmission.missing || mobileAdmission.offscreen>2)throw Error('Mobile viewport admission failed: '+JSON.stringify(mobileAdmission));
    release();await until('visibleReady()');
    if(await evaluate('document.documentElement.scrollWidth>innerWidth'))throw Error('Mobile timeline overflow');
    await evaluate('window.scrollTo(0,document.documentElement.scrollHeight)');await until('!!gallery.querySelector(".image-error")');
    if(attempts.get('/thumb/1399')!==3)throw Error('Permanent image failure did not stop after three attempts');
    const screenshot=await call('Page.captureScreenshot',{format:'png'});await fs.writeFile(path.join(work,'mobile.png'),Buffer.from(screenshot.result.data,'base64'));
    await evaluate('virtual.dispose()');
    if((await evaluate('errors')).length)throw Error(await evaluate('JSON.stringify(errors)'));
    return {passed:true,photos:1400,blockedScroll,cappedAdmission,peakPending,mobileAdmission,delayedThumbnailMs:130,fastScrollReadyMs,renderedTiles,checks:['Visible viewport admitted up to 300 pending images, with at most two offscreen prefetches','Dense viewport caps pending images at 300 and eventually loads all visible images','Large jump cancels blocked old requests and starts new viewport network requests before releasing responses','Append preserves image nodes','Scroll preserves overlapping rows','Rapid scroll prioritizes visible thumbnails','Return to top and recent rows reuses loaded images without requests','Zoom and mobile viewport admission','Transient retry and permanent error after three attempts']};
  });
  await fs.writeFile(path.join(work,'report.json'),JSON.stringify(report,null,2));console.log(JSON.stringify({...report,work},null,2));
} finally { release();server.closeAllConnections();await new Promise(resolve=>server.close(resolve)); }
