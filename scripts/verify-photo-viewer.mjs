// Real browser regression for delayed metadata, progressive display and stale requests.
import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import os from 'node:os';
import assert from 'node:assert/strict';
import sharp from 'sharp';
import { withBrowser } from './headless-browser.mjs';
const pause=ms=>new Promise(r=>setTimeout(r,ms));
const work=await fs.mkdtemp(path.join(os.tmpdir(),'HomeNAS photo viewer '));
const roots=[{id:1,name:'Fixture',canWrite:true,canDelete:true}];
const images={};
for(const [type,width,height] of [['thumbnail',360,240],['preview',1600,1067],['original',6000,4000]]) images[type]=await sharp({create:{width,height,channels:3,background:'#72ad91'}}).jpeg().toBuffer();
const items=['a.jpg','b.jpg','broken.jpg'].map(name=>({rootId:1,path:name,name,size:3000000,width:6000,height:4000,takenAt:'2025-01-01T00:00:00Z',timeSource:'mtime',thumbnail:'/api/photos/1/thumbnail?path='+name,original:'/api/photos/1/original?path='+name}));
const requests=[];
let version=1, login=0, listings=0;
const server=http.createServer(async(req,res)=>{
  try {
    const url=new URL(req.url,'http://localhost');
    const json=value=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value));};
    if(['/api/auth/me','/api/auth/login','/api/auth/logout'].includes(url.pathname)) res.setHeader('Set-Cookie','session='+ (++login)+'; Path=/; HttpOnly; SameSite=Lax');
    if(url.pathname==='/api/photos'){listings++;return json({items:items.map(item=>({...item,thumbnail:item.thumbnail+'&v='+version})),total:3,years:[{year:2025,count:3}]});}
    if(url.pathname.startsWith('/api/photos/1/')){
      const kind=url.pathname.split('/').pop(),name=url.searchParams.get('path');requests.push({kind,name,time:Date.now()});
      if(kind==='ai'){await pause(name==='a.jpg'?1400:80);return json({labels:[{label:name+' metadata'}],people:[]});}
      await pause(kind==='preview'?400:kind==='original'?900:0);
      if(name==='broken.jpg'&&kind!=='thumbnail'){res.writeHead(404);return res.end();}
      res.setHeader('Cache-Control','private, no-cache');res.setHeader('Vary','Cookie');res.setHeader('ETag','"fixture-'+version+'"');
      if(req.headers['if-none-match']==='"fixture-'+version+'"'){res.writeHead(304);return res.end();}
      res.setHeader('Content-Type','image/jpeg');return res.end(images[kind]);
    }
    if(url.pathname.startsWith('/api/'))return json(url.pathname==='/api/setup/status'?{needsSetup:false}:['/api/auth/me','/api/auth/login'].includes(url.pathname)?{user:{id:1,username:'owner',role:'owner'}}:url.pathname==='/api/system'?{roots,photoCount:3}:url.pathname==='/api/albums'?{albums:[]}:{items:[]});
    const name=url.pathname==='/'?'index.html':url.pathname.slice(1);
    if(!/^[a-zA-Z0-9_/-]+\.(html|js|css)$/.test(name)||name.includes('..')){res.writeHead(404);return res.end();}
    res.setHeader('Content-Type',name.endsWith('.js')?'text/javascript':name.endsWith('.css')?'text/css':'text/html');res.end(await fs.readFile(path.join('public',name)));
  }catch(error){res.writeHead(500);res.end(error.message);}
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const report=[];
try {
 for(const [width,height] of [[1366,900],[390,844]]){
  await withBrowser('http://127.0.0.1:'+server.address().port,width,height,async call=>{
    const evaluate=async expression=>{const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(r.result.exceptionDetails)throw Error(JSON.stringify(r.result.exceptionDetails));return r.result.result.value;};
    const until=async expression=>{for(let i=0;i<200;i++){if(await evaluate(expression))return;await pause(30);}throw Error('DOM timeout '+expression+' '+await evaluate('document.body.innerText'));};
    await until('!!document.querySelector("[data-view=photos]")');
    await evaluate(`window.errors=[];addEventListener('unhandledrejection',e=>errors.push(String(e.reason)));document.querySelector('[data-view=photos]').click()`);
    await until('document.querySelectorAll(".photo-tile").length===3');
    await until('[...document.querySelectorAll(".photo-tile img")].every(img=>img.complete&&img.naturalWidth)');
    await evaluate('window.firstImages=[...document.querySelectorAll(".photo-tile img")]');
    const beforeReturn=requests.length;
    await evaluate(`document.querySelector('[data-view=overview]').click();document.querySelector('[data-view=photos]').click()`);
    await until('document.querySelectorAll(".photo-tile").length===3');
    await pause(100);
    assert(await evaluate('firstImages.every(img=>img.isConnected&&img.complete&&img.naturalWidth)'), 'Navigation discarded loaded thumbnail nodes');
    assert(!requests.slice(beforeReturn).some(r=>r.kind==='thumbnail'),'Navigation revalidated loaded thumbnails');
    const start=Date.now();
    await evaluate(`document.querySelector('[data-photo-id="1:a.jpg"]').click()`);
    await until('document.querySelector(".photo-dialog")?.open && !!document.querySelector(".photo-viewer img:not([hidden])")');
    const firstVisibleMs=Date.now()-start;
    assert(firstVisibleMs<1100, 'Metadata blocked opening: '+firstVisibleMs);
    assert(!await evaluate(`document.querySelector('.photo-ai-summary').textContent.includes('a.jpg metadata')`));
    await until('document.querySelector(".photo-viewer img:not([hidden])")?.naturalWidth===1600');
    assert(!requests.some(r=>r.kind==='original'&&r.time>=start),'Original requested before user asks');
    await evaluate('window.firstPreview=document.querySelector(".photo-viewer img:not([hidden])");document.querySelector("#close-photo").click()');
    await pause(40);
    const beforeReopen=requests.length;
    assert(await evaluate(`document.querySelector('[data-photo-id="1:a.jpg"]').click();document.querySelector('.photo-viewer img:not([hidden])')===firstPreview`),'Reopen did not synchronously reuse decoded preview');
    await pause(120);
    assert(!requests.slice(beforeReopen).some(r=>r.kind!=='ai'),'Reopen requested image again');
    await evaluate(`document.querySelector('#photo-actual-size').click()`);await pause(100);
    assert.equal(await evaluate('document.querySelector(".photo-viewer img:not([hidden])")?.naturalWidth'),1600,'Preview vanished while loading original');
    await until('document.querySelector(".photo-viewer.actual-size img:not([hidden])")?.naturalWidth===6000');
    await evaluate(`document.querySelector('#photo-actual-size').click()`);
    assert.equal(await evaluate('document.querySelector(".photo-viewer").classList.contains("actual-size")'),false);
    await evaluate(`document.querySelector('#close-photo').click()`);
    // Close A during its pending metadata and preview; B must retain its own image/details.
    await evaluate(`document.querySelector('[data-photo-id="1:a.jpg"]').click()`);await pause(50);
    await evaluate(`document.querySelector('#close-photo').click()`);await pause(50);
    await evaluate(`document.querySelector('[data-photo-id="1:b.jpg"]').click()`);
    await until(`document.querySelector('.photo-ai-summary').textContent.includes('b.jpg metadata')`);await pause(1500);
    assert(!await evaluate(`document.querySelector('.photo-ai-summary').textContent.includes('a.jpg metadata')`));
    assert.equal(await evaluate(`document.querySelector('.photo-viewer img:not([hidden])')?.alt`),'b.jpg');
    await evaluate(`document.querySelector('#close-photo').click()`);await pause(40);
    await evaluate(`document.querySelector('[data-photo-id="1:broken.jpg"]').click()`);
    await until(`document.querySelector('.photo-viewer-status').textContent.includes('原图加载失败')`);
    assert.equal(await evaluate('document.querySelector(".photo-viewer img:not([hidden])")?.naturalWidth'),360,'Error removed thumbnail');
    await evaluate('document.querySelector("#close-photo").click()');await pause(40);
    version++;
    const beforeVersion=requests.length;
    await evaluate('document.querySelector("#photo-refresh").click()');
    await until(`[...document.querySelectorAll('.photo-tile img')].length===3&&[...document.querySelectorAll('.photo-tile img')].every(img=>img.src.includes('v=${version}')&&img.complete&&img.naturalWidth)`);
    assert.equal(requests.slice(beforeVersion).filter(r=>r.kind==='thumbnail').length,3,'Changed versions did not load new thumbnails');
    await evaluate(`window.beforeLogoutImages=[...document.querySelectorAll('.photo-tile img')];window.confirm=()=>true;document.querySelector('#profile-button').click()`);
    await until('!!document.querySelector("#login-form")');
    assert(await evaluate('[...firstImages,...beforeLogoutImages,firstPreview].every(img=>!img.hasAttribute("src"))'),'Logout retained private images');
    const beforeLogin=listings;
    await evaluate(`const form=document.querySelector('#login-form');form.elements.username.value='owner';form.elements.password.value='fixture-password';form.dispatchEvent(new Event('submit',{bubbles:true,cancelable:true}))`);
    await until('document.querySelectorAll(".photo-tile img").length===3&&[...document.querySelectorAll(".photo-tile img")].every(img=>img.complete&&img.naturalWidth)');
    assert(listings>beforeLogin,'New login skipped authorized photo listing');
    assert(await evaluate('beforeLogoutImages.every(img=>!img.isConnected)'),'New login reused prior session nodes');
    assert.deepEqual(await evaluate('window.errors'),[]);
    await fs.writeFile(path.join(work,`viewer-${width}.png`),Buffer.from((await call('Page.captureScreenshot',{format:'png'})).result.data,'base64'));
    report.push({width,height,firstVisibleMs,checks:['Return to Photos retains decoded thumbnails with zero image requests','Reopen retains decoded preview synchronously with zero image requests','Changed source versions load fresh images','Logout clears private image nodes; next login requires a fresh authorized listing','Image opens before delayed AI metadata','Thumbnail then 1600px preview','Full original only on request','Preview retained during full load','Actual-size and fit toggle','Closed request cannot overwrite next photo','Failed preview/original retains thumbnail','No unhandled errors']});
  });
 }
 await fs.writeFile(path.join(work,'report.json'),JSON.stringify(report,null,2));console.log(JSON.stringify({work,report},null,2));
}finally{server.closeAllConnections();await new Promise(r=>server.close(r));}
