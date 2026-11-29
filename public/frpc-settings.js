import { renderComponentSettings } from './settings/components.js';
export async function renderFrpcSettings(target, { api, post, toast, icon, esc, loadSystem, owner, relay, scope, native }) {
  const labels = { stopped: '已停止', starting: '正在启动', running: '客户端运行中', stopping: '正在停止', retrying: '等待重试', error: '配置错误' };
  if (!owner) {
    target.innerHTML = `<div class="settings-section-head"><div><h2>外网连接</h2><p>只有所有者可以配置和管理 FRPc。</p></div></div><div class="config-field"><label>外网访问地址</label><span>${esc(relay?.publicUrl || '尚未设置')}</span></div>`;
    return;
  }
  const [config, network] = await Promise.all([api('/api/settings/frpc'), native ? api('/api/settings/native') : Promise.resolve({ port: 4173 })]);
  if (!target.isConnected || target.dataset.section !== 'connectivity') return;
  const defaults = { serverPort: 7000, localPort: network.port, proxyName: 'homenas' };
  const field = (key, label, placeholder = '', type = 'text', hint = '') => `<div class="config-field"><label for="frpc-${key}">${label}</label><div class="frpc-field-input"><input id="frpc-${key}" name="${key}" type="${type}" value="${esc(config[key] ?? '')}" placeholder="${esc(placeholder)}" ${hint ? `aria-describedby="frpc-${key}-hint"` : ''} ${type === 'password' ? 'autocomplete="new-password"' : ''} ${type === 'number' ? 'min="1" max="65535" step="1"' : ''}>${hint ? `<small id="frpc-${key}-hint">${esc(hint)}</small>` : ''}</div></div>`;
  target.innerHTML = `<div class="settings-section-head"><div><h2>外网连接</h2><p>通过 VPS 上的 FRP 服务连接回家。先填写连接信息，其余选项通常使用默认值。</p></div><span class="connection-state" id="frpc-state" role="status"></span></div>
    <form id="frpc-form" class="frpc-form" autocomplete="off">
      <label class="webdav-option"><span><b>启用外网连接</b><small>保存后连接，并随 NAS 自动启动；关闭并保存会停止连接。关闭时可先保存未填完的信息。</small></span><span class="settings-switch"><input type="checkbox" role="switch" aria-label="启用外网连接" name="enabled" ${config.enabled ? 'checked' : ''}><span aria-hidden="true"></span></span></label>
      <div class="config-field"><label for="frpc-mode">配置方式</label><select id="frpc-mode" name="mode"><option value="managed" ${config.mode === 'managed' ? 'selected' : ''}>表单生成配置</option><option value="external" ${config.mode === 'external' ? 'selected' : ''}>使用现有配置文件</option></select></div>
      <fieldset data-frpc-mode="managed"><legend>连接信息</legend>
        ${field('serverAddr', '服务器地址 · 必填', 'nas.example.com', 'text', '填写 VPS 的域名或 IP，不含 https:// 和端口。')}
        ${field('token', '认证 token · 可留空', config.hasToken ? '已保存，留空保持原值' : '与服务器配置一致', 'password', config.hasToken ? '已保存 token；留空保留原值，不会清除。' : '服务器未设置 token 时可留空，否则须与服务器一致。')}
        ${field('remotePort', '映射端口 · 必填', '7417', 'number', 'VPS 分配给 HomeNAS 的端口，需与服务器及反向代理配置一致。')}
      </fieldset>
      <fieldset data-frpc-mode="external"><legend>现有配置</legend>${field('configPath', '配置文件 · 必填', 'C:\\HomeNAS\\frpc.toml', 'text', '填写 NAS 主机上的 TOML 配置文件绝对路径。')}<p class="muted">仅支持指向当前 HomeNAS 网页端口的 TCP 代理；禁止 WebDAV、其他服务、插件及附加配置。保留原文件，校验后使用安全副本连接。</p></fieldset>
      ${field('publicUrl', '外网地址 · 可留空', 'https://nas.example.com', 'url', '有 HTTPS 访问地址时填写，新的分享链接会使用它；留空不会生成外网分享地址，也不会停止隧道。')}
      <details class="frpc-advanced"><summary>高级设置（通常无需修改）</summary>
        <fieldset data-frpc-mode="managed"><legend>连接选项</legend>
          ${field('serverPort', '服务器端口 · 可留空', '7000', 'number', '留空使用 7000；服务器使用其他 FRPS 端口时修改。')}
          ${field('localPort', '本地端口 · 可留空', String(network.port), 'number', `留空使用当前网页端口 ${network.port}；仅允许该网页端口，实际通过独立安全入口转发，WebDAV 禁止外网访问。`)}
          ${field('proxyName', '代理名称 · 可留空', 'homenas', 'text', '留空使用 homenas；同一服务器有多个客户端时需使用不同名称。')}
          ${field('trustedCaFile', 'CA 证书 · 可留空', 'C:\\HomeNAS\\relay-ca.crt', 'text', '服务器没有配置 CA 证书时留空，仍使用 TLS 加密，但不验证服务器证书；需要验证时，填写 NAS 主机上 CA 证书文件的绝对路径。')}
          ${field('serverName', 'TLS 名称 · 可留空', '默认使用服务器地址', 'text', '留空使用上面的服务器地址；证书签发给其他域名时填写该域名。')}
        </fieldset>
        ${field('binaryPath', '程序路径 · 可留空', '使用下载的 FRP 组件', 'text', '留空使用本页下载的客户端；仅自行安装 FRPc 时填写绝对路径。')}
      </details>
      <p class="frpc-feedback" id="frpc-feedback" role="status" aria-live="polite"></p>
      <div class="config-actions frpc-actions"><button type="button" class="button button-secondary" id="frpc-verify">校验配置格式</button><button type="button" class="button button-secondary" id="frpc-test">测试服务器连接</button><button type="submit" class="button button-primary">保存并应用</button></div>
      <p class="muted" id="frpc-test-hint">测试服务器连接会检查网络、TLS 和 token，最多等待 15 秒。测试后自动断开，不保存设置；映射端口及外网地址请在应用后检查。</p>
    </form>
    <details class="frpc-deployment"><summary>服务器部署说明</summary><div class="connection-callout">${icon('shield', 18)}<span><b>连接前准备</b><small>VPS 需先部署 FRPS，外网 HTTPS 访问需另行配置反向代理。启用 TLS 加密，兼容 FRPS 默认证书；CA 证书可留空，填写后启用服务器证书验证。服务器地址、端口和 token 须与 FRPS 配置一致。FRP 仅提供网页入口，所有访问仍需账号和目录权限，且不能获得本机初始化权限。WebDAV 仅限局域网 IP 直连。</small></span></div></details>
    <div class="frpc-runtime"><h3>客户端状态</h3><p class="muted">客户端进程运行不代表隧道已联通，请通过移动网络访问外网 HTTPS 地址验收。</p><p id="frpc-runtime-detail" class="muted"></p><div class="config-actions frpc-actions">${['start', 'stop', 'restart'].map((action, i) => `<button type="button" class="button button-secondary" data-frpc-action="${action}">${['启动', '停止', '重启'][i]}</button>`).join('')}<button type="button" class="button button-secondary" id="frpc-refresh">${icon('refresh', 15)} 刷新状态</button></div><p class="frpc-feedback" id="frpc-runtime-error" role="status"></p><details><summary>最近日志（最多 100 条）</summary><pre class="frpc-logs" id="frpc-logs"></pre></details></div>
    <div class="settings-note warning-note">${icon('lock', 16)}<span>停止或重启隧道会中断外网连接，建议在局域网操作。临时启停不改变自动启动选项。token 仅用于服务端连接，页面不会回显；请保护 NAS 数据库、生成的配置文件与备份。</span></div>`;
  const form = target.querySelector('#frpc-form');
  const alive = () => !scope?.signal.aborted && form.isConnected && target.dataset.section === 'connectivity';
  const feedback = target.querySelector('#frpc-feedback');
  let busy = false;
  const update = data => {
    if (!alive()) return;
    const badge = target.querySelector('#frpc-state');
    // Running is a process state, not proof of an online tunnel.
    badge.textContent = labels[data.status] || '未知状态';
    target.querySelector('#frpc-runtime-detail').textContent = [data.pid ? `PID ${data.pid}` : '', data.startedAt ? `启动于 ${new Date(data.startedAt).toLocaleString()}` : '', data.nextRetryAt ? `下次重试 ${new Date(data.nextRetryAt).toLocaleTimeString()}` : ''].filter(Boolean).join(' · ');
    target.querySelector('#frpc-runtime-error').textContent = data.lastError || '';
    target.querySelector('#frpc-logs').textContent = data.logs.map(line => `${line.at ? new Date(line.at).toLocaleTimeString() + ' ' : ''}${line.message}`).join('\n') || '暂无日志';
  };
  const syncRequired = () => {
    for (const key of ['serverAddr', 'remotePort', 'configPath']) form.elements[key].required = form.elements.enabled.checked;
  };
  const syncMode = () => {
    target.querySelectorAll('[data-frpc-mode]').forEach(group => {
      group.hidden = group.dataset.frpcMode !== form.elements.mode.value;
      group.disabled = group.hidden;
    });
    target.querySelector('#frpc-test').hidden = form.elements.mode.value !== 'managed';
    target.querySelector('#frpc-test-hint').hidden = form.elements.mode.value !== 'managed';
    syncRequired();
  };
  form.elements.enabled.addEventListener('change', syncRequired);
  form.addEventListener('invalid', event => {
    const details = event.target.closest('details');
    if (details) details.open = true;
  }, true);
  form.elements.mode.addEventListener('change', syncMode); syncMode(); update(config);
  const payload = () => {
    const body = { enabled: form.elements.enabled.checked, mode: form.elements.mode.value };
    for (const key of ['binaryPath', 'publicUrl', ...(body.mode === 'external' ? ['configPath'] : ['serverAddr', 'serverPort', 'token', 'trustedCaFile', 'serverName', 'proxyName', 'localPort', 'remotePort'])]) {
      const value = form.elements[key].value.trim();
      body[key] = ['serverPort', 'localPort', 'remotePort'].includes(key) ? Number(value || defaults[key] || 0) : key === 'token' ? form.elements[key].value : value || defaults[key] || '';
    }
    return body;
  };
  const perform = async work => {
    if (busy) return;
    busy = true; feedback.textContent = '';
    const controls = [...target.querySelectorAll('button, input, select')];
    const disabled = controls.map(control => control.disabled);
    controls.forEach(control => { control.disabled = true; });
    try { await work(); }
    catch (error) { if (alive()) feedback.textContent = error.message; toast(error.message, 'error'); }
    finally { busy = false; controls.forEach((control, i) => { control.disabled = disabled[i]; }); }
  };
  form.addEventListener('submit', event => {
    event.preventDefault();
    const body = payload();
    perform(async () => {
      await api('/api/settings/frpc', { method: 'PUT', body: JSON.stringify(body) });
      toast('FRPc 配置已保存'); await loadSystem();
      if (alive()) await renderFrpcSettings(target, { api, post, toast, icon, esc, loadSystem, owner, relay, scope, native });
    });
  });
  target.querySelector('#frpc-verify').addEventListener('click', () => {
    for (const key of ['serverAddr', 'remotePort', 'configPath']) form.elements[key].required = true;
    const valid = form.reportValidity();
    syncRequired();
    if (!valid) return;
    const body = payload();
    perform(async () => { await api('/api/settings/frpc/verify', { method: 'POST', body: JSON.stringify(body) }); feedback.textContent = body.mode === 'managed' ? '配置格式正确。点击“测试服务器连接”可检查 VPS 连接及 token 认证。' : '配置格式正确。保存并启动后，可在最近日志中查看服务器连接结果。'; });
  });
  target.querySelector('#frpc-test').addEventListener('click', () => {
    if (form.elements.mode.value !== 'managed') return;
    form.elements.serverAddr.required = true;
    const valid = ['serverAddr', 'serverPort', 'token', 'trustedCaFile', 'serverName', 'binaryPath'].every(key => form.elements[key].reportValidity());
    syncRequired();
    if (!valid) return;
    const body = payload();
    perform(async () => {
      feedback.textContent = '正在连接服务器并验证 token，最多等待 15 秒…';
      const result = await api('/api/settings/frpc/test-connection', { method: 'POST', body: JSON.stringify(body) });
      if (alive()) feedback.textContent = result.message;
    });
  });
  target.querySelectorAll('[data-frpc-action]').forEach(button => button.addEventListener('click', () => perform(async () => {
    update(await api(`/api/settings/frpc/${button.dataset.frpcAction}`, { method: 'POST' }));
    feedback.textContent = '已执行，使用的是已保存配置。';
  })));
  target.querySelector('#frpc-refresh').addEventListener('click', () => perform(async () => { update(await api('/api/settings/frpc')); }));
  let timer;
  scope?.onDispose(() => clearTimeout(timer));
  const poll = async () => {
    if (!alive()) return;
    try { if (!busy) update(await api('/api/settings/frpc')); } catch { /* Manual refresh reports errors. */ }
    if (alive()) timer = setTimeout(poll, 5000);
  };
  timer = setTimeout(poll, 5000);
  if (native) {
    const host = document.createElement('div');
    target.querySelector('.settings-section-head').after(host);
    await renderComponentSettings(host, 'frpc', { api, post, toast, scope });
  }
}
