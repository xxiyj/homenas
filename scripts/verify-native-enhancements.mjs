import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn, execFileSync } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS enhancements '));
const root = path.join(work, '共享 中文'), backup = path.join(work, '独立备份'), restore = path.join(work, '恢复');
for (const dir of [root, backup, restore, path.join(root, '相册')]) await fs.mkdir(dir, { recursive: true });
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGNQaDiAFTEMLQkAOsZYAYJCUNYAAAAASUVORK5CYII=';
await fs.writeFile(path.join(root, '原文件.txt'), 'original-preserved');
await fs.writeFile(path.join(root, '相册', '照片.png'), Buffer.from(png, 'base64'));
const socket = net.createServer();
await new Promise(r => socket.listen(0, '127.0.0.1', r));
const port = socket.address().port;
await new Promise(r => socket.close(r));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'profile'), '--port', String(port)], { windowsHide: true, stdio: 'ignore' });
const pause = ms => new Promise(r => setTimeout(r, ms));
const check = (value, message) => { if (!value) throw Error(message); };
const report = { passed: false, exeSha256: crypto.createHash('sha256').update(await fs.readFile(exe)).digest('hex'), checks: [], work };
const passed = name => { report.checks.push(name); console.log('PASS', name); };
try {
  for (let i=0; ;i++) { try { if ((await fetch(origin+'/api/setup/status',{signal:AbortSignal.timeout(2000)})).ok) break; } catch {} if(i>149)throw Error('Startup timeout');await pause(100); }
  await withBrowser(origin, 1366, 900, async rawCall => {
    const call = async (method, params) => {
      let timer;
      try { return await Promise.race([rawCall(method, params), new Promise((_,reject) => { timer=setTimeout(()=>reject(Error('Browser command timed out: '+method)),90000); })]); }
      finally { clearTimeout(timer); }
    };
    const evaluate = async expression => { const r=await call('Runtime.evaluate',{expression,awaitPromise:true,returnByValue:true});if(r.result.exceptionDetails)throw Error(JSON.stringify(r.result.exceptionDetails));return r.result.result.value; };
    const until = async (expression, seconds=20) => { for(let i=0;i<seconds*10;i++){if(await evaluate(expression))return;await pause(100);}throw Error('Timeout: '+expression+'\n'+await evaluate('document.body.innerText')); };
    const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const req = (url, method='GET', body) => evaluate(`req(${JSON.stringify(url)},${JSON.stringify(method)},${JSON.stringify(body)})`);
    const helpers = `window.errors=[];addEventListener('error',e=>errors.push(e.message));addEventListener('unhandledrejection',e=>errors.push(String(e.reason)));window.req=async(url,method='GET',body)=>{const r=await fetch(url,{method,headers:{'Content-Type':'application/json'},body:body===undefined?undefined:JSON.stringify(body)});const d=await r.json();if(!r.ok)throw Error(JSON.stringify(d));return d;};`;
    const view = async name => { await click(`[data-view=${name}]`); await pause(250); };
    const shot = async name => { const r=await call('Page.captureScreenshot',{format:'png'});await fs.writeFile(path.join(work,name+'.png'),Buffer.from(r.result.data,'base64')); };
    const menu = async label => { await until(`!![...document.querySelectorAll('dialog[open] .menu-choice')].find(x=>x.textContent.includes(${JSON.stringify(label)}))`);await evaluate(`[...document.querySelectorAll('dialog[open] .menu-choice')].find(x=>x.textContent.includes(${JSON.stringify(label)})).click()`); };
    const job = async id => { await until(`(async()=>{const j=(await req('/api/activity')).jobs.find(j=>j.id===${JSON.stringify(id)});if(j?.status==='failed')throw Error(JSON.stringify(j.detail));return j?.status==='complete';})()`,60);return (await req('/api/activity')).jobs.find(j=>j.id===id); };
    await until('!!document.querySelector("#setup-form")');await evaluate(helpers);
    await req('/api/setup','POST',{username:'owner',password:'Enhancement12345!',rootPath:root,autostart:false});
    await req('/api/settings/photo-locations','PUT',{rootIds:[1]});
    await call('Page.reload');await until('!!document.querySelector("[data-view=files]")');await evaluate(helpers);
    await until(`(async()=>{const d=await req('/api/photos?limit=5');return d.items.length===1;})()`);

    // Real persistent partial upload, browser refresh, wrong-prefix rejection and UI reselection.
    const modified=Date.UTC(2026,9,15,12), content='resume-prefix-and-tail';
    const upload=await req('/api/uploads','POST',{rootId:1,path:'续传.txt',size:content.length,modified});
    check(await evaluate(`(async()=>{const r=await fetch('/api/uploads/${upload.id}?offset=0',{method:'PUT',body:'resume-prefix'});return r.ok;})()`),'Partial raw upload');
    check(await evaluate(`(async()=>{const r=await fetch('/api/uploads/${upload.id}?offset=0&verify=true',{method:'PUT',body:'wrong'});return r.status===409;})()`),'Wrong prefix rejected');
    await call('Page.reload');await until('!!document.querySelector("[data-view=transfers]")');await evaluate(helpers);await view('transfers');
    await until('!!document.querySelector("[data-reselect]")');
    await evaluate(`(()=>{const input=document.querySelector('[data-reselect]'),d=new DataTransfer();d.items.add(new File([${JSON.stringify(content)}],'续传.txt',{lastModified:${modified}}));input.files=d.files;input.dispatchEvent(new Event('change'));})()`);
    await until('document.querySelector(".transfer-list").textContent.includes("已完成")');
    check(await fs.readFile(path.join(root,'续传.txt'),'utf8')===content,'Resumed file bytes');
    check((await req(`/api/uploads/${upload.id}/commit`,'POST',{})).ok,'Commit retry receipt');
    passed('persistent chunk upload, refresh/reselection, wrong-prefix rejection, bytes and commit receipt');

    await view('files');await until('!!document.querySelector("#upload-directory")');
    await evaluate(`(()=>{const d=new DataTransfer(),f=new File(['folder-content'],'子文件.txt');Object.defineProperty(f,'webkitRelativePath',{value:'旅行/子目录/子文件.txt'});d.items.add(f);const i=document.querySelector('#upload-directory');i.files=d.files;i.dispatchEvent(new Event('change'));})()`);
    await until(`(async()=>{const r=await fetch('/api/files/1/download?path='+encodeURIComponent('旅行/子目录/子文件.txt'));return r.ok&&(await r.text())==='folder-content';})()`);
    await evaluate(`(()=>{const d=new DataTransfer();d.items.add(new File(['keep-both'],'原文件.txt'));const i=document.querySelector('#upload-input');i.files=d.files;i.dispatchEvent(new Event('change'));})()`);
    await until(`!!document.querySelector('[data-file-path="原文件 (2).txt"]')`);
    check(await fs.readFile(path.join(root,'原文件.txt'),'utf8')==='original-preserved','Existing file preserved');
    passed('folder upload hierarchy and same-name preservation');

    await click('[data-file-path="相册"] [data-action=more]');await menu('收藏文件夹');
    await until(`(async()=>{return (await req('/api/bookmarks')).items.length===1;})()`);
    await view('overview');await until('!!document.querySelector("[data-bookmark]")');
    await click('[data-bookmark]');await until(`!!document.querySelector('[data-file-path="相册/照片.png"]')`);
    await view('overview');await until('!!document.querySelector("[data-remove-bookmark]")');await click('[data-remove-bookmark]');
    await until('!document.querySelector("[data-bookmark]")');
    passed('folder bookmark creation, dashboard navigation and removal');

    await view('photos');await until('!!document.querySelector("#photo-import")');await click('#photo-import');
    await evaluate(`(()=>{const f=document.querySelector('dialog[open] form'),d=new DataTransfer();d.items.add(new File([Uint8Array.from(atob('${png}'),c=>c.charCodeAt(0))],'手机照片.png',{type:'image/png',lastModified:${modified}}));f.elements.photos.files=d.files;f.elements.device.value='测试手机';f.requestSubmit();})()`);
    await until(`(async()=>{const r=await fetch('/api/files/1/download?path='+encodeURIComponent('手机导入/测试手机/2026-10/手机照片.png'));return r.ok;})()`);
    check((await fs.readFile(path.join(root,'手机导入/测试手机/2026-10/手机照片.png'))).equals(Buffer.from(png,'base64')),'Imported original bytes');
    passed('photo import grouped by device/file month with original bytes');

    await view('files');await until('!!document.querySelector("#upload-input")');
    await evaluate(`document.querySelector('#root-select').dispatchEvent(new Event('change'))`);
    await until(`!!document.querySelector('[data-file-path="原文件.txt"]')`);
    await click('[data-file-path="原文件.txt"] [data-action=share]');
    await until('!!document.querySelector("dialog[open] [name=code]")');
    await evaluate(`(()=>{const d=document.querySelector('dialog[open]');d.querySelector('[name=hours]').value='2';d.querySelector('[name=code]').value='secret123';d.querySelector('[name=maxVisits]').value='1';d.querySelector('[value=ok]').click();})()`);
    await until('!!document.querySelector("#share-url")');
    const shareUrl=await evaluate('document.querySelector("#share-url").value');
    await evaluate(`document.querySelector('dialog[open] .dialog-close').click()`);
    const sharePath=new URL(shareUrl).pathname;
    check(await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(sharePath)});const text=await r.text();return r.ok&&text.includes('name="code"')&&r.headers.get('content-security-policy').includes("form-action 'self'")&&r.headers.get('referrer-policy')==='no-referrer';})()`),'Share code form and security headers');
    check(await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(sharePath)},{method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body:'code=bad'});return (await r.text()).includes('不正确');})()`),'Wrong extraction code');
    check(await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(sharePath)},{method:'POST',headers:{'Content-Type':'application/x-www-form-urlencoded'},body:'code=secret123'});return r.ok&&(await r.text())==='original-preserved';})()`),'Protected download bytes');
    check(await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(sharePath)});return r.status===404;})()`),'Share request count limit');
    const folderShare=await req('/api/shares','POST',{rootId:1,path:'相册',hours:1});
    const zip64=await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(new URL(folderShare.url).pathname)});if(!r.ok)throw Error(await r.text());return btoa(String.fromCharCode(...new Uint8Array(await r.arrayBuffer())));})()`);
    const zipFile=path.join(work,'folder.zip');await fs.writeFile(zipFile,Buffer.from(zip64,'base64'));
    execFileSync('python',['-c',"import zipfile,sys,base64; z=zipfile.ZipFile(sys.argv[1]); assert z.read('相册/照片.png') == base64.b64decode(sys.argv[2]); assert not z.testzip()",zipFile,png],{windowsHide:true});
    const shareList=await req('/api/shares');
    const folderToken=new URL(folderShare.url).pathname.split('/').pop();
    const hash=crypto.createHash('sha256').update(folderToken).digest('hex');
    const folderItem=shareList.items.find(x=>x.id===hash||x.tokenHash===hash||x.path==='相册');
    check(!!folderItem,'Share management listing');
    await req(`/api/shares/${folderItem.id}`,'DELETE');
    check(await evaluate(`(async()=>{const r=await fetch(${JSON.stringify(new URL(folderShare.url).pathname)});return r.status===404;})()`),'Folder share revoked');
    passed('share creation UI, code form, wrong/right code, request limit, folder ZIP contents and revoke');

    await view('health');await until('!!document.querySelector("#analysis-run")');await click('#analysis-run');
    await until('!!document.querySelector(".analysis-grid")');
    check((await req('/api/storage/analysis?rootId=1')).files>=3,'Indexed space summary');await shot('space-desktop');
    passed('space analysis API and UI');

    await view('backups');await until('!!document.querySelector("#backup-plan")');
    await evaluate(`(()=>{const f=document.querySelector('#backup-plan');f.elements.target.value=${JSON.stringify(backup)};f.querySelector('[name=roots]').checked=true;f.elements.password.value='BackupSecret123!';f.requestSubmit(f.querySelector('[type=submit]'));})()`);
    await until('document.querySelector("#backup-feedback").textContent.includes("已保存")');
    await click('#backup-run');
    await until(`(async()=>{return (await req('/api/backups')).versions.length===1;})()`,60);
    const version=(await req('/api/backups')).versions[0];check(version.encrypted,'Backup password protection');
    check(await evaluate(`(async()=>{const r=await fetch('/api/backups/restore',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({id:${JSON.stringify(version.id)},target:${JSON.stringify(restore)},password:'wrong-password'})});return !r.ok;})()`),'Wrong backup password rejected');
    await fs.writeFile(path.join(root,'原文件.txt'),'changed-after-backup');
    const recovery=await req('/api/backups/restore','POST',{id:version.id,target:restore,password:'BackupSecret123!'});
    const done=await job(recovery.id);
    check(await fs.readFile(path.join(done.detail.target,'files/1/原文件.txt'),'utf8')==='original-preserved','Recovered backup bytes');
    check(await fs.readFile(path.join(root,'原文件.txt'),'utf8')==='changed-after-backup','Live data untouched by restore');
    execFileSync('python',['-c',"import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); assert c.execute('PRAGMA quick_check').fetchone()[0]=='ok'; assert c.execute('SELECT count(*) FROM sessions').fetchone()[0]==0",path.join(done.detail.target,'profile','homenas-rust.sqlite')],{windowsHide:true});
    await until('document.querySelector("#backup-jobs").textContent.includes("恢复 · 已完成")');await shot('backups-desktop');
    passed('encrypted backup UI, wrong password, restored bytes/database/session clearing and live data preservation');

    // Let the maintenance worker observe a genuinely offline/recovered disposable root.
    const offline=root+'-offline';await fs.rename(root,offline);
    try { await until(`(async()=>{return (await req('/api/activity')).notifications.some(n=>n.id==='root-1'&&n.active);})()`,45); }
    finally { await fs.rename(offline,root); }
    await until(`(async()=>{return (await req('/api/activity')).notifications.some(n=>n.id==='root-1'&&!n.active);})()`,45);
    await click('.notification-button');await until('document.querySelector("#notices")?.textContent.includes("已恢复")');
    await click('#notices-read');await until(`(async()=>{return (await req('/api/activity')).notifications.every(n=>!n.unread);})()`);
    await shot('notifications-desktop');passed('real offline/recovered directory notifications and read state');

    await call('Emulation.setDeviceMetricsOverride',{width:390,height:844,deviceScaleFactor:1,mobile:true});
    for(const name of ['backups','health','transfers','overview']){await view(name);await pause(350);if(name==='health'){await click('#analysis-run');await until('!!document.querySelector(".analysis-grid")');}check(!await evaluate('document.documentElement.scrollWidth>innerWidth'),name+' mobile overflow');await shot(name+'-mobile');}
    await view('photos');await until('!!document.querySelector("#photo-import")');await click('#photo-import');await shot('photo-import-mobile');
    check(!await evaluate('document.documentElement.scrollWidth>innerWidth'),'Photo import mobile overflow');
    check((await evaluate('window.errors')).length===0,'Browser errors: '+JSON.stringify(await evaluate('window.errors')));
    passed('390px mobile layouts and no browser runtime errors');
  });
  report.passed=true;
} catch(error){report.error=String(error.stack||error);throw error;}
finally{child.kill();await fs.writeFile(path.join(work,'report.json'),JSON.stringify(report,null,2));console.log(JSON.stringify(report,null,2));}
