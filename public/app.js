import { createPageHost } from './core/lifecycle.js';
import { createApiClient } from './core/api.js';
import { registerPages } from './core/pages.js';
import * as ui from './components/ui.js';
import { createDialogs } from './components/dialogs.js';
import { buildOverview } from './pages/overview.js';
import { buildFiles } from './pages/files.js';
import { buildPhotos } from './pages/photos.js';
import { buildSettings } from './pages/settings.js';
import { buildNotes } from './pages/notes.js';
import { buildSearch } from './pages/search.js';
import { buildCloud } from './pages/cloud.js';
import { buildActivity } from './pages/activity.js';
import { listTransfers, resetTransfers, restoreTransfers } from './core/transfers.js';
const { icon, esc, fmtSize, fmtDate, toast, initials, empty } = ui;
const app = document.querySelector('#app'), dialog = document.querySelector('#dialog');
const state = { user: null, system: null, view: 'overview', roots: [], activeRoot: null, query: '', settingsSection: 'appearance', pendingPhoto: null, pendingNoteId: null, pendingNoteQuery: '', openPhotoTextSearch: '' };
const pageHost = createPageHost();
const api = createApiClient();
const post = (url, body) => api(url, { method: 'POST', body: body instanceof FormData ? body : JSON.stringify(body) });
const { folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog } = createDialogs({ ...ui, dialog, api });
const pages = registerPages([
 { id: 'overview', label: '首页', icon: 'home', navigation: true, build: buildOverview },
 { id: 'files', label: '文件', icon: 'folder', navigation: true, initial: { folder: '', filePage: 0, fileFilter: '', files: [] }, build: buildFiles },
 { id: 'photos', label: '照片', icon: 'photo', navigation: true, initial: { photos: [], albums: [], albumId: null, favoriteOnly: false, selectedPhoto: null }, build: buildPhotos },
 { id: 'notes', label: '记事本', icon: 'edit', navigation: true, build: buildNotes },
 { id: 'cloud', label: '网盘', icon: 'cloud', navigation: true, ownerOnly: true, build: buildCloud },
 { id: 'activity', label: '通知中心', icon: 'bell', build: buildActivity },
 { id: 'settings', label: '设置', icon: 'settings', initial: { settingsSection: 'appearance', people: [], grants: [] }, build: buildSettings },
 { id: 'search', label: '搜索', initial: { searchResults: [] }, build: buildSearch }
], { session: state, ...ui, dialog, render, loadView, loadSystem, renderNoRoots, getFilesState: () => pages.get('files').state });
async function boot() {
  try {
    const setup = await api('/api/setup/status');
    if (setup.needsSetup) return renderSetup(setup.dataDir, setup.native);
    try {
      const data = await api('/api/auth/me'); state.user = data.user;
      await loadSystem();
      render();
    } catch { renderLogin(); }
  } catch (error) {
    app.innerHTML = `<main class="offline"><div class="brand-mark">${icon('cloud', 24)}</div><h1>HomeNAS 无法连接</h1><p>${esc(error.message)}</p><button class="button button-primary" id="reconnect">重新连接</button></main>`;
    document.querySelector('#reconnect').addEventListener('click', () => location.reload());
  }
}

function renderSetup(dataDir, native = false) {
  app.innerHTML = `<main class="auth-page"><section class="auth-art"><div class="auth-brand"><span class="brand-mark">${icon('cloud', 22)}</span><span>HomeNAS</span></div><div class="auth-art-copy"><span class="eyebrow">YOUR HOME, YOUR CLOUD</span><h1>你的文件，<br>只在你的家。</h1><p>把 Windows 电脑变成家庭私有云。照片和文件留在原来的磁盘，手机和电脑随时访问。</p><div class="auth-art-note"><span class="status-dot"></span>本地优先 · 私人存储</div></div><div class="auth-art-foot">轻量、安静、属于你的家庭云</div></section><section class="auth-form-wrap"><form class="auth-form" id="setup-form"><span class="eyebrow">首次设置</span><h2>创建你的 NAS</h2><p class="muted">设置所有者账号并选择第一个共享文件夹。</p><label>所有者账号<input name="username" required minlength="2" maxlength="32" autocomplete="username" placeholder="例如：admin"></label><label>登录密码<input name="password" required minlength="10" type="password" autocomplete="new-password" placeholder="至少 10 位字符"></label><div class="field-row"><label>文件夹名称<input name="rootName" maxlength="60" placeholder="家庭文件"></label>${folderLocationField()}</div><div class="form-hint">选择 NAS 主机上已存在的文件夹。HomeNAS 不会移动或改写里面的文件。</div><button class="button button-primary button-block" type="submit">创建并进入 ${icon('arrow', 17)}</button></form></section></main>`;
  document.querySelector('#setup-form').insertAdjacentHTML('afterbegin', `<div class="setup-storage"><strong>选择数据目录</strong><p class="muted">重装系统后，选择原来的目录或 HomeNAS 文件夹，自动接回已有账号、照片与笔记。新目录将创建 HomeNAS 文件夹。</p><button class="button button-block" type="button" id="choose-storage">选择目录 · 新建或恢复</button><p class="form-hint" id="storage-status" role="status">${esc(dataDir ? `当前数据目录：${dataDir}` : '尚未选择数据目录')}</p></div>`);
  if (native) {
    const storage = document.querySelector('.setup-storage');
    storage.querySelector('p').textContent = '新版使用独立数据库，旧版数据保持原位置。选择空目录以创建 HomeNAS-Rust 数据文件夹。';
    storage.querySelector('button').textContent = '选择新数据目录';
    document.querySelector('#setup-form [type=submit]').insertAdjacentHTML('beforebegin', '<label class="settings-row"><span class="settings-row-main">登录 Windows 后自动启动</span><span class="settings-switch"><input type="checkbox" role="switch" aria-label="登录 Windows 后自动启动" name="autostart" checked><span aria-hidden="true"></span></span></label>');
  }
  document.querySelector('#choose-storage').addEventListener('click', async event => {
    const button = event.currentTarget, status = document.querySelector('#storage-status');
    button.disabled = true;
    try {
      const selected = await folderLocationDialog(dataDir || '');
      if (!selected) return;
      const detected = await post('/api/setup/storage/inspect', { path: selected });
      status.textContent = `${detected.existing ? '已发现原有数据' : '将创建数据目录'}：${detected.dataDir}`;
      const missing = detected.missingRoots.length ? `\n有 ${detected.missingRoots.length} 个原共享目录暂时不可访问，恢复后请检查盘符。` : '';
      if (!confirm(`${detected.existing ? '接回原有 HomeNAS 数据，随后使用原账号密码登录。' : '使用此目录保存 HomeNAS 数据。'}\n${detected.dataDir}${missing}`)) return;
      const result = await post('/api/setup/storage/select', { path: selected });
      status.textContent = '数据目录已保存，服务正在重新启动…';
      for (let i = 0; i < 120; i++) {
        await new Promise(resolve => setTimeout(resolve, 500));
        try {
          const current = await api('/api/setup/status');
          if (current.instanceId !== result.instanceId) { location.reload(); return; }
        } catch { /* The launcher is replacing the worker. */ }
      }
      status.textContent = native ? '目录已保存，请稍后刷新，或重新打开 HomeNAS.exe。' : '目录已保存。服务重启时间较长，请稍后刷新；也可重新运行 HomeNAS.cmd start。';
    } catch (error) { status.textContent = error.message; toast(error.message, 'error'); }
    finally { button.disabled = false; }
  });
  bindFolderLocations(document.querySelector('#setup-form'));
  document.querySelector('#setup-form').addEventListener('submit', async event => {
    event.preventDefault(); if (!validateFolderLocations(event.currentTarget)) return; const form = new FormData(event.currentTarget); const button = event.currentTarget.querySelector('[type=submit]'); button.disabled = true;
    try { const data = await post('/api/setup', { ...Object.fromEntries(form), ...(native ? { autostart: event.currentTarget.elements.autostart.checked } : {}) }); state.user = data.user;
      for (let attempt = 0; ; attempt++) {
        try { await loadSystem(); break; }
        catch (error) { if (!native || attempt >= 39) throw error; await new Promise(resolve => setTimeout(resolve, 100)); }
      }
      render(); toast('NAS 已完成初始化'); }
    catch (error) { toast(error.message, 'error'); button.disabled = false; }
  });
}

function renderLogin() {
  pageHost.dispose();
  pages.get('photos').state.photoImages?.clear();
  pages.get('photos').state.photoImages = null;
  app.innerHTML = `<main class="login-page"><form class="login-panel" id="login-form"><div class="auth-brand"><span class="brand-mark">${icon('cloud', 22)}</span><span>HomeNAS</span></div><h1>欢迎回来</h1><p class="muted">登录后访问你的家庭文件与照片。</p><label>账号<input name="username" required autocomplete="username" placeholder="输入账号"></label><label>密码<input name="password" required type="password" autocomplete="current-password" placeholder="输入密码"></label><button class="button button-primary button-block" type="submit">登录 ${icon('arrow', 17)}</button><div class="login-security">${icon('lock', 15)} ${location.protocol === 'https:' ? 'HTTPS 加密连接' : '本地 HTTP 连接'}</div></form></main>`;
  document.querySelector('#login-form').addEventListener('submit', async event => {
    event.preventDefault(); const form = new FormData(event.currentTarget); const button = event.currentTarget.querySelector('button'); button.disabled = true;
    try { const data = await post('/api/auth/login', Object.fromEntries(form)); state.user = data.user; await loadSystem(); render(); }
    catch (error) { toast(error.message, 'error'); button.disabled = false; }
  });
}

async function loadSystem(client = api) {
  state.system = await client('/api/system'); state.roots = state.system.roots;
  state.activeRoot = state.roots.find(root => root.id === state.activeRoot?.id) || state.roots[0] || null;
}

function render() {
  pageHost.dispose();
  if (!state.user) return renderLogin();
  void restoreTransfers().catch(() => {});
  app.innerHTML = `<div class="app-shell ${state.view === 'photos' ? 'photos-mode' : ['files', 'search'].includes(state.view) ? 'files-mode' : ''}"><aside class="sidebar"><div class="sidebar-brand"><span class="brand-mark">${icon('cloud', 22)}</span><span>HomeNAS</span><span class="edition-label">家庭版</span></div><div class="nav-caption">空间</div><nav class="primary-nav">
    ${[...pages.values()].filter(page => page.navigation && (!page.ownerOnly || state.user.role === 'owner')).map(page => navItem(page.id, page.icon, page.label)).join('')}
  </nav><div class="sidebar-bottom"><div class="connection-card"><div class="connection-top"><span class="status-dot"></span><span>${state.system?.relay?.configured ? '中继地址已配置' : '仅本地连接'}</span>${icon('more', 16)}</div><div class="connection-sub">${state.system?.relay?.configured ? esc(new URL(state.system.relay.publicUrl).host) : '外网中继尚未配置'}</div></div><button class="nav-item ${state.view === 'settings' ? 'active' : ''}" data-view="settings">${icon('settings')}<span>设置</span></button><button class="profile-button" id="profile-button"><span class="avatar">${esc(initials(state.user.username))}</span><span class="profile-meta"><b>${esc(state.user.username)}</b><small>${state.user.role === 'owner' ? '所有者' : '家庭成员'}</small></span>${icon('more', 17)}</button></div></aside><main class="main-area"><header class="topbar"><div class="topbar-context"><span>HomeNAS</span>${icon('chevron', 15)}<strong>${viewLabel(state.view)}</strong></div><div class="topbar-actions"><label class="global-search">${icon('search', 17)}<input id="global-search" type="search" placeholder="搜索文件、照片文字或笔记" value="${esc(state.query)}"><kbd>⌘ K</kbd></label><button class="icon-button notification-button" title="通知">${icon('bell')}<i></i></button><span class="topbar-divider"></span><div class="online-label"><span class="status-dot"></span>本机在线</div></div></header><section class="page-content" id="page-content"></section></main></div>`;
  document.querySelectorAll('[data-view]').forEach(button => button.addEventListener('click', () => { state.view = button.dataset.view; render(); }));
  document.querySelector('#profile-button').addEventListener('click', logout);
  const search = document.querySelector('#global-search');
  search.addEventListener('keydown', event => { if (event.key === 'Enter') { state.query = search.value.trim(); state.view = 'search'; render(); } });
  search.addEventListener('input', () => { state.query = search.value; });
  document.querySelector('.notification-button').hidden = state.user.role !== 'owner';
  document.querySelector('.notification-button i').hidden = true;
  document.querySelector('.notification-button').addEventListener('click', () => { state.view = 'activity'; render(); });
  if (state.user.role === 'owner') void api('/api/activity').then(d => {
    const badge = document.querySelector('.notification-button i');
    if (badge) badge.hidden = !d.notifications.some(n => n.unread);
  }).catch(() => {});
  loadView();
}

function navItem(view, symbol, label) { const count = view === 'photos' ? state.system?.photoCount : 0; return `<button class="nav-item ${state.view === view ? 'active' : ''}" data-view="${view}">${icon(symbol)}<span>${label}</span>${count ? `<small class="nav-count">${count > 99 ? '99+' : count}</small>` : ''}</button>`; }
function viewLabel(view) { return pages.get(view)?.label || '首页'; }

async function loadView() {
  const scope = pageHost.begin();
  const container = document.querySelector('#page-content'); if (!container) return;
  try {
    const page = pages.get(state.view) || pages.get('overview');
    await page.mount(container, scope);
  } catch (error) { if (!pageHost.isCurrent(scope) || error.name === 'AbortError') return; container.innerHTML = `<div class="inline-error">${icon('close', 18)} ${esc(error.message)}</div>`; }
}

function logout() { if (confirm(listTransfers().some(t => ['uploading', 'queued'].includes(t.status)) ? '仍有上传任务，退出将暂停这些任务。确定退出？' : '退出当前账号？')) api('/api/auth/logout', { method: 'POST' }).then(() => { resetTransfers(); pageHost.dispose(); state.pendingPhoto = null; state.pendingNoteId = null; state.pendingNoteQuery = ''; state.query = ''; state.user = null; renderLogin(); }).catch(error => toast(error.message, 'error')); }

window.addEventListener('beforeunload', event => { if (listTransfers().some(t => ['uploading', 'queued'].includes(t.status))) { event.preventDefault(); event.returnValue = ''; } });

document.addEventListener('keydown', event => { if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') { event.preventDefault(); document.querySelector('#global-search')?.focus(); } });
boot();
function renderNoRoots(container) {
  container.innerHTML = `<div class="page-heading"><div><span class="eyebrow">我的存储</span><h1>文件</h1></div></div><div class="setup-empty">${empty('folder', '先添加一个共享文件夹', '你可以选择电脑上的任何文件夹，文件会留在原来的位置。')}<button class="button button-primary" data-view="settings">${icon('plus', 16)} 添加文件夹</button></div>`;
  container.querySelector('[data-view]').addEventListener('click', () => { state.view = 'settings'; render(); });
}

