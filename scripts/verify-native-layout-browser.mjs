import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS layout '));
const root = path.join(work, 'shared');
await fs.mkdir(root);
const listener = net.createServer();
await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
const port = listener.address().port;
await new Promise(resolve => listener.close(resolve));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'data'), '--port', String(port)], { windowsHide: true, stdio: 'ignore' });
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
try {
  for (let i = 0; ; i++) { try { if ((await fetch(origin + '/api/setup/status')).ok) break; } catch {} if (i === 149) throw Error('Startup timeout'); await pause(100); }
  const results = await withBrowser(origin, 1440, 1000, async call => {
    const evaluate = async expression => { const response = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (response.result.exceptionDetails) throw Error(JSON.stringify(response.result.exceptionDetails)); return response.result.result.value; };
    const until = async expression => { for (let i = 0; i < 150; i++) { if (await evaluate(expression)) return; await pause(100); } throw Error('DOM timeout: ' + expression); };
    await until('!!document.querySelector("#setup-form")');
    await evaluate(`fetch('/api/setup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({username:'owner',password:'LayoutTest12345!',rootPath:${JSON.stringify(root)},autostart:false})}).then(r=>{if(!r.ok)throw Error('setup failed')})`);
    await call('Page.reload');
    await until('!!document.querySelector("[data-view=settings]")');
    const views = await evaluate('[...document.querySelectorAll(".nav-item[data-view]")].map(e=>e.dataset.view)');
    const failures = [];
    const checked = [];
    for (const [width, height, font] of [[1440, 1000, 'normal'], [390, 844, 'normal'], [320, 700, 'extra-large']]) {
      await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 500 });
      for (const view of views) {
        await evaluate(`document.querySelector(${JSON.stringify('.nav-item[data-view="' + view + '"]')}).click()`);
        await pause(500);
        await evaluate(`document.documentElement.dataset.fontSize=${JSON.stringify(font)}`);
        const check = async name => {
          await pause(350);
          const info = await evaluate(`({width:document.documentElement.scrollWidth, viewport:innerWidth, title:document.querySelector('#page-content h1')?.textContent})`);
          checked.push(`${width}/${font}: ${name}`);
          if (info.width > info.viewport + 1) failures.push({ width, font, name, ...info });
        };
        await check(view);
        if (view === 'settings') {
          const sections = await evaluate('[...document.querySelectorAll("[data-setting]")].map(e=>e.dataset.setting)');
          for (const section of sections) {
            await evaluate(`document.querySelector(${JSON.stringify('[data-setting="' + section + '"]')}).click()`);
            await pause(400);
            await check('settings/' + section);
            if (section === 'photo-ai') {
              await until('!!document.querySelector("#ai-quality")');
              const quality = await evaluate(`(()=>{const e=document.querySelector('#ai-quality'),r=e.getBoundingClientRect(),s=getComputedStyle(e);return {height:r.height,right:r.right,border:s.borderTopWidth,radius:s.borderTopLeftRadius};})()`);
              if (quality.height < 34 || quality.right > width || quality.border === '0px' || quality.radius === '0px') failures.push({ width, font, name: 'photo-ai/quality-control', ...quality });
              const screenshot = await call('Page.captureScreenshot', { format: 'png' });
              await fs.writeFile(path.join(work, `photo-ai-${width}.png`), Buffer.from(screenshot.result.data, 'base64'));
              if (width === 1440) {
                await evaluate(`(()=>{const e=document.querySelector('#ai-quality');e.value='fast';e.dispatchEvent(new Event('change',{bubbles:true}));})()`);
                await until('!document.querySelector("#ai-quality").disabled');
                if (await evaluate(`fetch('/api/settings/photo-ai').then(r=>r.json()).then(r=>r.quality)`) !== 'fast') failures.push({ name: 'photo-ai/quality-save' });
              }
            }
            if (section === 'storage') {
              const screenshot = await call('Page.captureScreenshot', { format: 'png' });
              await fs.writeFile(path.join(work, `storage-${width}.png`), Buffer.from(screenshot.result.data, 'base64'));
            }
          }
        }
      }
    }
    return { checked, failures };
  });
  console.log(JSON.stringify({ ...results, work }, null, 2));
  if (results.failures.length) process.exitCode = 1;
} finally { child.kill(); }
