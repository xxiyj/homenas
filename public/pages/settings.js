import { createPageHost } from '../core/lifecycle.js';
import { createApiClient } from '../core/api.js';
import { createDialogs } from '../components/dialogs.js';
import { createSections } from '../settings/sections.js';
export function buildSettings(deps) {
const { state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog } = deps;
const sections = createPageHost();
scope.onDispose(() => sections.dispose());
async function renderSettingsSection(target, section) {
 const child = sections.begin();
 child.onDispose(() => { if (dialog.open) dialog.close(); });
 const api = createApiClient({ signal: () => child.signal });
 const post = (url, body) => api(url, { method: 'POST', body: body instanceof FormData ? body : JSON.stringify(body) });
 const loadSystem = () => deps.loadSystem(api);
 const renderSection = createSections({ ...deps, api, post, loadSystem, scope: child, renderSettingsSection, ...createDialogs({ ...deps, api, scope: child }) });
 try { await renderSection(target, section); } catch(error) { if (!child.signal.aborted) throw error; }
}
async function renderSettings(container) {
  const owner = state.user.role === 'owner', native = owner && state.system?.native;
  const groups = [
    ['账号与偏好', [['appearance', 'sun', '外观'], ['family', 'user', owner ? '家庭成员' : '我的账号']]],
    ['文件与照片', [['storage', 'folder', '存储目录'], ...(owner ? [['photo-ai', 'photo', '照片 AI']] : [])]],
    ['网络访问', [...(native ? [['network', 'wifi', '局域网与端口']] : []), ['webdav', 'cloud', 'WebDAV'], ['connectivity', 'wifi', '外网连接']]],
    ['系统与数据', [...(native ? [['native', 'settings', 'Windows 启动']] : []), ...(owner ? [['locations', 'folder', '应用数据'], ['backups', 'shield', '备份']] : []), ['about', 'shield', '关于 HomeNAS']]]
  ];
  const available = new Set(groups.flatMap(([, items]) => items.map(([key]) => key)));
  container.innerHTML = `<div class="page-heading"><div><div class="eyebrow">偏好与管理</div><h1>设置</h1><p class="muted">按需管理账号、文件与照片、网络访问和应用数据。</p></div></div><div class="settings-layout"><nav class="settings-tabs" aria-label="设置分类">${groups.map(([label, items]) => `<div class="settings-group" role="group" aria-label="${label}"><div class="settings-group-label" aria-hidden="true">${label}</div><div class="settings-group-items">${items.map(([key, glyph, title]) => `<button type="button" data-setting="${key}" aria-controls="settings-content">${icon(glyph, 17)} ${title}</button>`).join('')}</div></div>`).join('')}</nav><div class="settings-content" id="settings-content"></div></div>`;
  const show = async key => {
    if (key === 'photo-locations') key = 'storage';
    if (key === 'notes') key = 'locations';
    if (!available.has(key)) key = 'appearance';
    state.settingsSection = key;
    container.querySelectorAll('[data-setting]').forEach(button => {
      const selected = button.dataset.setting === key;
      button.classList.toggle('selected', selected);
      if (selected) button.setAttribute('aria-current', 'page');
      else button.removeAttribute('aria-current');
    });
    try { await renderSettingsSection(container.querySelector('#settings-content'), key); }
    catch (error) { toast(error.message, 'error'); }
  };
  container.querySelectorAll('[data-setting]').forEach(button => button.addEventListener('click', () => show(button.dataset.setting)));
  await show(state.settingsSection);
}


return renderSettings;
}
