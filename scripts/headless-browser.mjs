import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { pause } from './browser-test-utils.mjs';

export async function withBrowser(url, width, height, work, { profileDirectory } = {}) {
  const profile = profileDirectory || await fs.mkdtemp(path.join(os.tmpdir(), 'homenas-browser-'));
  if (profileDirectory) await fs.rm(path.join(profile, 'DevToolsActivePort'), { force: true });
  const binary = process.env.NAS_BROWSER_BINARY || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
  const child = spawn(binary, ['--headless=new','--disable-gpu','--no-first-run','--no-default-browser-check','--disable-background-timer-throttling','--disable-renderer-backgrounding','--force-device-scale-factor=1','--hide-scrollbars','--remote-debugging-port=0','--user-data-dir='+profile,'about:blank'], { windowsHide:true,stdio:'ignore' });
  let ws, closeBrowser;
  try {
    let port;
    for(let i=0;i<150;i++){try{port=(await fs.readFile(path.join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0];break;}catch{await pause(100);}}
    if(!port) throw Error('Headless browser startup failed');
    const tabs=await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
    ws=new WebSocket(tabs.find(t=>t.type==='page').webSocketDebuggerUrl);
    await new Promise((resolve,reject)=>{ws.addEventListener('open',resolve,{once:true});ws.addEventListener('error',reject,{once:true});});
    let nextId=0; const pending=new Map();
    ws.addEventListener('message',event=>{const data=JSON.parse(event.data);if(data.id){pending.get(data.id)?.(data);pending.delete(data.id);}});
    const call=(method,params={})=>new Promise((resolve,reject)=>{const id=++nextId;pending.set(id,data=>data.error?reject(Error(JSON.stringify(data.error))):resolve(data));ws.send(JSON.stringify({id,method,params}));});
    closeBrowser = () => call('Browser.close');
    await call('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor:1,mobile:false});
    await call('Page.navigate',{url});
    return await work(call);
  } finally {
    if (child.exitCode === null && closeBrowser) {
      const exited = once(child, 'exit');
      await Promise.race([closeBrowser().catch(() => {}), exited, pause(3000)]);
      if (child.exitCode === null) await Promise.race([exited, pause(3000)]);
    }
    ws?.close();
    if (child.exitCode === null) { const exited = once(child, 'exit'); child.kill(); await exited; }
    // Chromium utility processes can release the disposable profile later.
    if (!profileDirectory) await fs.rm(profile,{recursive:true,force:true,maxRetries:20,retryDelay:100}).catch(error=>console.error('Disposable browser profile retained:',profile,error.code));
  }
}
