import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
import sharp from 'sharp';
import { withBrowser } from './headless-browser.mjs';
import { photoBrowserProbe } from './photo-browser-probe.js';
import { pause, writeReport } from './browser-test-utils.mjs';

const roots=[{id:1,name:'Browser fixture',canWrite:true,canDelete:true}];
const image=await sharp({create:{width:1024,height:768,channels:3,background:'#72ad91'}}).png().toBuffer();
const items=Array.from({length:10_000},(_,i)=>({rootId:1,path:`photo-${i}.png`,name:`photo-${i}.png`,size:100,width:1024,height:768,takenAt:new Date(Date.UTC(2025,10,1)-i*60_000).toISOString(),timeSource:'mtime',favorite:false,thumbnail:'/fixture.png',original:'/fixture.png'}));
const server=http.createServer(async(req,res)=>{
  try {
    const url=new URL(req.url,'http://localhost');
    const json=value=>{res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value));};
    if(url.pathname==='/fixture.png'){res.setHeader('Content-Type','image/png');return res.end(image);}
    if(url.pathname==='/__probe.js'){res.setHeader('Content-Type','text/javascript');return res.end(`(${photoBrowserProbe.toString()})()`);}
    if(url.pathname==='/api/photos/favorite') {let body='';for await(const chunk of req)body+=chunk;return json({favorite:JSON.parse(body).favorite});}
    if(url.pathname==='/api/photos') {
      if(url.searchParams.get('favorite')==='1')await pause(250);
      const offset=Number(url.searchParams.get('cursor')||0),limit=Number(url.searchParams.get('limit')||96);
      return json({items:items.slice(offset,offset+limit),total:items.length,nextCursor:offset+limit<items.length?String(offset+limit):null,years:[{year:2025,count:items.length}]});
    }
    if(url.pathname==='/api/files'){
      await pause(100);const page=Number(url.searchParams.get('page')||0);
      return json({items:Array.from({length:200},(_,i)=>({name:`file-${page*200+i}.txt`,path:`file-${page*200+i}.txt`,type:'file',size:100,extension:'txt',modifiedAt:'2025-01-01T00:00:00Z'})),total:10_000,page,limit:200});
    }
    if(url.pathname.startsWith('/api/'))return json(url.pathname==='/api/setup/status'?{needsSetup:false}:url.pathname==='/api/auth/me'?{user:{id:1,username:'owner',role:'owner'}}:url.pathname==='/api/system'?{roots,photoCount:items.length}:url.pathname==='/api/albums'?{albums:[{id:1,name:'Fixture album',photo_count:items.length}]}:{});
    const name=url.pathname==='/'?'index.html':url.pathname.slice(1);
    if(!/^[a-zA-Z0-9_/-]+\.(html|js|css)$/.test(name)||name.includes('..')){res.writeHead(404);return res.end();}
    const content=await fs.readFile(path.join('public',name),'utf8');res.setHeader('Content-Type',name.endsWith('.js')?'text/javascript':name.endsWith('.css')?'text/css':'text/html');
    res.end(name==='index.html'?content.replace('</body>','<script type="module" src="/__probe.js"></script></body>'):content);
  }catch(error){res.writeHead(500);res.end(error.message);}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const results=[];
try {
  for(const [width,height] of [[1366,900],[390,844]]) {
    await withBrowser(`http://127.0.0.1:${server.address().port}`,width,height,async call=>{
      let value;
      for(let i=0;i<1800;i++){
        const result=await call('Runtime.evaluate',{expression:'document.body?.dataset.result',returnByValue:true});value=result.result?.result?.value;
        if(value)break;await pause(100);
      }
      if(!value)throw Error('Browser validation timed out');
      const result=JSON.parse(value);results.push(result);console.log(JSON.stringify(result));
      const screenshot=await call('Page.captureScreenshot',{format:'png'});await fs.writeFile(`.data/photos-${width}.png`,Buffer.from(screenshot.result.data,'base64'));
    });
  }
  await writeReport('validation-browser.json',{measuredAt:new Date().toISOString(),fixture:'Mock API 10,000 photo rows; real browser JS/DOM, shared generated PNG. This is a DOM/lifecycle test, not a server or image benchmark.',results});
  assert.ok(results.every(r=>r.ok),'Browser validation failed');
} finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
