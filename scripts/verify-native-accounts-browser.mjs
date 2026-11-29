import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import crypto from 'node:crypto';
import { spawn } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';
import { displayPath } from '../public/core/paths.js';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS accounts browser '));
const root = path.join(work, '家庭文件 中文'), childRoot = path.join(root, '照片');
await fs.mkdir(childRoot, { recursive: true });
const listener = net.createServer();
await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
const port = listener.address().port;
await new Promise(resolve => listener.close(resolve));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'data'), '--port', String(port)], { windowsHide: true, stdio: 'ignore' });
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
const check = (condition, message) => { if (!condition) throw Error(message); };
try {
  check(displayPath('\\\\?\\E:\\Cloud\\照片') === 'E:\\Cloud\\照片', 'Drive path label');
  check(displayPath('\\\\?\\UNC\\server\\share\\照片') === '\\\\server\\share\\照片', 'UNC path label');
  check(displayPath('\\\\server\\share') === '\\\\server\\share', 'Ordinary UNC path label');
  for (let i = 0; ; i++) {
    try { if ((await fetch(origin + '/api/setup/status')).ok) break; } catch {}
    if (i === 149) throw Error('Native startup timeout');
    await pause(100);
  }
  const result = await withBrowser(origin, 1366, 900, async call => {
    const evaluate = async expression => {
      const value = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (value.result.exceptionDetails) throw Error(JSON.stringify(value.result.exceptionDetails));
      return value.result.result.value;
    };
    const until = async expression => {
      for (let i = 0; i < 150; i++) { if (await evaluate(expression)) return; await pause(100); }
      throw Error('DOM timeout: ' + expression + ' ' + await evaluate('document.body.innerText'));
    };
    const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
    const fill = (selector, values) => evaluate(`(()=>{const form=document.querySelector(${JSON.stringify(selector)}); for(const [key,value] of Object.entries(${JSON.stringify(values)}))form.elements[key].value=value;form.requestSubmit();})()`);
    const screenshot = async name => {
      const shot = await call('Page.captureScreenshot', { format: 'png' });
      await fs.writeFile(path.join(work, name + '.png'), Buffer.from(shot.result.data, 'base64'));
    };
    const family = async () => {
      await click('[data-view=settings]');
      await until('!!document.querySelector("[data-setting=family]")');
      await click('[data-setting=family]');
      await until('!!document.querySelector("[data-change-password]")');
    };
    await until('!!document.querySelector("#setup-form")');
    await evaluate(`window.accountErrors=[];addEventListener('error',e=>accountErrors.push(e.message));addEventListener('unhandledrejection',e=>accountErrors.push(String(e.reason)));`);
    await fill('#setup-form', { username: 'owner', password: 'BrowserTest12345!', rootPath: root });
    await until('!!document.querySelector("[data-view=settings]")');
    await family();
    await click('#add-user');
    await until('!!document.querySelector(".member-dialog[open]")');
    check(await evaluate(`document.querySelector('.member-folder-option small').textContent===${JSON.stringify(root)}`), 'Member dialog leaked extended path prefix');
    // Re-select an existing canonical root through its ordinary path; it must reuse the row.
    await evaluate(`window.realFetch=fetch; window.fetch=(url,opts)=>String(url).startsWith('/api/host/folders?')?Promise.resolve(new Response(JSON.stringify({path:'',parent:null,folders:[{name:'家庭文件',path:${JSON.stringify(root)}},{name:'照片',path:${JSON.stringify(childRoot)}}]}),{headers:{'Content-Type':'application/json'}})):realFetch(url,opts)`);
    await click('[data-choose-member-locations]');
    await until('document.querySelectorAll(".folder-picker-option input").length===2');
    await evaluate(`document.querySelectorAll('.folder-picker-option input').forEach(input=>input.click());document.querySelector('.folder-picker-dialog [data-select]').click();window.fetch=realFetch`);
    await until('document.querySelectorAll(".member-folder-option").length===2');
    check(await evaluate('document.querySelectorAll("[data-folder-allowed]:checked").length===2'), 'Existing root was duplicated or unselected');
    await screenshot('add-member-paths');
    await fill('.member-dialog form', { username: 'family', password: 'FamilyTest12345!' });
    await until('document.querySelectorAll("[data-change-password]").length===2 && !document.querySelector("dialog[open]")');
    const ids = await evaluate(`[...document.querySelectorAll('[data-change-password]')].map(button=>button.dataset.changePassword)`);
    await screenshot('family-password-actions');
    await click(`[data-change-password="${ids[0]}"]`);
    await fill('#password-form', { currentPassword: 'BrowserTest12345!', newPassword: 'OwnerChanged12345!', confirmPassword: 'Mismatch12345!' });
    await until('document.querySelector("#password-form [role=alert]").textContent.includes("不一致")');
    await fill('#password-form', { currentPassword: 'wrong', newPassword: 'OwnerChanged12345!', confirmPassword: 'OwnerChanged12345!' });
    await until('document.querySelector("#password-form [role=alert]").textContent.includes("当前密码不正确") && !document.querySelector("#password-form button[type=submit]").disabled');
    await screenshot('owner-password-validation');
    await fill('#password-form', { currentPassword: 'BrowserTest12345!', newPassword: 'OwnerChanged12345!', confirmPassword: 'OwnerChanged12345!' });
    await until('!document.querySelector("dialog[open]")');
    check(await evaluate('(async()=> (await fetch("/api/auth/me")).ok)()'), 'Owner lost current session');
    await click(`[data-change-password="${ids[1]}"]`);
    check(await evaluate('!document.querySelector("#password-form [name=currentPassword]")'), 'Admin reset incorrectly requires member current password');
    await fill('#password-form', { newPassword: 'FamilyReset12345!', confirmPassword: 'FamilyReset12345!' });
    await until('!document.querySelector("dialog[open]")');
    await call('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
    await screenshot('family-mobile');
    check(!await evaluate('document.documentElement.scrollWidth>window.innerWidth'), 'Family page overflows mobile');
    await evaluate(`fetch('/api/auth/logout',{method:'POST'})`);
    await call('Page.navigate', { url: origin });
    await until('!!document.querySelector("#login-form")');
    await fill('#login-form', { username: 'family', password: 'FamilyReset12345!' });
    await until('!!document.querySelector("[data-view=settings]")');
    await family();
    check(!await evaluate('!!document.querySelector("#add-user")'), 'Member can see owner controls');
    check(!await evaluate(`!!document.querySelector('[data-setting=native], [data-setting=network], [data-setting=locations], [data-setting=photo-ai]')`), 'Member can see owner settings');
    check(await evaluate(`document.querySelector('[data-setting=family]').textContent.includes('我的账号')`), 'Member account entry unclear');
    await click('[data-change-password]');
    await screenshot('member-change-password');
    check(!await evaluate('document.documentElement.scrollWidth>window.innerWidth'), 'Password dialog overflows mobile');
    await fill('#password-form', { currentPassword: 'FamilyReset12345!', newPassword: 'FamilyChanged12345!', confirmPassword: 'FamilyChanged12345!' });
    await until('!document.querySelector("dialog[open]")');
    check(await evaluate('(async()=> (await fetch("/api/auth/me")).ok)()'), 'Member lost current session');
    check((await evaluate('window.accountErrors || []')).length === 0, 'Browser runtime errors');
    return { passed: true, checks: ['Owner and member password forms, mismatch and wrong password feedback', 'Owner reset and member login with new password', 'Current session preserved after own password change', 'Canonical path labels, UNC paths and existing root reuse', 'Desktop and mobile family/password layouts'] };
  });
  const report = { ...result, exe, sha256: crypto.createHash('sha256').update(await fs.readFile(exe)).digest('hex'), work };
  await fs.writeFile(path.join(work, 'report.json'), JSON.stringify(report, null, 2));
  console.log(JSON.stringify(report, null, 2));
} finally { child.kill(); console.log('Account browser artifacts:', work); }
