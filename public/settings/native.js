export async function renderNativeSettings(target, { api, post, esc, toast, scope }, section = 'native') {
  let config = await api('/api/settings/native');
  if (scope.signal.aborted || !target.isConnected) return;
  const network = section === 'network';
  target.innerHTML = `<div class="settings-section-head native-head"><div><h2>${network ? '局域网与端口' : 'Windows 启动'}</h2><p>${network ? '管理其他设备访问 HomeNAS 的方式，需在 NAS 主机本机修改。' : `便携版 ${esc(config.version)} · 管理登录 Windows 后的启动方式。`}</p></div></div>
    <form id="native-form">
      ${network ? `<label class="native-setting"><span class="native-setting-copy"><b>允许局域网访问</b><small>允许同一局域网中的设备访问 HomeNAS。</small></span><span class="settings-switch"><input type="checkbox" role="switch" aria-label="允许局域网访问" name="lan" ${config.lan ? 'checked' : ''}><span aria-hidden="true"></span></span></label>
      <label class="native-setting"><span class="native-setting-copy"><b>网页服务端口</b><small>WebDAV 可通过此端口的 /webdav/ 路径访问，也可使用独立端口。</small></span><input class="native-port" type="number" name="port" min="1" max="65535" required value="${config.port}"></label>` : `<label class="native-setting"><span class="native-setting-copy"><b>登录 Windows 后自动启动</b><small>登录后在后台运行；移动程序后再次打开可更新自启路径。</small></span><span class="settings-switch"><input type="checkbox" role="switch" aria-label="登录 Windows 后自动启动" name="autostart" ${config.autostart ? 'checked' : ''}><span aria-hidden="true"></span></span></label>`}
      <div class="native-form-footer"><p>${network ? '更换端口后会自动跳转，请按需重新配置防火墙。' : '启动设置需在 NAS 主机本机修改。'}</p><button class="button button-primary">保存设置</button></div>
    </form>
    ${network ? `<section class="native-section"><div class="native-section-title"><h3>Windows 防火墙</h3><p>允许专用网络的本地子网访问当前端口 <span id="native-firewall-port">${config.port}</span></p></div><div class="native-action-row"><p>配置时需要管理员授权。使用独立 WebDAV 端口时，需另外允许该端口。</p><button class="button button-secondary" id="native-firewall">配置防火墙</button></div></section>` : ''}`;
  target.querySelector('#native-form').addEventListener('submit', async event => {
    event.preventDefault();
    const form = event.currentTarget, button = form.querySelector('button');
    if (button.disabled) return;
    button.disabled = true;
    try {
      const previousPort = config.port;
      const body = network ? { lan: form.elements.lan.checked, port: Number(form.elements.port.value) } : { autostart: form.elements.autostart.checked };
      config = await api('/api/settings/native', { method: 'PUT', body: JSON.stringify(body) });
      toast('设置已保存');
      if (network) target.querySelector('#native-firewall-port').textContent = config.port;
      if (config.port !== previousPort) {
        const url = new URL(location.href); url.port = String(config.port);
        scope.delay(750).then(() => location.assign(url.href)).catch(() => {});
      }
    } catch (error) { if (!scope.signal.aborted) toast(error.message, 'error'); }
    finally { button.disabled = false; }
  });
  target.querySelector('#native-firewall')?.addEventListener('click', async event => {
    const button = event.currentTarget; button.disabled = true;
    try { await post('/api/settings/firewall', {}); toast('防火墙规则已配置'); }
    catch (error) { if (!scope.signal.aborted) toast(error.message, 'error'); }
    finally { button.disabled = false; }
  });
}
