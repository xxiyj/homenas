// Isolated EXE + browser + controlled child process. Does not test real FRPS connectivity.
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { spawn, execFileSync } from 'node:child_process';
import { withBrowser } from './headless-browser.mjs';

const exe = path.resolve(process.argv[2] || 'artifacts/HomeNAS.exe');
const work = await fs.mkdtemp(path.join(os.tmpdir(), 'HomeNAS overview access '));
const root = path.join(work, 'shared');
await fs.mkdir(root);
const fixture = path.join(work, 'frpc-fixture.exe');
const source = path.join(work, 'fixture.rs');
await fs.writeFile(source, 'fn main() { std::thread::sleep(std::time::Duration::from_secs(300)); }');
execFileSync('rustc', ['--edition=2024', '-C', 'target-feature=+crt-static', source, '-o', fixture], { windowsHide: true });
const socket = net.createServer();
await new Promise(resolve => socket.listen(0, '127.0.0.1', resolve));
const port = socket.address().port;
await new Promise(resolve => socket.close(resolve));
const origin = `http://127.0.0.1:${port}`;
const child = spawn(exe, ['--headless', '--test-mode', '--data-dir', path.join(work, 'data'), '--port', String(port)], { windowsHide: true, stdio: 'ignore' });
const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
const checks = [];
try {
  for (let i = 0; ; i++) {
    try { if ((await fetch(origin + '/api/setup/status')).ok) break; } catch {}
    if (i > 149) throw Error('Startup timeout');
    await pause(100);
  }
  await withBrowser(origin, 1366, 900, async call => {
    const evaluate = async expression => {
      const r = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (r.result.exceptionDetails) throw Error(JSON.stringify(r.result.exceptionDetails));
      return r.result.result.value;
    };
    const until = async expression => {
      for (let i = 0; i < 150; i++) { if (await evaluate(expression)) return; await pause(100); }
      throw Error('Timed out: ' + expression + '\n' + await evaluate('document.body.innerText'));
    };
    const assert = async (expression, message) => { if (!await evaluate(expression)) throw Error(message); };
    const request = (url, body, method = 'PUT') => evaluate(`fetch(${JSON.stringify(url)},{method:${JSON.stringify(method)},headers:{'Content-Type':'application/json'},body:JSON.stringify(${JSON.stringify(body)})}).then(async r=>{const data=await r.json();if(!r.ok)throw Error(JSON.stringify(data));return data;})`);
    const reload = async () => { await call('Page.reload'); await until(`document.querySelector('#overview-access-title')?.textContent !== '正在读取连接状态' && !!document.querySelector('#overview-access-switch')`); };
    await until(`!!document.querySelector('#setup-form')`);
    await request('/api/setup', { username: 'owner', password: 'OverviewTest12345!', rootPath: root, autostart: false }, 'POST');
    await reload();
    await assert(`document.querySelector('#overview-access-switch').disabled && document.querySelector('#overview-access-detail').textContent.includes('填写服务器')`, 'Missing configuration must disable enable switch');
    await evaluate(`document.querySelector('.access-panel [data-view=settings]').click()`);
    await until(`!!document.querySelector('#frpc-form')`);
    await assert(`document.querySelector('[data-setting=connectivity]').getAttribute('aria-current') === 'page'`, 'Connection link must open the correct settings section');
    checks.push('Unconfigured state and direct connection-settings navigation');
    const config = { enabled: false, mode: 'managed', serverAddr: '127.0.0.1', serverPort: 7000, localPort: port, remotePort: 7417, token: 'fixture-private-token', publicUrl: 'https://nas.example.com', proxyName: 'overview-test', binaryPath: fixture };
    await request('/api/settings/frpc', { ...config, binaryPath: path.join(work, 'missing-frpc.exe') });
    await reload();
    await assert(`document.querySelector('#overview-access-switch').disabled && document.querySelector('#overview-access-detail').textContent.includes('安装 FRP')`, 'Missing component must explain why enabling is unavailable');
    checks.push('Missing FRP component disables enabling with setup guidance');
    await request('/api/settings/frpc', config);
    await reload();
    await assert(`!document.querySelector('#overview-access-switch').disabled && !document.querySelector('#overview-access-switch').checked`, 'Configured switch should be available and off');
    await evaluate(`document.querySelector('.access-toggle > span').click()`);
    await until(`document.querySelector('#overview-access-title').textContent === '外网客户端运行中' && !document.querySelector('#overview-access-switch').disabled`);
    const running = await evaluate(`fetch('/api/settings/frpc').then(r=>r.json())`);
    if (!running.enabled || !running.pid || !running.hasToken || running.publicUrl !== config.publicUrl || running.proxyName !== config.proxyName) throw Error('Toggle did not start process or preserve saved settings/token');
    const isAlive = pid => { try { process.kill(pid, 0); return true; } catch { return false; } };
    if (!isAlive(running.pid)) throw Error('Fixture process did not start');
    await reload();
    await assert(`document.querySelector('#overview-access-switch').checked && document.querySelector('#overview-access-detail').textContent.includes('实际公网连通')`, 'Reload must preserve enabled state without claiming connectivity');
    checks.push('Label click starts a real controlled process; configuration/token and reload state retained');
    await evaluate(`document.querySelector('#overview-access-switch').focus()`);
    await call('Input.dispatchKeyEvent', { type: 'keyDown', key: ' ', code: 'Space', windowsVirtualKeyCode: 32 });
    await call('Input.dispatchKeyEvent', { type: 'keyUp', key: ' ', code: 'Space', windowsVirtualKeyCode: 32 });
    await until(`!document.querySelector('#overview-access-switch').checked && !document.querySelector('#overview-access-switch').disabled`);
    if (isAlive(running.pid)) throw Error('Stop left fixture process alive');
    const stopped = await evaluate(`fetch('/api/settings/frpc').then(r=>r.json())`);
    if (stopped.enabled || stopped.pid) throw Error('Stop did not persist disabled state');
    checks.push('Keyboard toggle stops process and persists disabled state');
    await evaluate(`window.savedFetch=fetch;window.fetch=(url,options)=>url==='/api/settings/frpc' && options?.method==='PUT'?new Promise(resolve=>window.failToggle=()=>resolve(new Response(JSON.stringify({error:'fixture save failure'}),{status:503,headers:{'Content-Type':'application/json'}}))):savedFetch(url,options);document.querySelector('#overview-access-switch').click()`);
    await assert(`document.querySelector('#overview-access-switch').disabled && document.querySelector('#overview-access-switch').checked`, 'Switch should be disabled during save');
    await evaluate(`failToggle()`);
    await until(`!document.querySelector('#overview-access-switch').checked && !document.querySelector('#overview-access-switch').disabled && document.querySelector('#overview-access-detail').textContent.includes('fixture save failure')`);
    await evaluate(`window.fetch=savedFetch`);
    checks.push('Pending requests disable control; failed writes roll back with feedback');
    await request('/api/settings/frpc', { enabled: true });
    await until(`document.querySelector('#overview-access-switch').checked`);
    await request('/api/settings/frpc', { enabled: false });
    await until(`!document.querySelector('#overview-access-switch').checked`);
    checks.push('Polling observes changes made outside the homepage');
    for (const [width, height] of [[1366, 900], [390, 844], [320, 700]]) {
      await call('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: width < 500 });
      await assert(`(()=>{const r=document.querySelector('#overview-access-switch').getBoundingClientRect();return document.documentElement.scrollWidth<=innerWidth && r.width===42 && r.height===44 && r.right<=innerWidth;})()`, 'Homepage switch overflow at ' + width);
      await evaluate(`document.querySelectorAll('.toast').forEach(t=>t.remove())`);
      const shot = await call('Page.captureScreenshot', { format: 'png' });
      await fs.writeFile(path.join(work, `overview-${width}.png`), Buffer.from(shot.result.data, 'base64'));
    }
    checks.push('Desktop and 390px/320px mobile layouts');
    await request('/api/users', { username: 'member', password: 'OverviewTest12345!', grants: [] }, 'POST');
    await request('/api/auth/logout', {}, 'POST');
    await request('/api/auth/login', { username: 'member', password: 'OverviewTest12345!' }, 'POST');
    await call('Page.reload');
    await until(`document.querySelector('.access-actions')?.textContent.includes('由所有者管理')`);
    await assert(`!document.querySelector('#overview-access-switch')`, 'Member should not have an owner control');
    checks.push('Member account cannot control external access');
  });
  const report = { passed: true, exe, checks, fixtureOnly: true, realFrpsConnectivity: false, work };
  await fs.writeFile(path.join(work, 'report.json'), JSON.stringify(report, null, 2));
  console.log(JSON.stringify(report, null, 2));
} finally { child.kill(); console.log('Browser artifacts:', work); }
