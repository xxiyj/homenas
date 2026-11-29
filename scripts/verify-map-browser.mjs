import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import assert from 'node:assert/strict';
import { withBrowser } from './headless-browser.mjs';
import { pause, writeReport } from './browser-test-utils.mjs';

async function probe() {
  try {
    const { renderChinaPhotoMap, zoomCenterAt, mapCoordinates } = await import('/components/china-photo-map.js');
    const { buildPhotos } = await import('/pages/photos.js');
    const esc = value => String(value).replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
    const check = (ok, message) => { if (!ok) throw Error(message); };
    const view = document.querySelector('main');
    let mapRequests = 0, opened, openedPhoto;
    const stress = new URL(location.href).searchParams.has('stress');
    const api = async url => {
      if (url.includes('/api/photos/map')) mapRequests++;
      if (stress && url.includes('/api/photos/map')) url += '&fixtureSize=20000';
      return (await fetch(url)).json();
    };
    const options = {api, esc, icon:() => '', onOpen:city => {opened=city.code;}, onOpenPhoto:photo => {openedPhoto=photo.path;}};
    let start = performance.now();
    await renderChinaPhotoMap(view, options);
    const firstMs = performance.now()-start;
    document.body.dataset.mapLoadMs = String(firstMs);
    if (stress) check(view.querySelector('.collection-toolbar strong').textContent.startsWith('20,000'), 'Stress fixture did not return 20,000 photos');
    check(view.querySelectorAll('.world-photo-marker').length >= 1, 'World photo markers missing');
    const map = view.querySelector('.world-photo-map');
    check(view.textContent.includes('最多 z19'), 'Street-level maximum zoom missing');
    check(view.textContent.includes('方形为单张照片，圆形为附近多张照片'), 'Photo marker legend missing');
    check([...view.querySelectorAll('.world-map-tiles img')].every(tile => tile.src.startsWith('https://webrd0') && tile.src.includes('.is.autonavi.com/appmaptile?') && tile.src.includes('style=8')), 'Domestic basemap tiles are missing');
    check(view.querySelector('.map-zoom-level').textContent.startsWith('z5.0'), 'Map should start at zoom level 5');
    const firstPhotoImage=view.querySelector('.world-photo-marker img').getBoundingClientRect();
    check(Math.abs(firstPhotoImage.width-firstPhotoImage.height)<.1,'Photo thumbnail should stay square before its crop');
    const centered=zoomCenterAt({x:100,y:200},2,80,-40);
    check(centered.x+80===360&&centered.y-40===320,'Zoom anchor does not stay under the mouse');
    const beijing=mapCoordinates(116.3974,39.9088);
    check(beijing.longitude>116.3974&&beijing.latitude>39.9088,'China GPS coordinates were not aligned to the domestic map datum');
    if (stress) {
      check(view.querySelector('.world-photo-marker.is-cluster')?.querySelector('span'), 'Cluster marker count is missing');
      check(view.querySelector('.world-photo-marker:not(.is-cluster)'), 'Single-photo marker shape is missing');
      check(getComputedStyle(view.querySelector('.world-photo-marker.is-cluster')).borderRadius === '50%', 'Photo clusters should use circular markers');
      check(getComputedStyle(view.querySelector('.world-photo-marker:not(.is-cluster)')).borderRadius !== '50%', 'Single photos should use square markers');
      const malformed=[...view.querySelectorAll('.world-photo-marker')].some(marker=>{
        const box=marker.getBoundingClientRect(),image=marker.querySelector('img')?.getBoundingClientRect();
        return Math.abs(box.width-box.height)>.1||(image&&Math.abs(image.width-image.height)>.1);
      });
      check(!malformed,'Photo marker or thumbnail has an elliptical aspect ratio');
      const markerBoxes=[...view.querySelectorAll('.world-photo-marker')].map(marker=>marker.getBoundingClientRect());
      for(let i=0;i<markerBoxes.length;i++) for(let j=i+1;j<markerBoxes.length;j++) {
        const a=markerBoxes[i],b=markerBoxes[j];
        check(!(a.left<b.right&&a.right>b.left&&a.top<b.bottom&&a.bottom>b.top),'Photo markers overlap on the dense map');
      }
      document.body.dataset.mapReady = 'true';
      await new Promise(resolve => { window.continueProbe = resolve; });
      document.body.dataset.result = JSON.stringify({ok:true,width:innerWidth,firstMs,stress:true});
      return;
    }
    const originalZoom = view.querySelector('.map-zoom-level').textContent;
    view.querySelector('[data-map-zoom="1"]').click();
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    check(view.querySelector('.map-zoom-level').textContent !== originalZoom, 'Zoom control did not change level');
    view.querySelector('[data-map-reset]').click();
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    check(view.querySelector('.map-zoom-level').textContent === originalZoom, 'World reset failed');
    const mapRect=map.getBoundingClientRect(), mouseX=mapRect.left+mapRect.width*.38, mouseY=mapRect.top+mapRect.height*.62;
    const centerBefore={x:Number(map.dataset.centerX),y:Number(map.dataset.centerY)}, zoomBefore=Number(map.dataset.zoom);
    map.dispatchEvent(new WheelEvent('wheel',{deltaY:-120,clientX:mouseX,clientY:mouseY,bubbles:true,cancelable:true}));
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    check(view.querySelector('.map-zoom-level').textContent !== originalZoom, 'Mouse wheel zoom did not change level');
    const zoomAfter=Number(map.dataset.zoom), centerExpected=zoomCenterAt(centerBefore,2**(zoomAfter-zoomBefore),mouseX-mapRect.left-mapRect.width/2,mouseY-mapRect.top-mapRect.height/2);
    check(Math.abs(Number(map.dataset.centerX)-centerExpected.x)<.5&&Math.abs(Number(map.dataset.centerY)-centerExpected.y)<.5,'Zoom did not stay anchored under the mouse');
    view.querySelector('[data-map-reset]').click();
    view.querySelector('.city-list-items [data-photo-key]').click();
    check(openedPhoto === 'trip.jpg', `International photo marker/list item did not open: ${openedPhoto}; rows=${view.querySelectorAll('[data-photo-key]').length}`);
    const search = view.querySelector('.city-list-heading input'); search.value = '北京'; search.dispatchEvent(new Event('input'));
    check(view.querySelectorAll('.city-album-row').length === 1, 'Place search failed');
    view.querySelector('.city-album-row').click();
    check(opened === '110000', 'Chinese city did not open');
    start = performance.now(); await renderChinaPhotoMap(view, options);
    const repeatMs = performance.now()-start;
    check(mapRequests === 2, 'Photo locations were not refreshed');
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
    document.body.dataset.result = JSON.stringify({ok:true,width:innerWidth,firstMs,repeatMs,mapRequests,stress});
  } catch (error) { document.body.dataset.result = JSON.stringify({ok:false,error:error.stack}); }
}

const server = http.createServer(async (req,res) => {
  try {
    const url = new URL(req.url,'http://localhost');
    const json = value => { res.setHeader('Content-Type','application/json');res.end(JSON.stringify(value)); };
    if (url.pathname === '/') { res.setHeader('Content-Type','text/html');return res.end(`<html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><link rel="stylesheet" href="/styles.css"><main style="padding:16px;max-width:1400px;margin:auto"></main><script type="module">(${probe.toString()})()</script></html>`); }
    if (url.pathname === '/api/photos/map') {
      const fixtureSize=Number(url.searchParams.get('fixtureSize'))||0;
      const points=fixtureSize ? Array.from({length:fixtureSize},(_,i)=>({rootId:1,path:`fixture-${i}.jpg`,name:`fixture-${i}.jpg`,size:100,mtime:1,takenAt:'2026-01-01',timeSource:'mtime',latitude:((i*41.23)%150)-75,longitude:((i*137.508)%360)-180,cityCode:null,thumbnail:`/photo-${i}.jpg`})) : [
        {rootId:1,path:'beijing.jpg',name:'beijing.jpg',size:100,mtime:1,takenAt:'2026-01-01',timeSource:'mtime',latitude:39.9,longitude:116.4,cityCode:'110000',thumbnail:'/photo-beijing.jpg'},
        {rootId:1,path:'shanghai.jpg',name:'shanghai.jpg',size:100,mtime:1,takenAt:'2026-01-01',timeSource:'mtime',latitude:31.23,longitude:121.47,cityCode:'310000',thumbnail:'/photo-shanghai.jpg'},
        {rootId:1,path:'trip.jpg',name:'trip.jpg',size:100,mtime:1,takenAt:'2026-01-01',timeSource:'mtime',latitude:40.71,longitude:-74.0,cityCode:null,thumbnail:'/photo-trip.jpg'}
      ];
      return json({cities:[
      {code:'110000',name:'北京市',province:'北京市',longitude:116.4,latitude:39.9,photoCount:123,cover:{thumbnail:'/photo-beijing.jpg'}},
      {code:'310000',name:'上海市',province:'上海市',longitude:121.47,latitude:31.23,photoCount:456,cover:{thumbnail:'/photo-shanghai.jpg'}}
      ],points,locatedCount:points.length,unlocatedCount:1,total:points.length+1});
    }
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
        await call('Runtime.evaluate',{expression:'document.querySelector(".china-map-controls button").click()'});
        const rectResult=await call('Runtime.evaluate',{expression:'document.querySelector(".world-photo-map").getBoundingClientRect().toJSON()',returnByValue:true});
        const rect=rectResult.result.result.value, before=await call('Runtime.evaluate',{expression:'document.querySelector(".world-map-tiles img").style.left',returnByValue:true});
        await call('Input.dispatchMouseEvent',{type:'mousePressed',x:rect.x+rect.width*.8,y:rect.y+rect.height*.8,button:'left',buttons:1});
        await call('Input.dispatchMouseEvent',{type:'mouseMoved',x:rect.x+rect.width*.7,y:rect.y+rect.height*.7,button:'left',buttons:1});
        await call('Input.dispatchMouseEvent',{type:'mouseReleased',x:rect.x+rect.width*.7,y:rect.y+rect.height*.7,button:'left',buttons:0});
        await pause(100);
        const after=await call('Runtime.evaluate',{expression:'document.querySelector(".world-map-tiles img").style.left',returnByValue:true});
        assert.notEqual(after.result.result.value,before.result.result.value,'Dragging did not move the world basemap');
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
  await withBrowser(`http://127.0.0.1:${server.address().port}/?stress=1`,1366,900,async call => {
    let result;
    for(let i=0;i<600;i++) {
      const state=(await call('Runtime.evaluate',{expression:'({...document.body?.dataset})',returnByValue:true})).result.result.value;
      if(state.mapReady) {
        const timing=await call('Runtime.evaluate',{expression:'({load:Number(document.body.dataset.mapLoadMs),rect:document.querySelector(".world-photo-map").getBoundingClientRect().toJSON()})',returnByValue:true});
        const {load,rect}=timing.result.result.value;
        const listIdentity=await call('Runtime.evaluate',{expression:'window.beforeMapDrag=document.querySelector(".city-list-items").firstElementChild;true',returnByValue:true});
        await call('Input.dispatchMouseEvent',{type:'mousePressed',x:rect.x+rect.width*.8,y:rect.y+rect.height*.8,button:'left',buttons:1});
        await call('Input.dispatchMouseEvent',{type:'mouseMoved',x:rect.x+rect.width*.7,y:rect.y+rect.height*.7,button:'left',buttons:1});
        await call('Input.dispatchMouseEvent',{type:'mouseReleased',x:rect.x+rect.width*.7,y:rect.y+rect.height*.7,button:'left',buttons:0});
        await pause(100);
        const stable=await call('Runtime.evaluate',{expression:'window.beforeMapDrag===document.querySelector(".city-list-items").firstElementChild',returnByValue:true});
        assert.equal(stable.result.result.value,true,'Dragging rebuilt the location list');
        await call('Runtime.evaluate',{expression:'window.continueProbe()'});
        for(let j=0;j<100;j++) {
          const done=(await call('Runtime.evaluate',{expression:'document.body.dataset.result||""',returnByValue:true})).result.result.value;
          if(done){result=JSON.parse(done);break;} await pause(50);
        }
        result ||= {ok:false,error:'Stress map probe did not finish'}; result.loadMs=load; result.fixtureSize=20000; break;
      }
      if(state.result){result=JSON.parse(state.result);break;}
      await pause(100);
    }
    assert.ok(result,'Stress map browser verification timeout'); assert.ok(result.ok,result.error);
    results.push(result); console.log({stress:true,fixtureSize:result.fixtureSize,loadMs:result.loadMs});
  });
  await writeReport('validation-map-browser.json',{fixture:'AMap domestic basemap; checks default zoom 5, mouse-anchored zoom, non-overlapping photo markers and 20,000-photo loading.',results});
} finally {server.closeAllConnections();await new Promise(resolve=>server.close(resolve));}
