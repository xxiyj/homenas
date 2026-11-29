import { displayPath } from '../core/paths.js';
export function createLocations({ state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog, grantLabel }) {
async function renderLocationSettings(target) {
  let locations;
  try { locations = await api('/api/settings/locations'); }
  catch (error) { if (scope.signal.aborted) return; target.innerHTML = empty('folder', '无法读取应用数据位置', error.message); return; }
  if (!target.isConnected || scope.signal.aborted) return;
  const locationKeys = ['databaseDir', 'thumbnailDir', 'cacheDir', ...(state.system?.native ? ['notesDir'] : [])];
  target.innerHTML = `<div class="settings-section-head"><div><h2>应用数据位置</h2><p>统一管理数据库、缩略图、缓存和加密笔记在 NAS 主机上的保存位置。</p></div></div>
    <form id="locations-form" class="connection-config location-config"><div class="settings-list">
      ${[['databaseDir', '数据库位置', '保存账号、共享目录和照片索引'], ['thumbnailDir', '缩略图位置', '保存生成的照片缩略图'], ['cacheDir', '缓存位置', '保存临时文件和可选组件'], ['notesDir', '记事本位置', '保存加密笔记、图片和笔记密钥']].filter(([key]) => locationKeys.includes(key)).map(([key, label, detail]) => `<div class="config-field">
        <label for="location-${key}">${label}</label>
        <div class="folder-location-field">
          <input type="hidden" name="${key}" value="${esc(locations[key])}">
          <button id="location-${key}" class="button button-secondary folder-location-button" type="button" data-choose-folder aria-describedby="location-${key}-detail">
            ${icon('folder', 17)}<span class="folder-location-path" data-folder-path title="${esc(displayPath(locations[key]))}">${esc(displayPath(locations[key]))}</span><span class="folder-location-action" data-folder-label>选择位置</span>${icon('chevron', 14)}
          </button>
          <small id="location-${key}-detail" class="folder-location-detail">${detail}</small>
        </div>
      </div>`).join('')}
    </div><div class="config-actions"><span class="muted" id="location-status" role="status">${state.system?.native ? '保存后会复制并校验数据，新位置自动生效。' : '保存后会自动重启服务，页面将等待恢复。'}</span><button type="submit" class="button button-primary">${state.system?.native ? '保存并应用' : '保存并重启'}</button></div></form>
    <div class="settings-note warning-note">${icon('shield', 16)} 数据库、缩略图和笔记会复制到新位置，旧文件保留。更改缓存位置后，可选组件需重新下载。请保留初始数据目录中的 locations.json；备份笔记时，请一起保存记事本数据库和同目录下的 .homenas-notes-key 密钥。</div>`;
  bindFolderLocations(target);
  target.querySelector('#locations-form').addEventListener('submit', async event => {
    event.preventDefault();
    const form = event.currentTarget;
    const button = form.querySelector('[type="submit"]'); button.disabled = true;
    const status = form.querySelector('#location-status');
    form.querySelectorAll('button').forEach(control => { control.disabled = true; });
    status.textContent = '正在保存数据位置，请稍候…';
    let saved = false;
    try {
      const body = Object.fromEntries(new FormData(form));
      const result = await api('/api/settings/locations', { method: 'PUT', body: JSON.stringify(body) });
      saved = true;
      if (!result.restarting) {
        toast('数据位置未变化');
        await renderLocationSettings(target);
        return;
      }
      status.textContent = '位置已保存，正在确认新位置…';
      button.textContent = '正在确认…';
      const deadline = Date.now() + 60_000;
      while (Date.now() < deadline && !scope.signal.aborted) {
        await scope.delay(1000);
        try {
          const current = await api('/api/settings/locations', { signal: AbortSignal.timeout(3000) });
          if (current.instanceId === result.instanceId) continue;
          if (!locationKeys.every(key => current[key] === result[key])) {
            throw new Error('服务已恢复，但数据位置不匹配，请刷新检查');
          }
          await loadSystem();
          if (target.isConnected) await renderLocationSettings(target);
          toast('新数据位置已生效');
          return;
        } catch { /* Service is restarting; retry until the deadline. */ }
      }
      if (scope.signal.aborted) return;
      status.textContent = '位置已保存，但尚未连接到重启后的服务。请刷新页面或检查服务日志。';
      toast('等待服务恢复超时，请刷新页面检查', 'error');
    } catch (error) {
      toast(error.message, 'error');
      status.textContent = saved ? '位置已保存，请刷新页面检查服务状态。' : '未完成保存，请检查后重试。';
      form.querySelectorAll('button').forEach(control => { control.disabled = false; });
    }
  });
}



return renderLocationSettings;
}
