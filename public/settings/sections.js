import { renderNativeSettings } from './native.js';
import { renderComponentSettings } from './components.js';
import { createAppearance } from './appearance.js';
import { createNotesPhotosSettings } from './notes-photos.js';
import { createLocations } from './locations.js';
import { createWebdav } from './webdav.js';
import { renderFrpcSettings } from '../frpc-settings.js';
import { displayPath } from '../core/paths.js';
import { buildBackups } from '../pages/backups.js';
export function createSections(deps) {
const { state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog, renderSettingsSection } = deps;
const renderAppearanceSettings = createAppearance(deps);
const renderNotesPhotosSettings = createNotesPhotosSettings(deps);
const renderLocationSettings = createLocations(deps);
const renderWebdavSettings = createWebdav({ ...deps, grantLabel });
const renderBackups = buildBackups(deps);
async function renderSection(target, section) {
  if (section === 'photo-locations') section = 'storage';
  if (section === 'notes') section = 'locations';
  target.dataset.section = section;
  if (['native', 'network'].includes(section) && state.system?.native) return renderNativeSettings(target, deps, section);
  if (section === 'appearance') return renderAppearanceSettings(target);
  if (section === 'locations') return renderLocationSettings(target);
  if (section === 'photo-ai') return renderPhotoAISettings(target);
  if (section === 'storage') {
    return renderStorageSettings(target);
  }
  if (section === 'family') {
    if (state.user.role !== 'owner') {
      target.innerHTML = `<div class="settings-section-head"><div><h2>家庭成员</h2><p>当前账号：${esc(state.user.username)}。只有所有者可以管理成员账号和目录权限。</p></div></div><button type="button" class="button button-secondary" data-change-password>修改我的密码</button>`;
      target.querySelector('[data-change-password]').addEventListener('click', () => passwordDialog(state.user));
      return;
    }
    const data = await api('/api/users');
    state.people = data.users; state.grants = data.grants;
    if (!target.isConnected || target.dataset.section !== 'family') return;
    target.innerHTML = `<div class="settings-section-head"><div><h2>家庭成员</h2><p>网页与 WebDAV 共用成员账号及文件夹的读取、写入和删除权限。</p></div><button class="button button-primary" id="add-user">${icon('plus', 16)} 添加成员</button></div><div class="members-table"><div class="members-head"><span>账号</span><span>指定文件夹与权限</span><span>身份</span><span></span></div>${state.people.map(person => `<div class="member-row"><span class="member-identity"><span class="avatar ${person.role === 'owner' ? 'avatar-owner' : ''}">${esc(initials(person.username))}</span><b>${esc(person.username)}</b></span><div class="member-access">${person.role === 'owner' ? '<span class="access-chip">全部目录 · 全部权限</span>' : `${state.grants.filter(grant => grant.user_id === person.id).map(grant => `<span class="access-chip">${esc(state.roots.find(root => root.id === grant.root_id)?.name || '')} · ${grantLabel(grant)}</span>`).join('') || '<span class="muted">未指定文件夹</span>'}<button type="button" class="text-button" data-edit-access="${person.id}">${icon('folder', 14)} 设置文件夹</button>`}</div><span class="role-pill">${person.role === 'owner' ? '所有者' : '家庭成员'}</span><span>${person.role === 'member' ? `<button class="icon-button danger-button" data-delete-user="${person.id}" title="删除成员">${icon('trash', 16)}</button>` : ''}</span></div>`).join('')}</div>`;
    target.querySelector('#add-user').addEventListener('click', () => memberDialog(target));
    target.querySelectorAll('.member-identity').forEach((identity, index) => {
      const person = state.people[index], self = person.id === state.user.id;
      const account = document.createElement('span');
      account.className = 'member-account';
      account.append(identity.querySelector('b'));
      const button = document.createElement('button');
      button.type = 'button'; button.className = 'text-button';
      button.dataset.changePassword = person.id;
      button.textContent = self ? '修改密码' : '重置密码';
      button.addEventListener('click', () => passwordDialog(person));
      account.append(button); identity.append(account);
    });
    target.querySelectorAll('[data-edit-access]').forEach(button => button.addEventListener('click', () => memberDialog(target, state.people.find(person => person.id === Number(button.dataset.editAccess)))));
    target.querySelectorAll('[data-delete-user]').forEach(button => button.addEventListener('click', async () => {
      const person = state.people.find(row => row.id === Number(button.dataset.deleteUser));
      if (!await confirmDialog('删除家庭成员', `确定移除账号“${person.username}”吗？`)) return;
      try {
        await api(`/api/users/${person.id}`, { method: 'DELETE' });
        if (target.isConnected && target.dataset.section === 'family') await renderSettingsSection(target, 'family');
        toast('成员账号已删除');
      } catch (error) { toast(error.message, 'error'); }
    }));
  }
  if (section === 'webdav') return renderWebdavSettings(target);
  if (section === 'connectivity') return renderFrpcSettings(target, { api, post, toast, icon, esc, loadSystem, scope, native: state.system?.native, owner: state.user.role === 'owner', relay: state.system?.relay });
  if (section === 'about') {
  target.innerHTML = `<div class="settings-section-head"><div><h2>关于 HomeNAS</h2><p>轻量的 Windows 家庭私有云</p></div><span class="version-pill">版本 0.1.2</span></div><div class="about-list"><div><span>服务状态</span><b><i class="status-dot"></i> 正常运行</b></div><div><span>运行时间</span><b>${Math.floor((state.system?.uptimeSeconds || 0) / 3600)} 小时 ${Math.floor(((state.system?.uptimeSeconds || 0) % 3600) / 60)} 分钟</b></div><div><span>当前账号</span><b>${esc(state.user.username)} · ${state.user.role === 'owner' ? '所有者' : '家庭成员'}</b></div><div><span>存储</span><b>${state.roots.length} 个共享文件夹</b></div><div><span>照片索引</span><b>${state.system?.photoCount || 0} 张</b></div><div><span>项目地址</span><b class="about-project-links"><a class="about-project-link" href="https://github.com/xxiyj/homenas" target="_blank" rel="noopener noreferrer">GitHub</a><a class="about-project-link" href="https://gitee.com/capitalist/homenas" target="_blank" rel="noopener noreferrer">Gitee</a></b></div></div><div class="about-footer">原始文件保存在你选择的磁盘目录中。</div>`;
  }
  if (section === 'backups') return renderBackups(target);
}

async function renderPhotoAISettings(target) {
  const [settings, status] = await Promise.all([api('/api/settings/photo-ai'), api('/api/photo-ai/status')]);
  if (!target.isConnected || target.dataset.section !== 'photo-ai') return;
  const toggle = (key, label, checked) => `<label class="settings-row"><span class="settings-row-main"><b>${label}</b></span><span class="settings-switch"><input type="checkbox" role="switch" aria-label="${label}" data-ai-setting="${key}" ${checked ? 'checked' : ''}><span aria-hidden="true"></span></span></label>`;
  target.innerHTML = `<div class="settings-section-head"><div><h2>照片 AI</h2><p>分析在本机进行，原图不会上传或修改。关闭后照片索引和普通相册仍可用。</p></div><span class="version-pill">${esc(settings.modelVersion)}</span></div><div class="settings-list">${toggle('enabled', '启用照片 AI', settings.enabled)}${toggle('paused', '暂停 AI 队列', settings.paused)}${toggle('face', '人物识别', settings.face)}${toggle('ocr', 'OCR 文字识别', settings.ocr)}${toggle('labels', '场景与物体标签', settings.labels)}</div><div class="settings-note">队列 ${status.queue.active} 处理中，${status.queue.waiting} 等待中；${status.counts.map(row => `${row.status} ${row.count}`).join('，') || '尚未开始分析'}。</div><div class="config-actions"><button class="button button-secondary" id="ai-reindex">${icon('refresh', 16)} 重新分析全部照片</button><button class="button button-secondary danger-button" id="ai-clear-faces">清除人脸特征</button></div>`;
  if (state.system?.native) {
    const host = document.createElement('div');
    target.querySelector('.settings-section-head').after(host);
    await renderComponentSettings(host, 'ai', deps);
    if (scope.signal.aborted || !target.isConnected) return;
  }
  const qualityRow = document.createElement('label');
  qualityRow.className = 'settings-row ai-quality-row';
  qualityRow.innerHTML = `<span class="settings-row-main"><b>识别精度</b><small>精细模式适合小字、长截图和多人合照，处理时间更长。</small></span><select id="ai-quality" aria-label="识别精度"><option value="accurate">精细（推荐）</option><option value="fast">快速</option></select>`;
  target.querySelector('.settings-list').append(qualityRow);
  const quality = qualityRow.querySelector('select');
  quality.value = settings.quality || 'accurate';
  quality.addEventListener('change', async () => {
    quality.disabled = true;
    try { await api('/api/settings/photo-ai', { method: 'PUT', body: JSON.stringify({ quality: quality.value }) }); settings.quality = quality.value; toast('识别精度已保存'); }
    catch (error) { quality.value = settings.quality || 'accurate'; toast(error.message, 'error'); }
    finally { quality.disabled = false; }
  });
  const statusNote = target.querySelector('.settings-note');
  statusNote.setAttribute('role', 'status');
  statusNote.classList.add('photo-ai-status-note');
  let statusTimer;
  const alive = () => !scope.signal.aborted && statusNote.isConnected;
  const showStatus = data => {
    if (!alive()) return;
    const counts = Object.fromEntries(data.counts.map(row => [row.status, row.count]));
    const message = !data.config.enabled ? '照片 AI 未启用。' : data.config.paused ? '分析已暂停。' : '';
    statusNote.replaceChildren(document.createTextNode(`${message}处理中 ${data.queue.active}，等待 ${data.queue.waiting}，完成 ${counts.complete || 0}，失败 ${counts.failed || 0}。重新分析会保留手动确认的人物归属。`));
    if (data.currentTask?.path) {
      const current = document.createElement('div');
      current.className = 'ai-status-detail';
      current.textContent = `正在分析：${data.currentTask.path}`;
      statusNote.append(current);
    }
    for (const row of data.recentErrors || []) {
      const error = document.createElement('div');
      error.className = 'ai-status-detail';
      error.textContent = `${row.path}：${row.error || '分析失败，可重新分析重试'}`;
      statusNote.append(error);
    }
  };
  const refreshStatus = async () => {
    if (!alive()) return;
    try { showStatus(await api('/api/photo-ai/status')); }
    catch (error) { if (alive()) statusNote.textContent = `读取分析状态失败：${error.message}`; }
    if (alive()) statusTimer = setTimeout(refreshStatus, 3000);
  };
  showStatus(status);
  statusTimer = setTimeout(refreshStatus, 3000);
  scope.onDispose(() => clearTimeout(statusTimer));
  target.querySelectorAll('[data-ai-setting]').forEach(input => input.addEventListener('change', async () => {
    const key = input.dataset.aiSetting, checked = input.checked;
    const hadFocus = document.activeElement === input;
    input.disabled = true;
    try { await api('/api/settings/photo-ai', { method: 'PUT', body: JSON.stringify({ [key]: checked }) }); settings[key] = checked; toast('照片 AI 设置已保存'); }
    catch (error) { input.checked = settings[key]; if (!scope.signal.aborted) toast(error.message, 'error'); }
    finally {
      input.disabled = false;
      if (hadFocus && !scope.signal.aborted && input.isConnected && document.activeElement === document.body) input.focus();
    }
  }));
  target.querySelector('#ai-reindex').addEventListener('click', async () => { try { const result = await post('/api/photo-ai/reindex', {}); toast(`已加入 ${result.queued} 张照片`); } catch (error) { toast(error.message, 'error'); } });
  target.querySelector('#ai-clear-faces').addEventListener('click', async () => { if (!await confirmDialog('清除人脸特征', '这会删除人物识别结果和人物名称，但不会删除照片。')) return; try { await post('/api/settings/photo-ai/clear-faces', {}); toast('人脸特征已清除'); } catch (error) { toast(error.message, 'error'); } });
}

async function addRoot() {
  const selected = await folderLocationDialog('', { multiple: true });
  if (!selected?.length) return;
  try {
    await post('/api/roots/batch', { folders: selected.map(rootPath => ({ rootPath })) });
    await loadSystem();
    toast(`已添加 ${selected.length} 个共享文件夹，可在下方“照片来源文件夹”中勾选`);
    const target = document.querySelector('#settings-content');
    if (target?.dataset.section === 'storage') await renderSettingsSection(target, 'storage');
  }
  catch (error) { toast(error.message, 'error'); }
}

function grantLabel(grant) {
  return ['读取', grant.can_write && '写入', grant.can_delete && '删除'].filter(Boolean).join(' / ');
}

function folderPermissionTags(grant) {
  return `<div class="member-folder-permissions" role="group" aria-label="文件夹权限">${[['read', '读取', Boolean(grant)], ['write', '写入', Boolean(grant?.can_write)], ['delete', '删除', Boolean(grant?.can_delete)]].map(([key, label, checked]) => `<button type="button" class="permission-tag" data-folder-${key} aria-pressed="${checked}" ${key !== 'read' && !grant ? 'disabled' : ''}>${label}</button>`).join('')}</div>`;
}

function syncFolderPermissions(row, allowed, canWrite = false, canDelete = false) {
  row.querySelector('[data-folder-allowed]').checked = allowed;
  row.classList.toggle('folder-selected', allowed);
  for (const [key, checked] of [['read', allowed], ['write', allowed && canWrite], ['delete', allowed && canDelete]]) {
    const button = row.querySelector(`[data-folder-${key}]`);
    button.setAttribute('aria-pressed', String(checked));
    button.disabled = key !== 'read' && !allowed;
  }
}

function folderPermissionValues(row) {
  return { rootId: Number(row.dataset.rootId), allowed: row.querySelector('[data-folder-allowed]').checked,
    canWrite: row.querySelector('[data-folder-write]').getAttribute('aria-pressed') === 'true',
    canDelete: row.querySelector('[data-folder-delete]').getAttribute('aria-pressed') === 'true' };
}

function bindFolderPermissions(container, onChange = () => {}) {
  container.querySelectorAll('[data-root-id], [data-root-path]').forEach(row => {
    if (row.dataset.permissionsBound) return;
    row.dataset.permissionsBound = 'true';
    const allowed = row.querySelector('[data-folder-allowed]');
    allowed.addEventListener('change', () => {
      syncFolderPermissions(row, allowed.checked);
      onChange(row);
    });
    row.querySelectorAll('.permission-tag').forEach(button => button.addEventListener('click', () => {
      if (button.hasAttribute('data-folder-read')) syncFolderPermissions(row, !allowed.checked);
      else button.setAttribute('aria-pressed', String(button.getAttribute('aria-pressed') !== 'true'));
      onChange(row);
    }));
  });
}

async function renderStorageSettings(target) {
  const owner = state.user.role === 'owner';
  if (owner) {
    const data = await api('/api/users');
    if (!target.isConnected || target.dataset.section !== 'storage') return;
    state.people = data.users; state.grants = data.grants;
  }
  const members = state.people.filter(person => person.role === 'member');
  const person = owner && members.find(member => member.id === state.storageMemberId);
  if (person) state.storageMemberId = person.id;
  target.innerHTML = `<div class="settings-section-head"><div><h2>共享文件夹</h2><p>可一次添加多个位置，文件保留在原始磁盘。</p></div>${owner ? `<button class="button button-primary" id="add-root">${icon('plus', 16)} 添加文件夹（可多选）</button>` : ''}</div>${owner ? `<div class="storage-access-toolbar">${members.length ? `<label>设置成员权限 <select id="storage-member"><option value="" ${person ? '' : 'selected'}>请选择家庭成员</option>${members.map(member => `<option value="${member.id}" ${member.id === person?.id ? 'selected' : ''}>${esc(member.username)}</option>`).join('')}</select></label><button type="button" class="button button-secondary" id="choose-member-folders" ${person ? '' : 'disabled'}>${icon('folder', 16)} 选择文件夹（可多选）</button><p>先选择家庭成员，再在左侧勾选文件夹、右侧点击标签开关权限。绿色表示开启，更改自动保存。</p>` : '<p class="muted">添加家庭成员后，可在这里勾选文件夹并切换成员权限。</p><button type="button" class="button button-secondary" id="create-storage-member">添加家庭成员</button>'}</div>` : ''}<div class="settings-list">${state.roots.length ? state.roots.map(root => {
    const grant = person && state.grants.find(item => item.user_id === person.id && item.root_id === root.id);
    return `<div class="settings-row storage-folder-row ${grant ? 'folder-selected' : ''}" ${person ? `data-root-id="${root.id}"` : ''}>${person ? `<label class="storage-folder-choice"><input type="checkbox" data-folder-allowed aria-label="向 ${esc(person.username)} 共享 ${esc(root.name)}" ${grant ? 'checked' : ''}><span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(root.name)}</b><small>${esc(displayPath(root.path || ''))}</small></span></label>` : `<span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(root.name)}</b><small>${esc(displayPath(root.path || ''))}</small></span>`}${person ? folderPermissionTags(grant) : `<span class="permission-pill">${grantLabel({ can_write: root.canWrite, can_delete: root.canDelete })}</span>`}${owner ? `<button type="button" class="icon-button danger-button" data-remove-root="${root.id}" title="移除目录">${icon('trash', 16)}</button>` : ''}</div>`;
  }).join('') : empty('folder', '还没有共享文件夹', '添加一个本机目录作为家庭空间。')}</div><div class="settings-note">${icon('shield', 16)} 移除共享仅会从 HomeNAS 中取消访问，不会删除原始文件。</div>`;
  target.querySelector('#add-root')?.addEventListener('click', addRoot);
  target.querySelector('#storage-member')?.addEventListener('change', event => { state.storageMemberId = Number(event.target.value); renderSettingsSection(target, 'storage').catch(error => toast(error.message, 'error')); });
  target.querySelector('#choose-member-folders')?.addEventListener('click', () => memberDialog(target, person));
  target.querySelector('#create-storage-member')?.addEventListener('click', () => memberDialog(target));
  bindFolderPermissions(target, async row => {
    const rootId = Number(row.dataset.rootId);
    const previous = state.grants.find(grant => grant.user_id === person.id && grant.root_id === rootId);
    const body = folderPermissionValues(row);
    const controls = new Map([...target.querySelectorAll('input, button, select')].map(control => [control, control.disabled]));
    controls.forEach((disabled, control) => { control.disabled = true; });
    row.setAttribute('aria-busy', 'true');
    try {
      await api(`/api/users/${person.id}/access`, { method: 'PUT', body: JSON.stringify(body) });
      state.grants = state.grants.filter(grant => grant.user_id !== person.id || grant.root_id !== rootId);
      if (body.allowed) state.grants.push({ user_id: person.id, root_id: rootId, can_write: Number(body.canWrite), can_delete: Number(body.canDelete) });
      toast('成员文件夹权限已保存');
    } catch (error) {
      syncFolderPermissions(row, Boolean(previous), Boolean(previous?.can_write), Boolean(previous?.can_delete));
      toast(error.message, 'error');
    } finally {
      controls.forEach((disabled, control) => { control.disabled = disabled; });
      const values = folderPermissionValues(row);
      syncFolderPermissions(row, values.allowed, values.canWrite, values.canDelete);
      row.removeAttribute('aria-busy');
    }
  });
  let removingRoot = false;
  target.querySelectorAll('[data-remove-root]').forEach(button => button.addEventListener('click', async () => {
    if (removingRoot) return;
    const root = state.roots.find(item => item.id === Number(button.dataset.removeRoot));
    if (!root) return;
    removingRoot = true;
    const controls = new Map([...target.querySelectorAll('input, button, select')].map(control => [control, control.disabled]));
    const previous = button.innerHTML;
    let removed = false;
    try {
      if (!await confirmDialog('移除共享文件夹', `从 HomeNAS 移除“${root.name}”？原始文件不会被删除。`)) return;
      controls.forEach((disabled, control) => { control.disabled = true; });
      button.textContent = '正在移除…';
      button.setAttribute('aria-busy', 'true');
      await api(`/api/roots/${root.id}`, { method: 'DELETE' });
      removed = true;
      state.roots = state.roots.filter(item => item.id !== root.id);
      state.grants = state.grants.filter(grant => grant.root_id !== root.id);
      if (state.activeRoot?.id === root.id) state.activeRoot = state.roots[0] || null;
      button.closest('.storage-folder-row').remove();
      await loadSystem();
      toast('共享文件夹已移除');
      if (target.isConnected && target.dataset.section === 'storage' && !scope.signal.aborted) await renderSettingsSection(target, 'storage');
    } catch (error) {
      if (!scope.signal.aborted) toast(removed ? '共享文件夹已移除，刷新列表失败，请刷新页面' : error.message, 'error');
    } finally {
      removingRoot = false;
      controls.forEach((disabled, control) => { control.disabled = disabled; });
      button.innerHTML = previous;
      button.removeAttribute('aria-busy');
    }
  }));
  if (owner) {
    await Promise.all(['photo-locations'].map(async section => {
      const host = document.createElement('section');
      host.className = 'storage-location-section';
      host.id = `storage-${section}`;
      target.append(host);
      try {
        await renderNotesPhotosSettings(host, section, {
          onSaved: async ({ addedRoots }) => {
            if (addedRoots && target.isConnected && target.dataset.section === 'storage') await renderSettingsSection(target, 'storage');
          }
        });
      } catch (error) {
        if (!scope.signal.aborted) host.innerHTML = empty('folder', section === 'notes' ? '无法读取记事本保存位置' : '无法读取照片来源文件夹', error.message);
      }
    }));
  }
}

function passwordDialog(person) {
  const self = person.id === state.user.id;
  dialog.className = 'form-dialog';
  dialog.innerHTML = `<form id="password-form"><button class="dialog-close" type="button" data-cancel aria-label="关闭">${icon('close', 19)}</button><span class="eyebrow">账号安全</span><h2>${self ? '修改密码' : '重置密码'} · ${esc(person.username)}</h2><p class="dialog-message">${self ? '保存后，其他设备需要重新登录。当前设备保持登录。' : '重置后，该成员需要使用新密码重新登录。'}网页和 WebDAV 共用此密码。</p><input type="hidden" name="username" autocomplete="username" value="${esc(person.username)}">${self ? '<label>当前密码<input name="currentPassword" type="password" required autocomplete="current-password" autofocus></label>' : ''}<label>新密码<input name="newPassword" type="password" required minlength="10" autocomplete="new-password" placeholder="至少 10 位，最多 72 字节" ${self ? '' : 'autofocus'}></label><label>确认新密码<input name="confirmPassword" type="password" required minlength="10" autocomplete="new-password" placeholder="再次输入新密码"></label><p class="member-form-error" role="alert" hidden></p><div class="dialog-actions"><button class="button button-secondary" type="button" data-cancel>取消</button><button class="button button-primary" type="submit">${self ? '保存密码' : '重置密码'}</button></div></form>`;
  const form = dialog.querySelector('form'), errorLabel = form.querySelector('[role=alert]');
  let saving = false;
  const preventCancel = event => { if (saving) event.preventDefault(); };
  dialog.addEventListener('cancel', preventCancel);
  dialog.addEventListener('close', () => {
    dialog.removeEventListener('cancel', preventCancel);
    form.reset();
  }, { once: true });
  form.querySelectorAll('[data-cancel]').forEach(button => button.addEventListener('click', () => dialog.close()));
  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (saving) return;
    const newPassword = form.elements.newPassword.value;
    errorLabel.hidden = true;
    if (newPassword !== form.elements.confirmPassword.value) {
      errorLabel.textContent = '两次输入的新密码不一致'; errorLabel.hidden = false;
      form.elements.confirmPassword.focus(); return;
    }
    if ([...newPassword].length < 10 || new TextEncoder().encode(newPassword).length > 72) {
      errorLabel.textContent = '密码至少 10 位且不超过 72 字节'; errorLabel.hidden = false; return;
    }
    const body = { newPassword, ...(self ? { currentPassword: form.elements.currentPassword.value } : {}) };
    saving = true;
    form.querySelectorAll('input, button').forEach(control => { control.disabled = true; });
    try {
      if (self) await post('/api/auth/password', body);
      else await api(`/api/users/${person.id}/password`, { method: 'PUT', body: JSON.stringify(body) });
      saving = false; dialog.close();
      toast(self ? '密码已修改，其他设备请重新登录' : '成员密码已重置，请使用新密码登录');
    } catch (error) {
      errorLabel.textContent = error.message; errorLabel.hidden = false;
    } finally {
      saving = false;
      form.querySelectorAll('input, button').forEach(control => { control.disabled = false; });
    }
  });
  dialog.returnValue = ''; dialog.showModal();
}

function memberDialog(target, person = null) {
  const grants = person ? state.grants.filter(grant => grant.user_id === person.id) : [];
  dialog.className = 'form-dialog member-dialog';
  dialog.innerHTML = `<form><button class="dialog-close" type="button" data-cancel aria-label="关闭">${icon('close', 19)}</button><span class="eyebrow">家庭成员</span><h2>${person ? `设置文件夹 · ${esc(person.username)}` : '添加家庭成员'}</h2>${person ? '' : '<label>账号<input name="username" required minlength="2" maxlength="32" autocomplete="off" placeholder="例如：family"></label><label>初始密码（至少 10 位）<input name="password" type="password" required minlength="10" autocomplete="new-password" placeholder="设置登录密码"></label>'}<fieldset class="member-folder-fieldset"><legend>指定文件夹（可多选）</legend><p class="dialog-message">左侧勾选多个文件夹，右侧点击标签开关权限。选中后默认读取，权限适用于所有子目录。</p><div class="member-folder-toolbar"><span data-folder-count aria-live="polite"></span><button type="button" class="text-button" data-select-all>全选文件夹</button><button type="button" class="text-button" data-clear-folders>清空选择</button></div><div class="member-folder-list">${state.roots.map(root => {
    const grant = grants.find(row => row.root_id === root.id);
    return `<div class="member-folder-option ${grant ? 'folder-selected' : ''}" data-root-id="${root.id}"><label class="member-folder-choice"><input type="checkbox" data-folder-allowed aria-label="选择 ${esc(root.name)}" ${grant ? 'checked' : ''}><span>${icon('folder', 16)} <span>${esc(root.name)}${root.path ? `<small>${esc(displayPath(root.path))}</small>` : ''}</span></span></label>${folderPermissionTags(grant)}</div>`;
  }).join('') || '<p class="muted">还没有共享文件夹，请先在“存储目录”中添加。</p>'}</div></fieldset><p class="member-form-error" role="alert" hidden></p><div class="dialog-actions"><button class="button button-secondary" type="button" data-cancel>取消</button><button class="button button-primary" type="submit">${person ? '保存权限' : '创建成员'}</button></div></form>`;
  const form = dialog.querySelector('form');
  const folderList = form.querySelector('.member-folder-list');
  const chooseFolders = document.createElement('button');
  chooseFolders.type = 'button';
  chooseFolders.className = 'button button-secondary member-choose-folders';
  chooseFolders.dataset.chooseMemberLocations = '';
  chooseFolders.innerHTML = `${icon('folder', 16)} 选择新文件夹 / 子文件夹（可多选）`;
  form.querySelector('.member-folder-toolbar').before(chooseFolders);
  form.querySelector('.dialog-message').textContent = '可浏览并多选新的文件夹或子文件夹，也可勾选已有共享目录。每项独立设置权限，默认只读，点击保存后生效。';
  if (!state.roots.length) folderList.innerHTML = '<p class="muted" data-folder-empty>点击上方按钮选择要共享的文件夹或子文件夹。</p>';
  let saving = false;
  const preventCancel = event => { if (saving) event.preventDefault(); };
  dialog.addEventListener('cancel', preventCancel);
  dialog.addEventListener('close', () => dialog.removeEventListener('cancel', preventCancel), { once: true });
  dialog.querySelectorAll('[data-cancel]').forEach(button => button.addEventListener('click', () => dialog.close()));
  const updateCount = () => {
    form.querySelector('[data-folder-count]').textContent = `已选择 ${form.querySelectorAll('[data-folder-allowed]:checked').length} / ${form.querySelectorAll('[data-folder-allowed]').length} 个文件夹`;
  };
  const pathKey = raw => { const value = displayPath(raw); return /^(?:[a-z]:[\\/]|\\\\)/i.test(value) ? value.replaceAll('\\', '/').replace(/\/+$/, '').toLowerCase() : value.replace(/\/+$/, ''); };
  chooseFolders.addEventListener('click', async () => {
    const selected = await folderLocationDialog('', { multiple: true });
    if (!selected?.length || !dialog.open) return;
    for (const rootPath of selected) {
      const existing = state.roots.find(root => root.path && pathKey(root.path) === pathKey(rootPath));
      let row = existing ? folderList.querySelector(`[data-root-id="${existing.id}"]`) : [...folderList.querySelectorAll('[data-root-path]')].find(item => pathKey(item.dataset.rootPath) === pathKey(rootPath));
      if (row) {
        const values = folderPermissionValues(row);
        syncFolderPermissions(row, true, values.canWrite, values.canDelete);
      } else {
        folderList.querySelector('[data-folder-empty]')?.remove();
        const name = rootPath.split(/[\\/]/).filter(Boolean).at(-1) || rootPath;
        folderList.insertAdjacentHTML('beforeend', `<div class="member-folder-option folder-selected" data-root-path="${esc(rootPath)}"><label class="member-folder-choice"><input type="checkbox" data-folder-allowed aria-label="选择 ${esc(name)}" checked><span>${icon('folder', 16)}<span>${esc(name)}<small>${esc(displayPath(rootPath))}</small></span></span></label>${folderPermissionTags({ can_write: false, can_delete: false })}</div>`);
      }
    }
    bindFolderPermissions(form, updateCount);
    updateCount();
    folderList.lastElementChild?.scrollIntoView({ block: 'nearest' });
  });
  bindFolderPermissions(form, updateCount);
  form.querySelector('[data-select-all]').addEventListener('click', () => {
    form.querySelectorAll('[data-root-id], [data-root-path]').forEach(row => {
      const values = folderPermissionValues(row);
      syncFolderPermissions(row, true, values.canWrite, values.canDelete);
    });
    updateCount();
  });
  form.querySelector('[data-clear-folders]').addEventListener('click', () => {
    form.querySelectorAll('[data-root-id], [data-root-path]').forEach(row => syncFolderPermissions(row, false));
    updateCount();
  });
  updateCount();
  form.addEventListener('submit', async event => {
    event.preventDefault();
    if (saving) return;
    const selectedRows = [...form.querySelectorAll('[data-root-id], [data-root-path]')].filter(row => row.querySelector('[data-folder-allowed]').checked);
    const credentials = person ? {} : { username: form.elements.username.value.trim(), password: form.elements.password.value };
    const errorLabel = form.querySelector('.member-form-error');
    errorLabel.hidden = true;
    saving = true;
    const controls = new Map([...form.querySelectorAll('input, button')].map(control => [control, control.disabled]));
    controls.forEach((disabled, control) => { control.disabled = true; });
    let addedFolders = false;
    try {
      const newRows = selectedRows.filter(row => row.hasAttribute('data-root-path'));
      if (newRows.length) {
        const data = await post('/api/roots/batch', { folders: newRows.map(row => ({ rootPath: row.dataset.rootPath })) });
        data.roots.forEach((root, index) => {
          state.roots.push(root);
          newRows[index].dataset.rootId = root.id;
          delete newRows[index].dataset.rootPath;
        });
        addedFolders = true;
      }
      const selected = selectedRows.map(row => { const { rootId, canWrite, canDelete } = folderPermissionValues(row); return { rootId, canWrite, canDelete }; });
      const body = { ...credentials, grants: selected };
      if (person) await api(`/api/users/${person.id}/access`, { method: 'PUT', body: JSON.stringify(body) });
      else await post('/api/users', body);
    } catch (error) {
      errorLabel.textContent = addedFolders ? `文件夹已添加，但成员权限未保存：${error.message}。请重试保存。` : error.message; errorLabel.hidden = false;
      saving = false;
      controls.forEach((disabled, control) => { control.disabled = disabled; });
      return;
    }
    saving = false; dialog.close();
    toast(person ? '文件夹权限已保存' : '成员账号和文件夹权限已创建');
    if (target.isConnected && ['family', 'storage'].includes(target.dataset.section)) {
      try { await renderSettingsSection(target, target.dataset.section); }
      catch (error) { toast(`成员已保存，列表更新失败：${error.message}`, 'error'); }
    }
  });
  dialog.returnValue = ''; dialog.showModal();
}


return renderSection;
}
