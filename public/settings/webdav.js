export function createWebdav({ state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog, grantLabel }) {
async function renderWebdavSettings(target) {
  let config, roots;
  try { [config, { roots }] = await Promise.all([api('/api/settings/webdav'), api('/api/roots')]); }
  catch (error) { if (scope.signal.aborted) return; target.innerHTML = empty('cloud', '无法读取 WebDAV 配置', error.message); return; }
  if (!target.isConnected) return;
  const owner = state.user.role === 'owner';
  const dedicated = config.port !== config.sharedPort;
  const addressUrl = new URL(config.lanAddress || `http://127.0.0.1:${config.port}/webdav/`);
  const address = addressUrl.href;
  target.innerHTML = `<div class="settings-section-head"><div><h2>WebDAV</h2><p>用文件管理器或同步客户端连接你的共享空间。</p></div><span class="connection-state ${config.enabled ? 'connected' : ''}"><i></i>${config.enabled ? '已启用' : '未启用'}</span></div>
    <form id="webdav-form" class="webdav-form">
      <label class="webdav-option"><span><b>启用 WebDAV</b><small>保存后立即生效。</small></span><span class="settings-switch"><input name="enabled" type="checkbox" role="switch" aria-label="启用 WebDAV" ${config.enabled ? 'checked' : ''} ${owner ? '' : 'disabled'}><span aria-hidden="true"></span></span></label>
      <label class="webdav-option webdav-port" for="webdav-port"><span><b>WebDAV 端口 · ${dedicated ? '独立端口' : '共用网页端口'}</b><small>端口范围 1–65535。与网页服务端口 ${esc(config.sharedPort)} 相同时，共用同一服务，通过 /webdav/ 路径访问，不会产生端口冲突。填不同端口则额外启动 HTTP 服务，局域网访问需单独放行防火墙。</small></span><input id="webdav-port" name="port" type="number" min="1" max="65535" step="1" required value="${esc(config.port)}" ${owner ? '' : 'disabled'}></label>
      <label class="webdav-option"><span><b>全局只读</b><small>开启后，所有客户端只能浏览和下载文件。</small></span><span class="settings-switch"><input name="readOnly" type="checkbox" role="switch" aria-label="全局只读" ${config.readOnly ? 'checked' : ''} ${owner ? '' : 'disabled'}><span aria-hidden="true"></span></span></label>
      <div class="config-actions"><span class="muted">${owner ? '成员仍受共享目录权限限制。' : '只有所有者可以修改服务配置。'}</span>${owner ? '<button type="submit" class="button button-primary">保存配置</button>' : ''}</div>
    </form>
    ${config.listenerError ? `<div class="settings-note warning-note">${icon('lock', 16)}<span>${esc(config.listenerError)}，修改端口后重新保存。</span></div>` : ''}
    <div class="settings-note">${icon('shield', 16)}<span>仅允许通过局域网 IP 直接访问；域名、反向代理和 FRP 隧道均不可访问 WebDAV。${config.lanEnabled && config.lanAddress ? '' : '当前仅显示本机地址；请开启局域网访问并确认 NAS 的局域网 IP。'}所有成员使用自己的 HomeNAS 账号和密码，仍受共享目录权限与全局只读限制。</span></div>
    <div class="connection-config">
      <div class="config-field"><label for="webdav-address">服务器地址</label><div class="webdav-address"><input id="webdav-address" readonly value="${esc(address)}"><button type="button" class="button button-secondary" id="copy-webdav">复制</button></div></div>
      <div class="config-field"><label for="webdav-username">登录账号</label><input id="webdav-username" readonly value="${esc(state.user.username)}"></div>
      <div class="config-field"><label>登录密码</label><span>使用该 HomeNAS 账号的登录密码</span></div>
      <div class="config-field"><label>连接端口</label><span>${esc(addressUrl.port || (addressUrl.protocol === 'https:' ? '443' : '80'))} · ${addressUrl.protocol === 'https:' ? 'HTTPS 加密连接' : 'HTTP 局域网连接'}</span></div>
    </div>
    <div class="webdav-shares"><b>可访问的共享目录</b>${roots.length ? roots.map(root => `<div class="settings-row"><span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(root.name)}</b><small>${esc(new URL(`${root.id}/`, address).href)}</small></span><span class="permission-pill">${config.readOnly ? '只读' : grantLabel({ can_write: root.canWrite, can_delete: root.canDelete })}</span></div>`).join('') : '<p class="muted">当前账号没有可访问的共享目录。</p>'}</div>
    <div class="connection-callout">${icon('cloud', 18)}<span><b>连接方法</b><small>在 Cyberduck、RaiDrive 或其他 WebDAV 客户端中选择 WebDAV，填入服务器地址、账号和密码。根目录以共享目录编号显示，目录地址如上。支持浏览、下载、上传、新建目录、复制、移动和删除。</small></span></div>
    <div class="settings-note warning-note">${icon('lock', 16)}<span>HTTP 仅用于可信局域网，WebDAV 不提供外网访问。客户端删除的项目可在文件页回收站恢复。此服务不提供文件锁或断点续传；Windows 资源管理器可能限制 HTTP 密码登录，可使用上述客户端。</span></div>`;
  target.querySelector('#copy-webdav').addEventListener('click', async () => {
    try {
      if (!navigator.clipboard?.writeText) throw new Error('clipboard unavailable');
      await navigator.clipboard.writeText(address);
      toast('WebDAV 地址已复制');
    } catch {
      const input = target.querySelector('#webdav-address');
      input.focus(); input.select(); toast('地址已选中，请手动复制');
    }
  });
  target.querySelector('#webdav-form').addEventListener('submit', async event => {
    event.preventDefault();
    if (!owner) return;
    const form = event.currentTarget;
    const button = form.querySelector('[type="submit"]');
    button.disabled = true;
    try {
      await api('/api/settings/webdav', { method: 'PUT', body: JSON.stringify({ enabled: form.elements.enabled.checked, readOnly: form.elements.readOnly.checked, port: Number(form.elements.port.value) }) });
      toast('WebDAV 配置已保存');
      await renderWebdavSettings(target);
    } catch (error) { toast(error.message, 'error'); button.disabled = false; }
  });
}


return renderWebdavSettings;
}
