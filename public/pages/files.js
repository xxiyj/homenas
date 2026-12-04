import { uploadFile, subscribeTransfers } from '../core/transfers.js';

export function buildFiles({ state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog }) {
async function renderFiles(container) {
  if (!state.roots.length) return renderNoRoots(container);
  if (!state.activeRoot) state.activeRoot = state.roots[0];
  const result = await api(`/api/files?rootId=${state.activeRoot.id}&path=${encodeURIComponent(state.folder)}&page=${state.filePage || 0}&limit=200&q=${encodeURIComponent(state.fileFilter || '')}&sort=${encodeURIComponent(state.fileSort || 'name')}&direction=${state.fileSortDirection === -1 ? 'desc' : 'asc'}`); state.files = result.items;
  if (result.indexing && state.files.some(item => item.type === 'folder')) {
    const refreshTimer = setTimeout(() => loadView(), 10000);
    scope.onDispose(() => clearTimeout(refreshTimer));
  }
  const crumbs = state.folder.split('/').filter(Boolean);
  let ordered = [...state.files]; const sort = state.fileSort || 'name'; const direction = state.fileSortDirection || 1;
  container.innerHTML = `<div class="page-heading compact"><div><div class="eyebrow">我的存储</div><h1>文件</h1><p class="muted">浏览、筛选和批量管理共享文件。</p></div><div class="heading-actions"><button class="button button-secondary" id="manage-shares">分享管理</button><button class="button button-secondary" id="open-recycle">回收站</button>${state.activeRoot.canWrite ? `<button class="button button-secondary" id="new-folder">${icon('plus', 16)} 新建文件夹</button><button type="button" class="button button-secondary upload-button" id="choose-directory">上传文件夹</button><button type="button" class="button button-primary upload-button" id="choose-files">${icon('upload', 16)} 上传文件</button><input id="upload-directory" type="file" webkitdirectory multiple hidden><input id="upload-input" type="file" multiple hidden>` : `<span class="permission-pill">${state.activeRoot.canDelete ? '读取 / 删除' : '只读访问'}</span>`}</div></div><div class="file-toolbar"><div class="root-select-wrap">${icon('folder', 16)}<select id="root-select">${state.roots.map(root => `<option value="${root.id}" ${root.id === state.activeRoot.id ? 'selected' : ''}>${esc(root.name)}</option>`).join('')}</select>${icon('down', 15)}</div><div class="breadcrumbs"><button class="crumb-home" data-index="-1">${esc(state.activeRoot.name)}</button>${crumbs.map((crumb, index) => `${icon('chevron', 13)}<button class="crumb" data-index="${index}">${esc(crumb)}</button>`).join('')}</div><div class="toolbar-spacer"></div><label class="table-search">${icon('search', 16)}<input id="file-filter" placeholder="筛选当前文件夹"></label>${state.activeRoot.canDelete ? '<button class="button button-secondary" id="bulk-delete" hidden>移入回收站（<span id="selected-count">0</span>）</button>' : ''}<button class="button button-secondary" id="bulk-download" hidden>打包下载（<span id="download-count">0</span>）</button></div><div class="file-table-wrap"><table class="file-table"><thead><tr><th class="select-column"><input id="select-all" type="checkbox" aria-label="全选当前页"></th><th class="name-column"><button class="sort-button" data-sort="name">名称 ${sort === 'name' ? (direction === 1 ? '↑' : '↓') : ''}</button></th><th><button class="sort-button" data-sort="size">大小 ${sort === 'size' ? (direction === 1 ? '↑' : '↓') : ''}</button></th><th><button class="sort-button" data-sort="date">修改时间 ${sort === 'date' ? (direction === 1 ? '↑' : '↓') : ''}</button></th><th></th></tr></thead><tbody id="file-rows">${fileRows(ordered, state.activeRoot.canWrite, state.activeRoot.canDelete)}</tbody></table>${state.files.length ? '' : empty('folder', '这里还没有文件', '上传文件，或选择另一个共享文件夹。')}</div><div class="file-footer"><span>${result.total} 个项目${result.indexing ? ' · 正在同步文件夹大小' : ''}</span><div class="file-pagination"><button class="text-button" id="files-prev" ${result.page ? '' : 'disabled'}>上一页</button><span>${result.page + 1} / ${Math.max(1, Math.ceil(result.total / 200))}</span><button class="text-button" id="files-next" ${(result.page + 1) * 200 < result.total ? '' : 'disabled'}>下一页</button></div><span class="secure-note">${icon('shield', 14)} 仅限授权访问</span></div>${state.activeRoot.canWrite ? '<div class="drop-upload-overlay" aria-hidden="true"><div><strong>拖放文件或文件夹以上传</strong><span>文件夹层级会保留</span></div></div>' : ''}`;
  container.querySelector('#root-select').addEventListener('change', event => { state.activeRoot = state.roots.find(root => root.id === Number(event.target.value)); state.filePage = 0; state.folder = ''; state.fileFilter = ''; loadView(); });
  container.querySelectorAll('[data-index]').forEach(button => button.addEventListener('click', () => { const index = Number(button.dataset.index); state.filePage = 0; state.folder = index < 0 ? '' : crumbs.slice(0, index + 1).join('/'); state.fileFilter = ''; loadView(); }));
  container.querySelector('#files-prev').addEventListener('click', () => { state.filePage = Math.max(0, (state.filePage || 0) - 1); loadView(); });
  container.querySelector('#files-next').addEventListener('click', () => { state.filePage = (state.filePage || 0) + 1; loadView(); });
  const filter = container.querySelector('#file-filter'); filter.value = state.fileFilter || '';
  let debounce;
  scope.onDispose(() => clearTimeout(debounce));
  filter.addEventListener('input', event => { clearTimeout(debounce); state.fileFilter = event.target.value; debounce = setTimeout(() => { state.filePage = 0; loadView(); }, 250); });
  const fileInput = container.querySelector('#upload-input'), directoryInput = container.querySelector('#upload-directory');
  container.querySelector('#choose-files')?.addEventListener('click', () => fileInput?.click());
  container.querySelector('#choose-directory')?.addEventListener('click', () => directoryInput?.click());
  fileInput?.addEventListener('change', uploadFiles);
  directoryInput?.addEventListener('change', uploadFiles);
  if (state.activeRoot.canWrite) bindFileDrop(container, scope);
  container.querySelectorAll('[data-sort]').forEach(button => button.addEventListener('click', () => { const key = button.dataset.sort; state.fileSortDirection = state.fileSort === key ? -(state.fileSortDirection || 1) : 1; state.fileSort = key; state.filePage = 0; loadView(); }));
  const bulkDelete = container.querySelector('#bulk-delete'), bulkDownload = container.querySelector('#bulk-download');
  const updateSelection = () => { const all = [...container.querySelectorAll('.file-select')]; const checked = [...container.querySelectorAll('.file-select:checked')], count = checked.length, downloadable = checked.length; if (bulkDelete) { bulkDelete.hidden = !count; container.querySelector('#selected-count').textContent = count; } container.querySelector('#select-all').checked = !!all.length && count === all.length; container.querySelector('#select-all').indeterminate = count > 0 && count < all.length; bulkDownload.hidden = !downloadable; container.querySelector('#download-count').textContent = downloadable; };
  container.querySelectorAll('.file-select').forEach(box => box.addEventListener('change', updateSelection));
  container.querySelector('#select-all').addEventListener('change', event => { container.querySelectorAll('.file-select').forEach(box => { box.checked = event.target.checked; }); updateSelection(); });
  bulkDelete?.addEventListener('click', async () => { const paths = [...container.querySelectorAll('.file-select:checked')].map(box => box.value); if (!paths.length || !await confirmDialog('批量移入回收站', `将所选 ${paths.length} 个项目移入回收站？`)) return; let ok = 0; for (const path of paths) { try { await api(`/api/files/${state.activeRoot.id}/item?path=${encodeURIComponent(path)}`, { method: 'DELETE' }); ok++; } catch (error) { toast(`${path}: ${error.message}`, 'error'); } } toast(`已移入回收站 ${ok} 项`); loadView(); });
  bulkDownload.addEventListener('click', () => { const paths = [...container.querySelectorAll('.file-select:checked')].map(box => box.value); if (!paths.length) return; const link=document.createElement('a');link.href=`/api/files/${state.activeRoot.id}/archive?paths=${encodeURIComponent(JSON.stringify(paths))}`;link.download='HomeNAS-下载.zip';link.click();toast('正在生成 ZIP，文件较多时请稍候'); });
  container.querySelector('#new-folder')?.addEventListener('click', createFolder);
  container.querySelector('#manage-shares').addEventListener('click', manageShares);
  container.querySelector('#open-recycle').addEventListener('click', openRecycle);
  bindFileRows(container);
  let known = null, reloadTimer;
  const rootId = state.activeRoot.id, folder = state.folder;
  const unsubscribe = subscribeTransfers(items => {
    const completed = items.filter(item => item.status === 'complete').map(item => item.id);
    if (known && items.some(item => item.status === 'complete' && !known.has(item.id) && item.rootId === rootId && item.folder === folder)) {
      clearTimeout(reloadTimer); reloadTimer = setTimeout(() => loadView(), 350);
    }
    known = new Set(completed);
  });
  scope.onDispose(() => { unsubscribe(); clearTimeout(reloadTimer); });
}

function fileRows(items, canWrite = false, canDelete = false) {
  return items.map(item => `<tr data-file-path="${esc(item.path)}" data-file-type="${item.type}"><td class="select-column"><input class="file-select" type="checkbox" value="${esc(item.path)}" aria-label="选择 ${esc(item.name)}"></td><td><div class="file-name-cell"><span class="file-type-icon ${item.type === 'folder' ? 'folder' : fileTone(item.extension)}">${icon(item.type === 'folder' ? 'folder' : 'file', 18)}</span><span><b>${esc(item.name)}</b>${item.type === 'file' ? `<small>${esc((item.extension || '文件').toUpperCase())}</small>` : ''}</span></div></td><td>${fmtSize(item.size)}</td><td>${fmtDate(item.modifiedAt)}</td><td><div class="row-actions"><button class="icon-button" data-action="share" title="分享">${icon('share', 16)}</button>${canWrite && canDelete ? `<button class="icon-button" data-action="rename" title="重命名">${icon('edit', 16)}</button>` : ''}${canDelete ? `<button class="icon-button danger-button" data-action="delete" title="删除">${icon('trash', 16)}</button>` : ''}<button class="icon-button" data-action="more" title="更多操作">${icon('more', 16)}</button></div></td></tr>`).join('');
}
function fileTone(ext) { return ({ pdf: 'red', jpg: 'violet', jpeg: 'violet', png: 'violet', mp4: 'blue', mp3: 'orange', zip: 'slate', docx: 'blue', xlsx: 'green' })[ext] || 'slate'; }

function bindFileRows(container) {
  container.querySelectorAll('#file-rows tr').forEach(row => {
    row.querySelector('.file-name-cell').addEventListener('dblclick', () => { if (row.dataset.fileType === 'folder') { state.filePage = 0; state.folder = row.dataset.filePath; state.fileFilter = ''; loadView(); } else downloadFile(row.dataset.filePath); });
    row.querySelectorAll('[data-action]').forEach(button => button.addEventListener('click', () => handleFileAction(button.dataset.action, row.dataset.filePath, row.dataset.fileType)));
  });
}

async function uploadFiles(event) {
  const files = [...(event.currentTarget.files || [])];
  event.currentTarget.value = '';
  enqueueFiles(files.map(file => ({ file, relativePath: file.webkitRelativePath || file.name })));
}

function enqueueFiles(entries) {
  if (!entries.length) return;
  const rootId = state.activeRoot.id, folder = state.folder;
  for (const { file, relativePath } of entries) uploadFile({ file, rootId, folder, relativePath });
  toast(`已加入 ${entries.length} 个上传任务，可在首页查看进度`);
}

function bindFileDrop(container, pageScope) {
  const overlay = container.querySelector('.drop-upload-overlay');
  let depth = 0;
  const hasFiles = event => [...(event.dataTransfer?.types || [])].includes('Files');
  const onEnter = event => { if (!hasFiles(event)) return; event.preventDefault(); depth++; overlay?.classList.add('visible'); };
  const onOver = event => { if (!hasFiles(event)) return; event.preventDefault(); if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy'; };
  const onLeave = event => { if (!hasFiles(event)) return; event.preventDefault(); depth = Math.max(0, depth - 1); if (!depth) overlay?.classList.remove('visible'); };
  const onDrop = async event => {
    if (!hasFiles(event)) return;
    event.preventDefault(); event.stopPropagation(); depth = 0; overlay?.classList.remove('visible');
    try {
      const items = [...(event.dataTransfer.items || [])];
      let entries = [];
      if (items.some(item => typeof item.webkitGetAsEntry === 'function')) {
        for (const item of items) {
          const entry = item.webkitGetAsEntry?.();
          if (entry) entries.push(...await readDroppedEntry(entry));
        }
      }
      if (!entries.length) entries = [...(event.dataTransfer.files || [])].map(file => ({ file, relativePath: file.name }));
      if (!entries.length) toast('没有读取到可上传的文件', 'error');
      else enqueueFiles(entries);
    } catch (error) { toast(`读取拖入内容失败：${error.message}`, 'error'); }
  };
  container.addEventListener('dragenter', onEnter);
  container.addEventListener('dragover', onOver);
  container.addEventListener('dragleave', onLeave);
  container.addEventListener('drop', onDrop);
  pageScope.onDispose(() => {
    container.removeEventListener('dragenter', onEnter);
    container.removeEventListener('dragover', onOver);
    container.removeEventListener('dragleave', onLeave);
    container.removeEventListener('drop', onDrop);
  });
}

async function readDroppedEntry(entry) {
  if (entry.isFile) {
    const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
    return [{ file, relativePath: entry.fullPath.replace(/^\/+/, '') || file.name }];
  }
  if (!entry.isDirectory) return [];
  const reader = entry.createReader(), children = [];
  while (true) {
    const batch = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
    if (!batch.length) break;
    children.push(...batch);
  }
  const nested = await Promise.all(children.map(readDroppedEntry));
  return nested.flat();
}

async function createFolder() {
  const name = await promptDialog('新建文件夹', '输入文件夹名称'); if (!name) return;
  try { await api(`/api/files/${state.activeRoot.id}/mkdir`, { method: 'POST', body: JSON.stringify({ path: state.folder, name }) }); toast('文件夹已创建'); loadView(); }
  catch (error) { toast(error.message, 'error'); }
}

async function handleFileAction(action, relative, type) {
  if (action === 'share') {
    const options=await formDialog(type === 'folder' ? '分享文件夹（ZIP 下载）' : '创建分享', [
      {name:'hours',label:'有效期（小时，1 至 720）',type:'number',placeholder:'默认 24 小时'},
      {name:'code',label:'提取码（可选，6 至 64 字节）',placeholder:'建议使用英文字母和数字；留空直接下载'},
      {name:'maxVisits',label:'最多下载请求数（0 表示不限）',type:'number',placeholder:'默认不限'}
    ]);if(!options)return;
    try { const result = await post('/api/shares', { rootId: state.activeRoot.id, path: relative, hours: options.hours ? Number(options.hours) : 24, code:options.code, maxVisits:options.maxVisits ? Number(options.maxVisits) : 0 }); await showShare(result.url, result.expiresAt, options.code); }
    catch (error) { toast(error.message, 'error'); }
  }
  if (action === 'rename') {
    const name = await promptDialog('重命名', '输入新的名称', relative.split('/').at(-1)); if (!name) return;
    try { await api(`/api/files/${state.activeRoot.id}/rename`, { method: 'PATCH', body: JSON.stringify({ path: relative, name }) }); toast('名称已更新'); loadView(); }
    catch (error) { toast(error.message, 'error'); }
  }
  if (action === 'delete') {
    if (!await confirmDialog('删除项目', `确定删除“${relative.split('/').at(-1)}”吗？项目会移入回收站，可从文件页恢复。`)) return;
    try { await api(`/api/files/${state.activeRoot.id}/item?path=${encodeURIComponent(relative)}`, { method: 'DELETE' }); toast('已移入回收站'); loadView(); }
    catch (error) { toast(error.message, 'error'); }
  }
  if (action === 'more') await openMoreMenu(relative, type);
}

async function manageShares() {
  try {
    const { items } = await api('/api/shares');
    if (!items.length) return toast('还没有分享链接');
    const selected = await menuDialog('选择要撤销的分享', items.map(item => `${item.path} · ${item.expiresAt > Date.now() ? '有效至' : '已过期'} ${fmtDate(item.expiresAt)} · ${item.policy?.protected ? '需提取码 · ' : ''}${item.policy?.visits || 0}/${item.policy?.maxVisits || '不限'} 次请求${item.policy?.lastAccess ? ' · 最近 '+fmtDate(item.policy.lastAccess) : ''}`));
    if (selected < 0) return;
    const item = items[selected];
    if (!await confirmDialog('撤销分享', `撤销“${item.path}”的分享链接？原链接会立即失效。`)) return;
    await api(`/api/shares/${encodeURIComponent(item.id)}`, { method: 'DELETE' });
    toast('分享已撤销');
  } catch (error) { toast(error.message, 'error'); }
}

async function openRecycle() {
  try {
    const { items } = await api('/api/recycle');
    if (!items.length) return toast('回收站为空');
    const selected = await menuDialog('选择要恢复的项目', items.map(item => `${item.path} · ${fmtDate(item.deletedAt)}`));
    if (selected < 0) return;
    const item = items[selected];
    if (!await confirmDialog('恢复项目', `将“${item.path}”恢复到原目录？原路径已有文件时会保留现有文件。`)) return;
    await post(`/api/recycle/${encodeURIComponent(item.id)}/restore`, { rootId: item.rootId });
    toast('项目已恢复'); loadView();
  } catch (error) { toast(error.message, 'error'); }
}

async function downloadFile(relative) { window.location.href = `/api/files/${state.activeRoot.id}/download?path=${encodeURIComponent(relative)}`; }

async function openMoreMenu(relative, type) {
  const actions = [{ label: '复制路径', fn: () => navigator.clipboard.writeText(relative).then(() => toast('路径已复制')) }];
  if (type === 'folder') actions.push({ label:'收藏文件夹', fn:async()=>{ await post('/api/bookmarks',{rootId:state.activeRoot.id,path:relative});toast('已添加到首页的收藏文件夹'); } });
  if (type === 'file') actions.unshift({ label: '下载到本机', fn: () => downloadFile(relative) });
  if (type === 'file' && /\.(png|jpe?g|gif|webp|bmp|pdf|mp4|webm|mp3|wav|ogg|txt|log|csv)$/i.test(relative)) actions.push({ label: '预览', fn: () => previewFile(relative) });
  if (state.roots.some(root => root.canWrite)) actions.push({ label: '复制到…', fn: () => relocate(relative, false) });
  if (state.activeRoot.canWrite && state.activeRoot.canDelete && state.roots.some(root => root.canWrite)) actions.push({ label: '移动到…', fn: () => relocate(relative, true) });
  if (type === 'file') actions.splice(1, 0, { label: '生成分享链接', fn: () => handleFileAction('share', relative, type) });
  const selected = await menuDialog('更多操作', actions.map(action => action.label));
  if (selected >= 0) { try { await actions[selected].fn(); } catch (error) { toast(error.message, 'error'); } }
}

async function relocate(relative, moving) {
  const sourceId = state.activeRoot.id, roots = state.roots.filter(root => root.canWrite);
  const choice = await menuDialog(moving ? '选择移动到的共享目录' : '选择复制到的共享目录', roots.map(root => root.name));
  if (choice < 0 || scope.signal.aborted) return;
  const target = roots[choice];
  let folder = '';
  while (!scope.signal.aborted) {
    const data = await api(`/api/files?rootId=${target.id}&path=${encodeURIComponent(folder)}&page=0&limit=200`);
    const folders = data.items.filter(item => item.type === 'folder');
    const options = ['放入当前文件夹', ...(folder ? ['返回上一级'] : []), ...folders.map(item => `文件夹：${item.name}`)];
    if (data.total > 200) options.push('输入其他子文件夹路径…');
    const index = await menuDialog(`${target.name}${folder ? ` / ${folder}` : ''}`, options);
    if (index < 0 || scope.signal.aborted) return;
    if (index === 0) break;
    if (folder && index === 1) { folder = folder.split('/').slice(0, -1).join('/'); continue; }
    const next = folders[index - (folder ? 2 : 1)];
    if (next) folder = next.path;
    else { const input = await promptDialog('目标文件夹', '输入共享目录内的相对路径', folder); if (!input) return; folder = input; }
  }
  if (scope.signal.aborted) return;
  const name = await promptDialog(moving ? '移动项目' : '复制项目', '目标名称；已有同名项目时不会覆盖', relative.split('/').at(-1));
  if (!name || scope.signal.aborted) return;
  toast(moving ? '正在移动，请等待完成' : '正在复制，请等待完成');
  const result = await post(`/api/files/${sourceId}/${moving ? 'move' : 'copy'}`, { path: relative, targetRootId: target.id, targetPath: [folder, name].filter(Boolean).join('/') });
  toast(result.sourceRetained ? '目标已复制成功，原项目未能移入回收站，请检查后处理' : moving ? '已移动，原项目可从回收站恢复' : '复制完成');
  loadView();
}

function previewFile(relative) {
  const url = `/api/files/${state.activeRoot.id}/preview?path=${encodeURIComponent(relative)}`;
  const preview = document.createElement('dialog');
  preview.className = 'file-preview-dialog';
  preview.innerHTML = `<button class="dialog-close" title="关闭" aria-label="关闭">${icon('close', 19)}</button><h2>${esc(relative.split('/').at(-1))}</h2><iframe title="文件预览" sandbox src="${esc(url)}"></iframe>`;
  preview.querySelector('button').addEventListener('click', () => preview.close());
  preview.addEventListener('close', () => preview.remove(), { once: true });
  scope.onDispose(() => preview.remove());
  document.body.append(preview);
  preview.showModal();
}

return renderFiles;
}
