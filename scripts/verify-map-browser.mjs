import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
import { withBrowser } from './headless-browser.mjs';
import { pause, writeReport } from './browser-test-utils.mjs';

async function probe() {
  try {
    const { renderChinaPhotoMap } = await import('/components/china-photo-map.js');
    const { buildPhotos } = await import('/pages/photos.js');
    const esc = value => String(value).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
    const check = (ok, message) => { if (!ok) throw Error(message); };
    const view = document.querySelector('main');
    let geographyRequests = 0, mapRequests = 0, opened;
    const api = async url => {
      if (url.includes('china-map.json')) geographyRequests++;
      if (url.includes('/api/photos/map')) mapRequests++;
      return (await fetch(url)).json();
    };
    const options = {api, esc, icon:() => '', onOpen:city => {opened=city.code;}};
    let start = performance.now();
    await renderChinaPhotoMap(view, options);
    const firstMs = performance.now()-start;
    check(view.querySelectorAll('.city-photo-marker').length === 2, 'City markers missing');
    const svg = view.querySelector('.china-photo-map');
    const originalBox = svg.getAttribute('viewBox');
    view.querySelector('[data-map-zoom="1"]').click();
    check(svg.getAttribute('viewBox') !== originalBox, 'Zoom did not change viewBox');
    view.querySelector('[data-map-reset]').click();
    check(svg.getAttribute('viewBox') === originalBox, 'Reset failed');
    const search = view.querySelector('input'); search.value = '北京'; search.dispatchEvent(new Event('input'));
    check(view.querySelectorAll('.city-album-row').length === 1, 'City search failed');
    view.querySelector('.city-album-row').click();
    check(opened === '110000', 'City did not open');
    start = performance.now(); await renderChinaPhotoMap(view, options);
    const repeatMs = performance.now()-start;
    check(geographyRequests === 1 && mapRequests === 2, 'Geometry cache or fresh photo requests failed');
    check(document.documentElement.scrollWidth <= innerWidth, 'Map horizontal overflow');
    document.body.dataset.mapReady = 'true';
    await new Promise(resolve => { window.continueProbe = resolve; });
    const state = {system:{},roots:[{id:1}],photoSection:'albums',user:{role:'owner'}};
    const render = buildPhotos({ state, api, esc, icon:() => '', scope:{onDispose:() => {}}, loadView:() => {} });
    await render(view);
    check(view.textContent.includes('自动汇集符合条件的照片'), 'Smart album explanation missing');
    check(view.textContent.includes('有 GPS 位置'), 'Readable album rule missing');
    check(!view.querySelector('.ai-list-item-main span').textContent.includes('hasLocation'), 'Raw JSON displayed');
    check(document.documentElement.scrollWidth <= innerWidth, 'Albums horizontal overflow');
    document.body.dataset.result = JSON.stringify({ok:true,width:innerWidth,firstMs,repeatMs,geographyRequests,mapRequests});
  } catch (error) { document.body.dataset.result = JSON.stringify({ok:false,error:error.stack}); }
}

const server = http.createServer(async (req,res) => {
  try {
    const url = new URL(req.url,'http://localhost');
    const json = value => { res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value)); };
    if (url.pathname === '/') { res.setHeader('Content-Type','text/html');return res.end(`<html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><link rel="stylesheet" href="/styles.css"><main style="padding:16px;max-width:1400px;margin:auto"></main><script type="module">(${probe.toString()})()</script></html>`); }
    if (url.pathname === '/api/photos/map') return json({cities:[
      {code:'110000',name:'北京市',province:'北京市',longitude:116.4,latitude:39.9,photoCount:123,cover:null},
      {code:'310000',name:'上海市',province:'上海市',longitude:121.47,latitude:31.23,photoCount:456,cover:null}
    ],locatedCount:579,unlocatedCount:1,total:580});
    if (url.pathname === '/api/smart-albums') return json({albums:[{id:1,name:'旅行照片',queryJson:{hasLocation:true,from:'2026-01-01T00:00:00Z'}}]});
    const name = url.pathname.slice(1);
    if (!/^[a-zA-Z0-9_/-]+\.(js|css|json)$/.test(name) || name.includes('..')) {res.writeHead(404);return res.end();}
    res.setHeader('Content-Type',name.endsWith('.js')?'text/javascript':name.endsWith('.css')?'text/css':'application/json');
    res.end(await fs.readFile(path.join('public',name)));
  } catch(error) {res.writeHead(500);res.end(error.message);}
});
await new Promise(resolve => server.listen(0,'127.0.0.1',resolve));
const results=[];
await fs.mkdir('.data',{recursive:true});
try {
  for (const [width,height] of [[1366,900],[390,844]]) await withBrowser(`http://127.0.0.1:${server.address().port}`,width,height,async call => {
    let result, captured=false;
    for(let i=0;i<300;i++) {
      const state = (await call('Runtime.evaluate',{expression:'({...document.body?.dataset})',returnByValue:true})).result.result.value;
      if(state.mapReady && !captured) {
        const shot = await call('Page.captureScreenshot',{format:'png'});
        await fs.writeFile(`.data/map-${width}.png`,Buffer.from(shot.result.data,'base64'));
        await call('Runtime.evaluate',{expression:'window.continueProbe()'});captured=true;
      }
      if(state.result) {result=JSON.parse(state.result);break;}
      await pause(100);
    }
    assert.ok(result,'Browser verification timeout');results.push(result);console.log(result);
    assert.ok(result.ok,result.error);
    const shot = await call('Page.captureScreenshot',{format:'png'});
    await fs.writeFile(`.data/smart-albums-${width}.png`,Buffer.from(shot.result.data,'base64'));
  });
  await writeReport('validation-map-browser.json',{fixture:'Local real map geometry with two mocked city summaries; browser timing excludes production SQL and thumbnail generation.',results});
} finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
