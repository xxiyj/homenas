// Runs the embedded UI against a disposable Rust profile, never the user's data.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';
import { pause, writeReport } from './browser-test-utils.mjs';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS appearance '));
const root = path.join(work, 'shared');
await fs.mkdir(root);
await fs.writeFile(path.join(root, 'family.txt'), 'Appearance fixture');
const listener = net.createServer();
await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
const port = listener.address().port;
await new Promise(resolve => listener.close(resolve));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'data'), '--port', String(port)], { windowsHide: true, stdio: 'ignore' });
const check = (ok, message) => { if (!ok) throw Error(message); };
try {
  for (let i = 0; ; i++) {
    try { if ((await fetch(origin + '/api/setup/status')).ok) break; } catch {}
    if (i === 149) throw Error('Startup timeout');
    await pause(100);
  }
  const result = await withBrowser(origin, 1440, 1000, async call => {
    const evaluate = async expression => {
      const response = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (response.result.exceptionDetails) throw Error(JSON.stringify(response.result.exceptionDetails));
      return response.result.result.value;
    };
    const until = async expression => {
      for (let i = 0; i < 150; i++) { if (await evaluate(expression)) return; await pause(100); }
      throw Error('DOM timeout: ' + expression);
    };
    const reload = async () => {
      await evaluate('window.appearanceReloadPending=true');
      await call('Page.reload');
      await until('!window.appearanceReloadPending && document.readyState==="complete" && !!window.HomeNASAppearance');
    };
    await call('Page.enable');
    await call('Page.addScriptToEvaluateOnNewDocument', { source: `window.appearanceErrors=[];addEventListener('error',e=>appearanceErrors.push(e.message));addEventListener('unhandledrejection',e=>appearanceErrors.push(String(e.reason)));` });
    await reload();
    await until('!!document.querySelector("#setup-form")');
    await evaluate(`fetch('/api/setup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({username:'owner',password:'AppearanceTest12345!',rootPath:${JSON.stringify(root)},autostart:false})}).then(r=>{if(!r.ok)throw Error('Setup failed')})`);
    await reload();
    await until('!!document.querySelector("[data-view=settings]")');
    const openAppearance = async () => {
      await evaluate(`document.querySelector('[data-view=settings]').click()`);
      await until('!!document.querySelector("[data-setting=appearance]")');
      await evaluate(`document.querySelector('[data-setting=appearance]').click()`);
      await until('!!document.querySelector(".appearance-preview")');
    };
    const noOverflow = async label => {
      check(await evaluate('document.documentElement.scrollWidth<=innerWidth+1'), 'Horizontal overflow: ' + label);
    };
    const screenshots = [];
    const screenshot = async label => {
      await pause(250); // Capture settled component transitions after switching palettes.
      const file = path.join(work, label + '.png');
      const response = await call('Page.captureScreenshot', { format: 'png' });
      await fs.writeFile(file, Buffer.from(response.result.data, 'base64'));
      screenshots.push(file);
    };
    await openAppearance();
    check(await evaluate(`document.querySelectorAll('[data-appearance=theme]').length===4`), 'Four theme choices missing');
    const palettes = [];
    const themeIds = ['light', 'dark', 'ocean', 'sand'];
    // A checked default radio does not fire change; first choose another theme.
    await evaluate(`document.querySelector('[data-appearance=theme][value=dark]').click()`);
    for (const theme of themeIds) {
      await evaluate(`document.querySelector('[data-appearance=theme][value=${theme}]').click()`);
      await until(`document.documentElement.dataset.theme===${JSON.stringify(theme)}`);
      const palette = await evaluate(`(() => {
        const style=getComputedStyle(document.documentElement);
        const values=Object.fromEntries(['ink','text','muted','surface','canvas','green','green-deep','on-accent','danger','danger-hover','on-danger','line','radius-control','radius-panel'].map(key=>[key,style.getPropertyValue('--'+key).trim()]));
        const linear=hex=>{const c=hex.replace('#','').match(/../g).map(v=>parseInt(v,16)/255);return c.map(v=>v<=.04045?v/12.92:((v+.055)/1.055)**2.4).reduce((sum,v,i)=>sum+v*[.2126,.7152,.0722][i],0)};
        const ratio=(a,b)=>{const x=linear(values[a]),y=linear(values[b]);return (Math.max(x,y)+.05)/(Math.min(x,y)+.05)};
        const swatch=getComputedStyle(document.querySelector('.theme-swatch-${theme}'));
        return {theme:document.documentElement.dataset.theme,values,ratios:{body:ratio('text','canvas'),muted:ratio('muted','canvas'),primary:ratio('on-accent','green'),primaryHover:ratio('on-accent','green-deep'),danger:ratio('on-danger','danger'),dangerHover:ratio('on-danger','danger-hover')},scheme:style.colorScheme,meta:document.querySelector('meta[name=theme-color]').content,persisted:JSON.parse(localStorage.getItem('homenas.appearance')),swatchCanvas:swatch.getPropertyValue('--canvas').trim()};
      })()`);
      check(palette.persisted.theme === theme && palette.meta === palette.values.canvas, theme + ': preference or browser chrome color mismatch');
      check(palette.swatchCanvas === palette.values.canvas, theme + ': swatch differs from actual palette');
      check(palette.scheme === (theme === 'dark' ? 'dark' : 'light'), theme + ': native control color scheme mismatch');
      for (const [name, ratio] of Object.entries(palette.ratios)) check(ratio >= 4.5, `${theme}: ${name} contrast ${ratio.toFixed(2)} < 4.5`);
      palettes.push(palette);
      await noOverflow(theme);
      await screenshot('appearance-' + theme);
      // Verify a real form dialog inherits the same palette without a reload.
      await evaluate(`document.querySelector('[data-setting=family]').click()`);
      await until('!!document.querySelector("#add-user")');
      await evaluate(`document.querySelector('#add-user').click()`);
      await until('document.querySelector("#dialog").open');
      check(await evaluate(`getComputedStyle(document.querySelector('#dialog')).backgroundColor===getComputedStyle(document.querySelector('.settings-content')).backgroundColor`), theme + ': dialog surface mismatch');
      await noOverflow(theme + '/dialog');
      await evaluate(`document.querySelector('#dialog').close()`);
      // Core pages render under each palette and must remain within the viewport.
      for (const view of ['overview', 'files', 'photos', 'notes', 'transfers', 'health', 'backups']) {
        await evaluate(`document.querySelector('.nav-item[data-view=${view}]').click()`);
        await pause(180);
        await noOverflow(theme + '/' + view);
      }
      await openAppearance();
      await reload();
      await until('!!document.querySelector("[data-view=settings]")');
      check(await evaluate(`HomeNASAppearance.get().theme===${JSON.stringify(theme)} && document.documentElement.dataset.theme===${JSON.stringify(theme)}`), theme + ': reload lost preference');
      await openAppearance();
      check(await evaluate(`document.querySelector('[data-appearance=theme]:checked').value===${JSON.stringify(theme)}`), theme + ': selection lost after page navigation');
    }
    // Real arrow-key interaction with the native radio group must update and save.
    await evaluate(`document.querySelector('[data-appearance=theme][value=ocean]').focus()`);
    await call('Input.dispatchKeyEvent', { type: 'keyDown', key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39 });
    await call('Input.dispatchKeyEvent', { type: 'keyUp', key: 'ArrowRight', code: 'ArrowRight', windowsVirtualKeyCode: 39 });
    await until(`document.activeElement.value==='sand' && HomeNASAppearance.get().theme==='sand'`);
    check(await evaluate(`getComputedStyle(document.activeElement.nextElementSibling).outlineStyle==='solid'`), 'Keyboard focus ring missing');
    // Another same-origin browsing context produces an actual storage event.
    await evaluate(`window.preferenceFrame=document.createElement('iframe');preferenceFrame.hidden=true;document.body.append(preferenceFrame);preferenceFrame.contentWindow.localStorage.setItem('homenas.appearance',JSON.stringify({theme:'ocean',fontSize:'large'}))`);
    await until(`HomeNASAppearance.get().theme==='ocean' && document.querySelector('[data-appearance=fontSize][value=large]').checked`);
    await evaluate('preferenceFrame.remove()');
    const layouts = [];
    for (const theme of themeIds) {
      for (const [width, height, fontSize] of [[390, 844, 'medium'], [320, 740, 'extra-large']]) {
        await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: true });
        await evaluate(`HomeNASAppearance.update({theme:${JSON.stringify(theme)},fontSize:${JSON.stringify(fontSize)}})`);
        await noOverflow(`${theme}/${width}/${fontSize}`);
        check(await evaluate(`[...document.querySelectorAll('.appearance-choice-body')].every(e=>{const r=e.getBoundingClientRect();return r.left>=0&&r.right<=innerWidth+1})`), `${theme}/${width}: choices out of bounds`);
        layouts.push({ theme, width, fontSize });
        await evaluate(`document.querySelector('.appearance-group').scrollIntoView({block:'start'})`);
        await screenshot(`appearance-${theme}-${width}`);
      }
    }
    // Invalid stored values recover safely; clearing storage restores defaults.
    await evaluate(`localStorage.setItem('homenas.appearance','{invalid')`);
    await reload();
    await until('!!window.HomeNASAppearance');
    check(await evaluate(`HomeNASAppearance.get().theme==='light' && HomeNASAppearance.get().fontSize==='medium'`), 'Malformed preference did not recover');
    await evaluate(`HomeNASAppearance.update({theme:'unknown',fontSize:'unknown'})`);
    check(await evaluate(`document.documentElement.dataset.theme==='light' && document.documentElement.dataset.fontSize==='medium'`), 'Unknown values did not recover');
    await evaluate(`HomeNASAppearance.update({theme:'sand',fontSize:'large'})`);
    await evaluate(`window.clearFrame=document.createElement('iframe');clearFrame.hidden=true;document.body.append(clearFrame);clearFrame.contentWindow.localStorage.clear()`);
    await until(`document.documentElement.dataset.theme==='light' && document.documentElement.dataset.fontSize==='medium'`);
    await evaluate('clearFrame.remove()');
    const errors = await evaluate('window.appearanceErrors');
    check(errors.length === 0, 'Browser errors: ' + errors.join('; '));
    return { palettes, layouts, screenshots, keyboard: true, storageSync: true, invalidPreferenceRecovery: true, errors };
  });
  const report = { passed: true, exe, sha256: crypto.createHash('sha256').update(await fs.readFile(exe)).digest('hex'), work, ...result };
  console.log(await writeReport('native-appearance-report.json', report));
  console.log(JSON.stringify({ passed: true, themes: result.palettes.map(p => p.theme), layouts: result.layouts.length, work }));
} finally { child.kill(); }
