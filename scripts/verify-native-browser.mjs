import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';
const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS native browser '));
const root = path.join(work, '共享 中文 spaces'); await fs.mkdir(root);
await fs.writeFile(path.join(root, '000-recover-ui.txt'), 'recover through UI');
const excludedA = path.join(root, 'hidden-a'), excludedB = path.join(root, 'hidden-b');
await fs.mkdir(excludedA); await fs.mkdir(excludedB);
const photoBytes = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNQaDiAFTEMLQkAOsZYAYJCUNYAAAAASUVORK5CYII=', 'base64');
for(let i=0;i<205;i++) {
  const file=path.join(root,`photo-${String(i).padStart(3,'0')}.png`);
  await fs.writeFile(file,photoBytes);
  const date=new Date(Date.UTC(i<100?2026:i<200?2025:2024,5,15)-i*60000);
  await fs.utimes(file,date,date);
}
const listener = net.createServer(); await new Promise(r=>listener.listen(0,'127.0.0.1',r));
const port = listener.address().port; await new Promise(r=>listener.close(r));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe,['--headless','--test-mode','--data-dir',path.join(work,'data'),'--port',String(port)],{windowsHide:true,stdio:'ignore'});
const pause = ms=>new Promise(r=>setTimeout(r,ms));
try {
  for(let i=0;;i++){try{if((await fetch(origin+'/api/setup/status')).ok)break;}catch{}if(i===149)throw Error('Native startup timeout');await pause(100);}
  const report = await withBrowser(origin,1366,900,async call=>{
    await call('Page.enable');
    await call('Page.addScriptToEvaluateOnNewDocument',{source:`window.nativeErrors=[];addEventListener('error',e=>nativeErrors.push(e.message));addEventListener('unhandledrejection',e=>nativeErrors.push(String(e.reason)));const originalFetch=fetch;window.fetch=async(...a)=>{const r=await originalFetch(...a);if(r.status>=400)nativeErrors.push('HTTP '+r.status+' '+a[0]);return r;};`});
    await call('Page.navigate',{url:origin});
    const evaluate = async expression=>{const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(r.result.exceptionDetails)throw Error(JSON.stringify(r.result.exceptionDetails));return r.result.result.value;};
    const until = async expression=>{for(let i=0;i<150;i++){if(await evaluate(expression))return;await pause(100);}throw Error('DOM timeout: '+expression+' '+await evaluate('JSON.stringify({text:document.body.innerText,errors:window.nativeErrors,toasts:[...document.querySelectorAll(".toast")].map(t=>t.textContent)})'));};
    await until('!!document.querySelector("#setup-form")');
    await evaluate(`window.nativeErrors ||= []; addEventListener('error',e=>nativeErrors.push(e.message));addEventListener('unhandledrejection',e=>nativeErrors.push(String(e.reason)));`);
    const defaultAutostart=await evaluate('document.querySelector("#setup-form").elements.autostart.checked');
    if(!defaultAutostart)throw Error('Setup autostart is not checked by default');
    if(!await evaluate(`(()=>{const s=document.querySelector('#setup-form [role=switch]');return s?.getBoundingClientRect().width===42 && s.getBoundingClientRect().height===44 && getComputedStyle(s.closest('label')).display==='flex'})()`)) throw Error('Setup switch layout invalid');
    await evaluate(`(()=>{const f=document.querySelector('#setup-form');f.elements.username.value='owner';f.elements.password.value='BrowserTest12345!';f.elements.rootName.value='共享文件';f.elements.rootPath.value=${JSON.stringify(root)};f.elements.autostart.checked=false;f.requestSubmit();})()`);
    await until('!!document.querySelector("[data-view=settings]")');
    await evaluate('document.querySelector("[data-view=settings]").click()');
    await until('!!document.querySelector("[data-setting=native]")');
    const groups = await evaluate(`[...document.querySelectorAll('.settings-group')].map(group => ({label:group.getAttribute('aria-label'),sections:[...group.querySelectorAll('[data-setting]')].map(button=>button.dataset.setting)}))`);
    if(JSON.stringify(groups.map(group=>group.label)) !== JSON.stringify(['账号与偏好','文件与照片','网络访问','系统与数据'])) throw Error('Settings groups missing');
    const sections={appearance:'.appearance-preview',native:'#native-form',network:'#native-firewall',storage:'#add-root',family:'#add-user',locations:'#locations-form','photo-ai':'#ai-reindex',webdav:'#settings-content form',connectivity:'#frpc-form',about:'#settings-content h2'};
    const visited=[];
    for(const [section,selector] of Object.entries(sections)){
      await evaluate(`document.querySelector('[data-setting="${section}"]').click()`);
      await until(`!!document.querySelector(${JSON.stringify(selector)})`);
      await pause(150);
      if(await evaluate(`document.querySelector('[aria-current="page"][data-setting]')?.dataset.setting`) !== section) throw Error('Settings selection mismatch');
      const expectedSwitches = {native:1,network:1,'photo-ai':5,webdav:2,connectivity:1}[section] || 0;
      if(await evaluate(`document.querySelectorAll('#settings-content [role=switch]').length`) !== expectedSwitches) throw Error(section+' switch count mismatch');
      if(!await evaluate(`[...document.querySelectorAll('#settings-content [role=switch]')].every(s=>s.getAttribute('aria-label') && s.getBoundingClientRect().width===42 && s.getBoundingClientRect().height===44)`)) throw Error(section+' switch size or accessible name missing');
      if(section==='native' || section==='network'){
        const native = section==='native';
        if(await evaluate(`!!document.querySelector('#native-form [name="${native?'lan':'autostart'}"]')`)) throw Error('Unrelated native settings shown');
        await evaluate(`document.querySelector('#native-form').requestSubmit()`);
        await until(`!document.querySelector('#native-form button').disabled`);
        await until(`(async()=>{try{return (await fetch('/api/settings/native')).ok;}catch{return false;}})()`);
        const config = await evaluate(`(async()=>await (await fetch('/api/settings/native')).json())()`);
        if(config.autostart || !config.lan || config.port!==port) throw Error('Saving grouped native settings overwrote other fields');
      }
      if(section==='webdav'){
        for(const [enabled,readOnly] of [[true,false],[true,false],[true,true],[false,true],[true,false]]){
          await evaluate(`window.previousDavForm=document.querySelector('#webdav-form');previousDavForm.elements.enabled.checked=${enabled};previousDavForm.elements.readOnly.checked=${readOnly};previousDavForm.elements.port.value=${port};previousDavForm.requestSubmit()`);
          await until(`!!document.querySelector('#webdav-form') && document.querySelector('#webdav-form')!==window.previousDavForm`);
          if(!await evaluate(`document.querySelector('#webdav-form').elements.enabled.checked===${enabled} && document.querySelector('#webdav-form').elements.readOnly.checked===${readOnly}`)) throw Error('WebDAV save/reload failed');
        }
      }
      if(section==='storage'){
        if(await evaluate(`!!document.querySelector('#notes-location-form')`)) throw Error('Notes location remains in storage');
        await until('!!document.querySelector("#photo-exclusions-form")');
        if(!await evaluate('document.querySelector("[data-exclusion-list]").textContent.includes("thumbnail")')) throw Error('Default photo exclusion missing');
        await evaluate(`window.pickerFetch=window.fetch; window.fetch=(url,opts)=>String(url).startsWith('/api/host/folders?') ? Promise.resolve(new Response(JSON.stringify({path:${JSON.stringify(root)},parent:'',folders:[{name:'hidden-a',path:${JSON.stringify(excludedA)}},{name:'hidden-b',path:${JSON.stringify(excludedB)}}]}),{status:200,headers:{'Content-Type':'application/json'}})) : window.pickerFetch(url,opts); document.querySelector('[data-choose-exclusions]').click()`);
        await until('document.querySelectorAll(".folder-picker-option input").length === 2');
        await evaluate(`document.querySelectorAll('.folder-picker-option input').forEach(input=>input.click()); document.querySelector('.folder-picker-dialog [data-select]').click(); window.fetch=window.pickerFetch`);
        await until('document.querySelectorAll("[data-remove-path]").length === 2');
        await evaluate(`document.querySelector('#photo-exclusions-form').requestSubmit()`);
        await until('document.querySelector("[data-exclusion-status]").textContent.includes("已保存")');
        if(await evaluate(`(async()=> (await (await fetch('/api/settings/photo-exclusions')).json()).paths.length)()`) !== 2) throw Error('Photo exclusions not saved');
        if(await evaluate(`document.querySelector('[data-photo-folders]').textContent.includes('\\\\\\\\?\\\\')`)) throw Error('Windows path prefix shown');
      }
      if(section==='locations'){
        if(!await evaluate(`!!document.querySelector('#locations-form [name=notesDir]')`)) throw Error('Notes location missing from app data');
        if(await evaluate(`document.querySelector('#locations-form [data-folder-path]').textContent.startsWith('\\\\\\\\?\\\\')`)) throw Error('App data path prefix shown');
        const oldNotes = await evaluate(`document.querySelector('#locations-form [name=notesDir]').value`);
        const newNotes = path.join(work, 'relocated notes');
        await evaluate(`document.querySelector('#locations-form [name=notesDir]').value=${JSON.stringify(newNotes)};document.querySelector('#locations-form').requestSubmit()`);
        await until(`(async()=> (await (await fetch('/api/settings/locations')).json()).notesDir===${JSON.stringify(newNotes)})()`);
        await until(`!document.querySelector('#locations-form [type=submit]').disabled`);
        if(!(await fs.readFile(path.join(oldNotes,'.homenas-notes-key'))).equals(await fs.readFile(path.join(newNotes,'.homenas-notes-key')))) throw Error('Notes key changed during migration');
        await fs.access(path.join(oldNotes,'homenas-rust-notes.sqlite'));
        await fs.access(path.join(newNotes,'homenas-rust-notes.sqlite'));
      }
      if(section==='photo-ai' || section==='connectivity') await until(`document.querySelector('[data-state="${section==='photo-ai'?'ai':'frpc'}"]')?.textContent === '未安装'`);
      if(section==='connectivity'){
        if(!await evaluate(`!document.querySelector('.frpc-advanced').open && !document.querySelector('.frpc-deployment').open && document.querySelector('#frpc-configPath').matches(':disabled')`)) throw Error('FRP advanced settings not collapsed or inactive mode not disabled');
        if(!await evaluate(`['publicUrl','token','serverPort','localPort','proxyName','serverName','binaryPath','trustedCaFile'].every(key=>document.querySelector('label[for="frpc-'+key+'"]').textContent.includes('可留空') && document.querySelector('#frpc-'+key+'-hint').textContent.includes('留空'))`)) throw Error('FRP optional fields lack persistent blank-value guidance');
        if(!await evaluate(`document.querySelector('#frpc-trustedCaFile').closest('.frpc-advanced') && document.querySelector('#frpc-trustedCaFile-hint').textContent.includes('不验证服务器证书')`)) throw Error('FRP optional CA guidance missing');
        await evaluate(`window.frpcFetch=fetch;window.frpcRequests=[];window.fetch=(url,opts)=>String(url)==='/api/settings/frpc/verify'?(frpcRequests.push(JSON.parse(opts.body)),Promise.resolve(new Response('{"ok":true}',{headers:{'Content-Type':'application/json'}}))):frpcFetch(url,opts);document.querySelector('#frpc-verify').click()`);
        if(await evaluate('frpcRequests.length')!==0) throw Error('FRP incomplete configuration passed validation');
        await evaluate(`(()=>{const f=document.querySelector('#frpc-form');f.elements.serverAddr.value='nas.example.com';f.elements.remotePort.value='7417';for(const key of ['serverPort','localPort','proxyName','binaryPath','serverName','publicUrl','trustedCaFile'])f.elements[key].value='';f.elements.enabled.checked=true;f.elements.enabled.dispatchEvent(new Event('change'));document.querySelector('#frpc-verify').click();})()`);
        await until(`document.querySelector('#frpc-feedback').textContent.includes('配置格式正确')`);
        if(!await evaluate(`frpcRequests.length===1 && frpcRequests[0].enabled && frpcRequests[0].trustedCaFile==='' && !document.querySelector('#frpc-trustedCaFile').required && frpcRequests[0].serverPort===7000 && frpcRequests[0].localPort===${port} && frpcRequests[0].proxyName==='homenas' && frpcRequests[0].binaryPath==='' && frpcRequests[0].publicUrl===''`)) throw Error('FRP optional CA or blank defaults invalid');
        await evaluate(`window.frpcTests=[];window.fetch=(url,opts)=>String(url)==='/api/settings/frpc/test-connection'?(frpcTests.push(JSON.parse(opts.body)),Promise.resolve(new Response(JSON.stringify({ok:true,message:'服务器连接成功，TLS 握手及 token 认证通过。'}),{headers:{'Content-Type':'application/json'}}))):frpcFetch(url,opts);document.querySelector('#frpc-form').elements.remotePort.value='';document.querySelector('#frpc-test').click()`);
        await until(`frpcTests.length===1 && !document.querySelector('#frpc-test').disabled && document.querySelector('#frpc-feedback').textContent.includes('服务器连接成功')`);
        if(!await evaluate(`frpcTests[0].serverAddr==='nas.example.com' && frpcTests[0].remotePort===0 && frpcTests[0].serverPort===7000`)) throw Error('FRP connection test should accept server settings without a mapping port');
        await evaluate(`document.querySelector('#frpc-form').elements.remotePort.value='7417'`);
        // Saving while disabled must preserve incomplete drafts and real API defaults without starting FRP.
        await evaluate(`window.fetch=frpcFetch;const draft=document.querySelector('#frpc-form');draft.elements.enabled.checked=false;draft.elements.enabled.dispatchEvent(new Event('change'));draft.elements.serverAddr.value='';draft.requestSubmit()`);
        await until(`(async()=>{const c=await(await fetch('/api/settings/frpc')).json();return c.localPort===${port} && c.proxyName==='homenas' && c.remotePort===7417;})()`);
        await until(`!document.querySelector('#frpc-form [type=submit]').disabled`);
        await evaluate(`(()=>{const f=document.querySelector('#frpc-form');f.elements.enabled.checked=true;f.elements.enabled.dispatchEvent(new Event('change'));f.requestSubmit();})()`);
        if(!await evaluate(`document.querySelector('#frpc-serverAddr').validity.valueMissing`)) throw Error('FRP enabling did not require server address');
        await evaluate(`(()=>{const f=document.querySelector('#frpc-form');f.elements.enabled.checked=false;f.elements.enabled.dispatchEvent(new Event('change'));f.elements.mode.value='external';f.elements.mode.dispatchEvent(new Event('change'));document.querySelector('#frpc-verify').click();})()`);
        if(!await evaluate(`document.querySelector('#frpc-test').hidden && document.querySelector('#frpc-test-hint').hidden`)) throw Error('FRP connection test should be hidden for external config files');
        if(!await evaluate(`document.querySelector('#frpc-serverAddr').matches(':disabled') && !document.querySelector('#frpc-configPath').matches(':disabled') && document.querySelector('#frpc-configPath').validity.valid`)) throw Error('FRP external mode did not switch validation groups');
        // Verify requires a config path even for a disabled draft; required is restored afterward.
        await evaluate(`window.fetch=(url,opts)=>String(url)==='/api/settings/frpc/verify'?(frpcRequests.push(JSON.parse(opts.body)),Promise.resolve(new Response('{"ok":true}',{headers:{'Content-Type':'application/json'}}))):frpcFetch(url,opts);document.querySelector('#frpc-verify').click()`);
        if(await evaluate('frpcRequests.length')!==1) throw Error('FRP external verify accepted empty config path');
        await evaluate(`document.querySelector('#frpc-configPath').value='C:/HomeNAS/frpc.toml';document.querySelector('#frpc-verify').click()`);
        await until(`frpcRequests.length===2 && !document.querySelector('#frpc-verify').disabled`);
        if(!await evaluate(`frpcRequests[1].mode==='external' && frpcRequests[1].configPath==='C:/HomeNAS/frpc.toml' && !('serverAddr' in frpcRequests[1])`)) throw Error('FRP external payload includes inactive managed settings');
        await evaluate(`window.fetch=frpcFetch;const f=document.querySelector('#frpc-form');f.elements.mode.value='managed';f.elements.mode.dispatchEvent(new Event('change'));document.querySelector('#frpc-feedback').textContent='';document.activeElement?.blur()`);
      }
      if(section==='photo-ai'){
        await until(`!!document.querySelector('#ai-quality')`);
        await evaluate(`document.querySelector('[data-ai-setting=paused]').closest('label').querySelector('b').click()`);
        await until(`(async()=> (await (await fetch('/api/settings/photo-ai')).json()).paused===true && !document.querySelector('[data-ai-setting=paused]').disabled)()`);
        await evaluate(`document.querySelector('[data-ai-setting=paused]').focus()`);
        await call('Input.dispatchKeyEvent',{type:'keyDown',key:' ',code:'Space',windowsVirtualKeyCode:32});
        await call('Input.dispatchKeyEvent',{type:'keyUp',key:' ',code:'Space',windowsVirtualKeyCode:32});
        await until(`(async()=> (await (await fetch('/api/settings/photo-ai')).json()).paused===false && !document.querySelector('[data-ai-setting=paused]').disabled)()`);
        if(!await evaluate(`document.querySelector('[data-ai-setting=paused]').matches(':focus-visible')`)) throw Error('Switch keyboard focus missing');
        await evaluate(`window.switchFetch=window.fetch;window.fetch=(url,opts)=>String(url)==='/api/settings/photo-ai'&&opts?.method==='PUT'?new Promise(resolve=>window.failSwitchSave=()=>resolve(new Response(JSON.stringify({error:'switch save failure'}),{status:503,headers:{'Content-Type':'application/json'}}))):switchFetch(url,opts);document.querySelector('[data-ai-setting=paused]').click()`);
        if(!await evaluate(`document.querySelector('[data-ai-setting=paused]').disabled && document.querySelector('[data-ai-setting=paused]').checked`)) throw Error('Switch not disabled while saving');
        await evaluate(`failSwitchSave()`);
        await until(`!document.querySelector('[data-ai-setting=paused]').disabled && !document.querySelector('[data-ai-setting=paused]').checked`);
        await evaluate(`window.fetch=switchFetch`);
        if(await evaluate(`document.querySelector('#ai-quality').value`) !== 'accurate') throw Error('Photo AI should default to accurate');
        await evaluate(`document.querySelector('#ai-quality').value='fast';document.querySelector('#ai-quality').dispatchEvent(new Event('change'))`);
        await until(`(async()=> (await (await fetch('/api/settings/photo-ai')).json()).quality==='fast')()`);
        await until(`!document.querySelector('#ai-quality').disabled`);
        await evaluate(`document.querySelector('#ai-quality').value='accurate';document.querySelector('#ai-quality').dispatchEvent(new Event('change'))`);
        await until(`(async()=> (await (await fetch('/api/settings/photo-ai')).json()).quality==='accurate')()`);
        if(!await evaluate(`document.querySelector('.settings-note[role=status]').textContent.includes('照片 AI 未启用')`)) throw Error('Photo AI queue state missing');
        await evaluate(`window.componentFetch=window.fetch;window.componentRequests=[];window.componentStatus={state:'downloading',component:'ai',progress:42,aiInstalled:false,frpcInstalled:false};window.fetch=(url,opts)=>String(url)==='/api/settings/components'?(opts?.method==='POST'&&componentRequests.push(JSON.parse(opts.body)),Promise.resolve(new Response(JSON.stringify(componentStatus),{headers:{'Content-Type':'application/json'}}))):componentFetch(url,opts);document.querySelector('[data-install=ai]').click()`);
        await until(`document.querySelector('.native-progress').textContent.includes('42%') && document.querySelector('[data-install=ai]').disabled`);
        if(!await evaluate(`componentRequests.length===1 && componentRequests[0].component==='ai'`)) throw Error('Component download payload incorrect');
        await evaluate(`componentStatus={state:'failed',component:'ai',error:'test download failure',aiInstalled:false,frpcInstalled:false}`);
        await until(`document.querySelector('.native-progress').textContent.includes('test download failure') && !document.querySelector('[data-install=ai]').disabled`);
        await evaluate(`window.fetch=componentFetch`);
        await until(`!document.querySelector('.native-progress').textContent.includes('test download failure')`);
      }
      await evaluate(`document.querySelectorAll('.toast').forEach(toast=>toast.remove())`);
      const shot=await call('Page.captureScreenshot',{format:'png'}); await fs.writeFile(path.join(work,section+'-settings.png'),Buffer.from(shot.result.data,'base64'));
      await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
      await pause(100);
      if(await evaluate('document.documentElement.scrollWidth > window.innerWidth')) throw Error(section+' settings overflow on mobile');
      if(!await evaluate(`[...document.querySelectorAll('#settings-content [role=switch]')].every(s=>{const r=s.getBoundingClientRect();return r.width===42 && r.height===44 && r.left>=0 && r.right<=innerWidth})`)) throw Error(section+' switch overflow on mobile');
      const mobile=await call('Page.captureScreenshot',{format:'png'}); await fs.writeFile(path.join(work,section+'-settings-mobile.png'),Buffer.from(mobile.result.data,'base64'));
      await call('Emulation.setDeviceMetricsOverride',{width:1366,height:900,deviceScaleFactor:1,mobile:false});
      visited.push(section);
    }
    await evaluate(`(async()=>{const roots=(await (await fetch('/api/roots')).json()).roots;const r=await fetch('/api/settings/photo-locations',{method:'PUT',headers:{'Content-Type':'application/json'},body:JSON.stringify({rootIds:[roots[0].id]})});if(!r.ok)throw Error('Photo source setup failed');})()`);
    await until(`(async()=> (await (await fetch('/api/photos?limit=1')).json()).total === 205)()`);
    await evaluate(`(async()=>{
      const query='limit=96&favorite=0&timeZone=Asia%2FShanghai';
      const seen=new Set();let cursor='',pages=0;
      do {const r=await fetch('/api/photos?'+query+(pages===0?'&timeline=1':'')+'&cursor='+encodeURIComponent(cursor));if(!r.ok)throw Error(await r.text());const data=await r.json();for(const p of data.items){const id=p.rootId+':'+p.path;if(seen.has(id))throw Error('Duplicate paginated photo');seen.add(id);}cursor=data.nextCursor;pages++;if(pages>3)throw Error('Pagination did not finish');}while(cursor);
      if(seen.size!==205||pages!==3)throw Error('Incomplete pagination');
    })()`);
    await call('Page.navigate',{url:origin});
    await until('!!document.querySelector("[data-view=photos]")');
    for(const view of ['files','photos','notes']){
      await evaluate(`document.querySelector('[data-view="${view}"]').click()`); await pause(700);
      if(view==='files'){
        await until(`!!document.querySelector('[data-file-path="000-recover-ui.txt"]')`);
        await evaluate(`document.querySelector('[data-file-path="000-recover-ui.txt"] [data-action=share]').click()`);
        await until(`document.querySelector('dialog[open] h2')?.textContent==='创建分享'`);
        await evaluate(`document.querySelector('dialog[open] button[value=ok]').click()`);
        await until(`!!document.querySelector('dialog[open] #share-url')`);
        const shared=await evaluate(`document.querySelector('#share-url').value`);
        if(await (await fetch(shared)).text()!=='recover through UI')throw Error('UI share payload mismatch');
        await evaluate(`document.querySelector('dialog[open]').close()`);
        await evaluate(`document.querySelector('#manage-shares').click()`);
        await until(`!!document.querySelector('dialog[open] .menu-choice')`);
        await evaluate(`document.querySelector('dialog[open] .menu-choice').click()`);
        await until(`document.querySelector('dialog[open] h2')?.textContent==='撤销分享'`);
        await evaluate(`document.querySelector('dialog[open] button[value=ok]').click()`);
        await until(`(async()=>!(await (await fetch('/api/shares')).json()).items.length)()`);
        if((await fetch(shared)).status!==404)throw Error('UI share revocation failed');
        await evaluate(`document.querySelector('[data-file-path="000-recover-ui.txt"] [data-action=delete]').click()`);
        await until(`document.querySelector('dialog[open] h2')?.textContent==='删除项目'`);
        await evaluate(`document.querySelector('dialog[open] button[value=ok]').click()`);
        await until(`!document.querySelector('[data-file-path="000-recover-ui.txt"]')`);
        await evaluate(`document.querySelector('#open-recycle').click()`);
        await until(`!!document.querySelector('dialog[open] .menu-choice')`);
        await evaluate(`document.querySelector('dialog[open] .menu-choice').click()`);
        await until(`document.querySelector('dialog[open] h2')?.textContent==='恢复项目'`);
        await evaluate(`document.querySelector('dialog[open] button[value=ok]').click()`);
        await until(`!!document.querySelector('[data-file-path="000-recover-ui.txt"]')`);
        if(await fs.readFile(path.join(root,'000-recover-ui.txt'),'utf8')!=='recover through UI')throw Error('UI restore payload mismatch');
      }
      if(view==='photos'){
        await until('!!document.querySelector("#timeline-load")');
        await until('document.querySelectorAll(".photo-tile img").length>0&&[...document.querySelectorAll(".photo-tile img")].every(img=>img.complete&&img.naturalWidth)');
        await evaluate(`window.repeatImages=[...document.querySelectorAll('.photo-tile img')];performance.clearResourceTimings();document.querySelector('[data-view=overview]').click();document.querySelector('[data-view=photos]').click()`);
        await until('document.querySelectorAll(".photo-tile img").length>0');await pause(200);
        if(!await evaluate('repeatImages.every(img=>img.isConnected&&img.naturalWidth)&&!performance.getEntriesByType("resource").some(r=>r.initiatorType==="img")'))throw Error('Native repeat navigation reloaded thumbnails');
        await evaluate('document.querySelector(".photo-tile").click()');
        await until(`document.querySelector('.photo-viewer img:not([hidden])')?.src.includes('/preview?')`);
        await evaluate('window.repeatPreview=document.querySelector(".photo-viewer img:not([hidden])");document.querySelector("#close-photo").click()');await pause(50);
        if(!await evaluate('document.querySelector(".photo-tile").click();document.querySelector(".photo-viewer img:not([hidden])")===repeatPreview'))throw Error('Native repeat photo open discarded preview');
        await evaluate('document.querySelector("#close-photo").click()');await pause(50);
        if(!await evaluate(`['2026','2025','2024'].every(y=>document.querySelector('[data-year="'+y+'"]'))`))throw Error('Native fixture year navigation missing');
        await evaluate(`performance.clearResourceTimings();document.querySelector('[data-year="2024"]').click()`);
        await until(`!![...document.querySelectorAll('.photo-day-heading time')].find(n=>n.dateTime.startsWith('2024-')&&n.getBoundingClientRect().bottom>0&&n.getBoundingClientRect().top<innerHeight)`);
        if(!await evaluate(`(()=>{const heading=[...document.querySelectorAll('.photo-day-heading')].find(n=>n.querySelector('time')?.dateTime.startsWith('2024-'));const topbar=document.querySelector('.topbar');return heading && topbar && heading.getBoundingClientRect().top>=topbar.getBoundingClientRect().bottom+5})()`))throw Error('Year jump left date heading behind the sticky topbar');
        if(!await evaluate(`['2026','2025','2024'].every(y=>document.querySelector('[data-year="'+y+'"]')) && document.querySelector('.timeline-title').textContent.includes('205')`))throw Error('Year jump filtered native timeline');
        if(!await evaluate(`performance.getEntriesByType('resource').some(r=>{const u=new URL(r.name);return u.pathname==='/api/photos'&&u.searchParams.get('page')==='2'&&!u.searchParams.has('from')&&!u.searchParams.has('before')})`))throw Error('Native year jump did not seek without date filters');
        await evaluate(`document.querySelector('[data-year="2025"]').click()`);
        await until(`!![...document.querySelectorAll('.photo-day-heading time')].find(n=>n.dateTime.startsWith('2025-')&&n.getBoundingClientRect().bottom>0&&n.getBoundingClientRect().top<innerHeight)`);
        await evaluate(`document.querySelector('[data-year=""]').click()`);
        await until(`scrollY===0 && !!document.querySelector('[data-photo-id="1:photo-000.png"]')`);
        for(let i=0;i<12;i++){
          await evaluate('window.scrollTo(0,document.documentElement.scrollHeight)');await pause(250);
          if(await evaluate('document.querySelector("#timeline-load").textContent.includes("已浏览全部照片")')) break;
        }
        await until('document.querySelector("#timeline-load").textContent.includes("已浏览全部照片")');
      }
    }
    const errors=await evaluate('window.nativeErrors'); if(errors.length)throw Error(JSON.stringify(errors));
    return {passed:true,exe,defaultAutostart,groups,settings:visited,settingsChecks:['Grouped navigation and current selection','Independent startup and network saves','Notes data migration with retained originals and identical key','Contextual AI and FRP component status, download progress and retry','FRP collapsed advanced settings, optional hints, blank defaults, disabled draft saves and managed/external validation','All settings at desktop and 390px mobile widths'],views:['files','photos','notes'],fileChecks:['Create share and retrieve exact content','List and revoke share through dialogs','Delete and restore exact content through recycle dialogs'],photoPagination:{photos:205,pages:3,scroll:true,repeatNavigationWithoutImageRequests:true,repeatPreviewSynchronous:true,yearJumpWithoutFiltering:true,allYearNavigationPreserved:true},errors};
  });
  await fs.writeFile(path.join(work,'report.json'),JSON.stringify(report,null,2));console.log(JSON.stringify({...report,work},null,2));
} finally { child.kill(); console.log('Browser artifacts:',work); }

