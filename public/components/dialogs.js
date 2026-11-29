import { displayPath } from '../core/paths.js';
export function createDialogs({ dialog, api, scope, icon, esc, fmtDate, toast }) {
function promptDialog(title, placeholder, value = '') {
  return new Promise(resolve => {
    dialog.className = 'form-dialog'; dialog.innerHTML = `<form method="dialog"><button class="dialog-close" value="cancel" formnovalidate>${icon('close', 19)}</button><span class="eyebrow">HomeNAS</span><h2>${esc(title)}</h2><input name="value" value="${esc(value)}" placeholder="${esc(placeholder)}" autofocus><div class="dialog-actions"><button class="button button-secondary" value="cancel" formnovalidate>取消</button><button class="button button-primary" value="ok">确定</button></div></form>`;
    dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.addEventListener('close', () => resolve(dialog.returnValue === 'ok' ? dialog.querySelector('[name=value]')?.value.trim() || '' : ''), { once: true });
    dialog.querySelector('form').addEventListener('submit', event => { if (!event.submitter || event.submitter.value === 'ok') { event.preventDefault(); dialog.close('ok'); } });
  });
}

function confirmDialog(title, message) {
  return new Promise(resolve => {
    dialog.className = 'form-dialog'; dialog.innerHTML = `<form method="dialog"><button class="dialog-close" value="cancel" formnovalidate>${icon('close', 19)}</button><span class="eyebrow">请确认</span><h2>${esc(title)}</h2><p class="dialog-message">${esc(message)}</p><div class="dialog-actions"><button class="button button-secondary" value="cancel" formnovalidate>取消</button><button class="button button-danger" value="ok">确认</button></div></form>`;
    dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.addEventListener('close', () => resolve(dialog.returnValue === 'ok'), { once: true });
  });
}

function folderLocationField(name = 'rootPath') {
  return `<div class="folder-location-field"><span>共享文件夹位置</span><input type="hidden" name="${esc(name)}"><button class="button button-secondary folder-location-button" type="button" data-choose-folder>${icon('folder', 17)}<span data-folder-label>选择位置</span>${icon('chevron', 14)}</button><small class="folder-location-path" data-folder-path>尚未选择文件夹</small></div>`;
}

function bindFolderLocations(container) {
  container.querySelectorAll('[data-choose-folder]').forEach(button => button.addEventListener('click', async () => {
    const field = button.closest('.folder-location-field');
    const input = field.querySelector('input');
    const selected = await folderLocationDialog(input.value);
    if (!selected) return;
    input.value = selected;
    field.querySelector('[data-folder-label]').textContent = '更改位置';
    const pathLabel = field.querySelector('[data-folder-path]');
    pathLabel.textContent = displayPath(selected);
    pathLabel.title = displayPath(selected);
    button.focus();
  }));
}

function validateFolderLocations(form) {
  const missing = [...form.querySelectorAll('.folder-location-field')].find(field => !field.querySelector('input').value);
  if (!missing) return true;
  toast('请先选择共享文件夹位置', 'error');
  missing.querySelector('button').focus();
  return false;
}

function folderLocationDialog(initialPath = '', { multiple = false } = {}) {
  return new Promise(resolve => {
    // A separate dialog preserves the setup/add-folder form beneath the picker.
    const picker = document.createElement('dialog');
    picker.className = 'form-dialog folder-picker-dialog';
    picker.setAttribute('aria-labelledby', 'folder-picker-title');
    picker.innerHTML = `<button class="dialog-close" type="button" aria-label="关闭">${icon('close', 19)}</button><span class="eyebrow">NAS 主机</span><h2 id="folder-picker-title">选择文件夹位置</h2><p class="dialog-message">浏览 NAS 主机的磁盘，打开文件夹后确认选择。</p><div class="folder-picker-toolbar"><button class="button button-secondary" type="button" data-computer>此电脑</button><button class="button button-secondary" type="button" data-parent>上一级</button></div><div class="folder-picker-path" aria-live="polite"></div><div class="folder-picker-list" aria-live="polite"></div><div class="dialog-actions"><button class="button button-secondary" type="button" data-cancel>取消</button><button class="button button-primary" type="button" data-select disabled>选择此文件夹</button></div>`;
    document.body.append(picker);
    const list = picker.querySelector('.folder-picker-list');
    const pathLabel = picker.querySelector('.folder-picker-path');
    const select = picker.querySelector('[data-select]');
    const computer = picker.querySelector('[data-computer]');
    const parent = picker.querySelector('[data-parent]');
    const selections = new Map();
    if (multiple) {
      picker.querySelector('#folder-picker-title').textContent = '选择共享文件夹（可多选）';
      picker.querySelector('.dialog-message').textContent = '勾选多个文件夹；点击文件夹名称可进入子目录。跨目录选择会保留。';
      picker.querySelector('.folder-picker-toolbar').insertAdjacentHTML('afterend', '<div class="folder-picker-selection" aria-live="polite"></div>');
    }
    function updateSelections() {
      if (!multiple) return;
      select.disabled = !selections.size;
      select.textContent = `确认选择（${selections.size}）`;
      const summary = picker.querySelector('.folder-picker-selection');
      summary.innerHTML = [...selections].map(([key, value], index) => `<button type="button" class="folder-selection-chip" data-unselect="${index}" title="移除 ${esc(displayPath(value))}">${esc(displayPath(value))} ${icon('close', 12)}</button>`).join('') || '<span class="muted">尚未选择文件夹</span>';
      summary.querySelectorAll('[data-unselect]').forEach(button => button.addEventListener('click', () => {
        selections.delete([...selections.keys()][Number(button.dataset.unselect)]);
        list.querySelectorAll('[data-pick-path]').forEach(input => { input.checked = selections.has(input.dataset.pickPath); });
        updateSelections();
      }));
    }
    let current = null;
    let selection = null;
    let requestId = 0;
    let browseController;
    scope?.onDispose(() => picker.close());
    async function browse(directory) {
      const id = ++requestId;
      browseController?.abort(); browseController = new AbortController();
      current = null;
      select.disabled = computer.disabled = parent.disabled = true;
      pathLabel.textContent = displayPath(directory) || '此电脑';
      list.innerHTML = '<div class="folder-picker-message" role="status">正在读取文件夹…</div>';
      list.setAttribute('aria-busy', 'true');
      try {
        const data = await api(`/api/host/folders?path=${encodeURIComponent(directory)}`, { signal: browseController.signal });
        if (id !== requestId || !picker.open) return;
        current = data;
        pathLabel.textContent = displayPath(data.path) || '此电脑';
        const pick = folder => `<input type="checkbox" data-pick-path="${esc(folder.path)}" aria-label="选择 ${esc(folder.name)}" ${selections.has(folder.path) ? 'checked' : ''}>`;
        const here = multiple && data.path ? `<label class="folder-picker-current">${pick({ path: data.path, name: '当前文件夹' })}<span>选择当前文件夹</span></label>` : '';
        list.innerHTML = here + (data.folders.length ? data.folders.map((folder, index) => `${multiple ? `<div class="folder-picker-option">${pick(folder)}` : ''}<button class="folder-picker-item" type="button" data-folder-index="${index}">${icon('folder', 20)}<span>${esc(folder.name)}</span>${icon('chevron', 16)}</button>${multiple ? '</div>' : ''}`).join('') : '<div class="folder-picker-message">此文件夹没有子文件夹，可直接选择当前位置。</div>');
        list.querySelectorAll('[data-pick-path]').forEach(input => input.addEventListener('change', () => {
          if (input.checked) selections.set(input.dataset.pickPath, input.dataset.pickPath);
          else selections.delete(input.dataset.pickPath);
          updateSelections();
        }));
        list.querySelectorAll('[data-folder-index]').forEach(button => button.addEventListener('click', () => browse(data.folders[Number(button.dataset.folderIndex)].path)));
        if (multiple) updateSelections();
        else select.disabled = !data.path;
        parent.disabled = data.parent == null;
      } catch (error) {
        if (id !== requestId || !picker.open) return;
        list.innerHTML = `<div class="folder-picker-message" role="alert">${esc(error.message)}<button class="text-button" type="button" data-retry>重试</button></div>`;
        list.querySelector('[data-retry]').addEventListener('click', () => browse(directory));
      } finally {
        if (id === requestId && picker.open) {
          computer.disabled = false;
          list.setAttribute('aria-busy', 'false');
        }
      }
    }
    computer.addEventListener('click', () => browse(''));
    parent.addEventListener('click', () => { if (current?.parent != null) browse(current.parent); });
    select.addEventListener('click', () => {
      if (multiple && selections.size) { selection = [...selections.values()]; picker.close(); }
      else if (!multiple && current?.path) { selection = current.path; picker.close(); }
    });
    picker.querySelector('[data-cancel]').addEventListener('click', () => picker.close());
    picker.querySelector('.dialog-close').addEventListener('click', () => picker.close());
    picker.addEventListener('close', () => { requestId++; browseController?.abort(); picker.remove(); resolve(selection); }, { once: true });
    picker.showModal();
    updateSelections();
    browse(initialPath);
  });
}

function formDialog(title, fields) {
  return new Promise(resolve => {
    dialog.className = 'form-dialog'; dialog.innerHTML = `<form method="dialog"><button class="dialog-close" value="cancel" formnovalidate>${icon('close', 19)}</button><span class="eyebrow">HomeNAS</span><h2>${esc(title)}</h2>${fields.map(field => field.type === 'folder' ? folderLocationField(field.name) : `<label>${esc(field.label)}<input name="${esc(field.name)}" type="${field.type || 'text'}" placeholder="${esc(field.placeholder || '')}" ${field.required ? 'required' : ''}></label>`).join('')}<div class="dialog-actions"><button class="button button-secondary" value="cancel" formnovalidate>取消</button><button class="button button-primary" value="ok">创建</button></div></form>`;
    bindFolderLocations(dialog);
    dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.addEventListener('close', () => resolve(dialog.returnValue === 'ok' ? Object.fromEntries(new FormData(dialog.querySelector('form'))) : null), { once: true });
    dialog.querySelector('form').addEventListener('submit', event => { if (!event.submitter || event.submitter.value === 'ok') { event.preventDefault(); if (validateFolderLocations(event.currentTarget)) dialog.close('ok'); } });
  });
}

async function showShare(url, expiresAt, code = '') {
  dialog.className = 'form-dialog share-dialog'; dialog.innerHTML = `<form method="dialog"><button class="dialog-close" value="cancel" formnovalidate>${icon('close', 19)}</button><span class="eyebrow">文件分享</span><h2>分享链接已生成</h2><p class="dialog-message">链接将在 ${fmtDate(expiresAt)} 后过期。</p>${code ? `<p>提取码：<b>${esc(code)}</b>（请单独告知接收者）</p>` : ''}<div class="share-link"><input id="share-url" readonly value="${esc(url)}"><button class="button button-primary" type="button" id="copy-share">复制</button></div><div class="dialog-actions"><button class="button button-secondary" value="cancel" formnovalidate>完成</button></div></form>`;
  dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.querySelector('#copy-share').addEventListener('click', async () => { await navigator.clipboard.writeText(code ? `${url}\n提取码：${code}` : url); toast('分享信息已复制'); });
}

function menuDialog(title, actions) { return new Promise(resolve => { dialog.className = 'menu-dialog'; dialog.innerHTML = `<form method="dialog"><span class="eyebrow">${esc(title)}</span>${actions.map((action, index) => `<button class="menu-choice" value="${index}">${esc(action)}${icon('chevron', 15)}</button>`).join('')}<button class="dialog-close" value="-1">${icon('close', 19)}</button></form>`; dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.addEventListener('close', () => resolve(dialog.returnValue === '' ? -1 : Number(dialog.returnValue)), { once: true }); }); }

function albumDialog(albums) {
  return new Promise(resolve => {
    dialog.className = 'menu-dialog'; dialog.innerHTML = `<form method="dialog"><span class="eyebrow">选择相册</span>${albums.map(album => `<button class="menu-choice" value="${album.id}">${esc(album.name)}<small>${album.photo_count} 张</small></button>`).join('')}<button class="dialog-close" value="">${icon('close', 19)}</button></form>`;
    dialog.returnValue = ''; if (!dialog.open) dialog.showModal(); dialog.addEventListener('close', () => resolve(Number(dialog.returnValue) || null), { once: true });
  });
}


return { promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog };
}
