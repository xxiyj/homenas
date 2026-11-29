export async function photoBrowserProbe() {
  const pause=ms=>new Promise(r=>setTimeout(r,ms));
  const check=(ok,message)=>{if(!ok)throw Error(message);};
  const errors=[]; window.addEventListener('error',e=>errors.push(e.message)); window.addEventListener('unhandledrejection',e=>errors.push(e.reason?.message||String(e.reason)));
  const until=async predicate=>{for(let i=0;i<500;i++){if(predicate())return;await pause(20);}throw Error('Browser condition timeout');};
  try {
    await until(()=>document.querySelector('[data-view="photos"]'));
    document.querySelector('[data-view="photos"]').click();
    await until(()=>document.querySelector('.photo-tile'));
    const seen=new Set();let maxTiles=0,maxNodes=0,steps=0,lastScroll=-1,stuck=0;
    for(;steps<4000;steps++) {
      document.querySelectorAll('.photo-tile').forEach(tile=>seen.add(tile.dataset.photoId));
      maxTiles=Math.max(maxTiles,document.querySelectorAll('.photo-tile').length);maxNodes=Math.max(maxNodes,document.querySelectorAll('*').length);
      check(maxTiles<600,'Photo DOM grew without bounds');
      if(seen.size===10_000&&document.querySelector('#timeline-load')?.textContent.includes('已浏览全部'))break;
      window.scrollBy(0,innerHeight*1.7);
      await new Promise(requestAnimationFrame);
      if(scrollY===lastScroll){stuck++;await pause(10);}else stuck=0;
      if(stuck>500)throw Error('Scrolling stalled at '+seen.size);
      lastScroll=scrollY;
      if(steps%100===0)document.body.dataset.progress=JSON.stringify({steps,seen:seen.size,maxTiles});
    }
    check(seen.size===10_000,'Did not render all 10,000 photos: '+seen.size);
    for(const theme of ['light','dark'])for(const fontSize of ['small','medium','large','extra-large']){
      window.HomeNASAppearance.update({theme,fontSize});await pause(30);
      check(document.documentElement.scrollWidth<=innerWidth+1,'Horizontal overflow: '+theme+'/'+fontSize);
      check(document.querySelectorAll('.photo-tile').length<600,'Unbounded themed DOM');
    }
    document.querySelector('.photo-tile').click();
    await until(()=>document.querySelector('#photo-actual-size')&&!document.querySelector('#photo-actual-size').disabled);
    document.querySelector('#photo-actual-size').click();check(document.querySelector('.photo-viewer').classList.contains('actual-size'),'Original-size toggle failed');
    document.querySelector('#toggle-favorite').click();await until(()=>document.querySelector('#toggle-favorite')?.classList.contains('favorite-active'));
    check(document.querySelector('#dialog').open,'Favorite closed original viewer');
    document.querySelector('#close-photo').click();
    window.scrollTo(0,0);document.querySelector('#photo-larger').click();await pause(40);document.querySelector('#photo-smaller').click();
    // Old filtered response intentionally resolves after the new filter.
    document.querySelector('#favorite-photos').click();await pause(30);document.querySelector('[data-view="files"]').click();await pause(30);document.querySelector('[data-view="photos"]').click();
    await until(()=>document.querySelector('#all-photos'));document.querySelector('#all-photos').click();
    await until(()=>document.querySelector('.photo-tile'));await pause(350);
    check(document.querySelector('#all-photos')?.classList.contains('selected'),'Stale photo response overwrote latest page');
    document.querySelector('[data-year="2025"]').click();await until(()=>document.querySelector('[data-year="2025"].active'));
    const album=document.querySelector('#album-select');album.value='1';album.dispatchEvent(new Event('change'));await until(()=>document.querySelector('#album-select')?.value==='1'&&document.querySelector('.photo-tile'));
    document.querySelector('[data-view="files"]').click();await until(()=>document.querySelector('#files-next'));
    check(document.querySelectorAll('#file-rows tr').length===200,'File page size incorrect');document.querySelector('#files-next').click();await until(()=>document.querySelector('#file-rows tr')?.dataset.filePath==='file-200.txt');
    document.querySelector('[data-view="settings"]').click();await until(()=>document.querySelector('[data-setting="appearance"]'));
    await pause(350);check(!!document.querySelector('.settings-layout'),'Old directory response overwrote settings');
    document.querySelector('[data-view="photos"]').click();await until(()=>document.querySelector('.photo-tile'));
    check(errors.length===0,errors.join('; '));
    document.body.dataset.result=JSON.stringify({ok:true,width:innerWidth,height:innerHeight,seen:seen.size,steps,maxTiles,maxNodes,themeFonts:8,original:true,favorite:true,yearAlbum:true,filePagination:true,rapidSwitch:true,errors});
  } catch(error){document.body.dataset.result=JSON.stringify({ok:false,error:error.message,errors,progress:document.body.dataset.progress,body:document.querySelector('#page-content')?.textContent.slice(0,500)});}
}
