export function buildCloud({ api, post, icon, esc, fmtSize, toast }) {
  return async root => {
    root.innerHTML = `<div class="page-heading compact"><div><span class="eyebrow">云端存储</span><h1>网盘</h1><p class="muted">浏览夸克网盘内容并管理文件。</p></div><div class="heading-actions"><span id="quark-state" role="status"></span><button class="button button-primary" id="quark-connect">${icon('cloud', 17)} 连接夸克</button></div></div>
      <section class="feature-panel cloud-browser"><div class="cloud-toolbar"><div class="cloud-toolbar-main"><div class="cloud-location"><div class="cloud-breadcrumbs" id="quark-path"></div></div><div class="field-row"><button class="button button-secondary" id="quark-up" disabled>${icon('arrow', 15)} 返回上级</button><button class="button button-secondary" id="quark-refresh" title="刷新目录" aria-label="刷新目录">${icon('refresh', 15)} 刷新</button><button class="button button-secondary" id="quark-folder">${icon('plus', 15)} 新建目录</button><a class="button button-secondary" href="https://pan.quark.cn" target="_blank" rel="noopener">打开夸克网盘</a></div></div></div><div class="section-heading"><div><h2>文件与文件夹</h2><p id="quark-directory-status" class="muted" role="status">连接后加载当前目录</p></div><form id="quark-search" class="field-row cloud-search"><input name="keyword" required minlength="2" maxlength="50" placeholder="搜索网盘文件"><button class="button button-secondary" type="submit">搜索</button></form></div><div class="cloud-table-wrap"><table class="file-table cloud-file-table"><thead><tr><th class="select-column"><input id="quark-select-all" type="checkbox" aria-label="全选当前目录"></th><th class="name-column">名称</th><th>大小</th><th>位置</th><th></th></tr></thead><tbody id="quark-files"><tr><td colspan="5" class="cloud-empty">连接夸克后会显示网盘内容。</td></tr></tbody></table></div><div class="cloud-selection" id="quark-selection" hidden><span><b id="quark-selected-count">0</b> 项已选</span><button class="button button-secondary" id="quark-move">${icon('folder', 15)} 移动到…</button><button class="button button-danger" id="quark-delete-selected">${icon('trash', 15)} 删除所选</button><button class="text-button" id="quark-clear-selection">取消选择</button></div><div id="quark-results" class="cloud-search-results" aria-live="polite"></div></section>
      <details class="feature-panel cloud-auth"><summary><span>授权与连接设置</span><span id="quark-auth-summary" class="muted">非官方夸克接口</span></summary><div class="cloud-auth-body"><p class="muted">通过夸克网页授权，不需要提供账号密码。非官方接口可能随夸克服务调整。</p><form id="quark-code-form" class="field-row"><input name="code" autocomplete="off" maxlength="256" placeholder="粘贴夸克页面显示的 AAC 授权码"><button class="button button-secondary" type="submit">提交授权码</button><button class="button button-secondary" id="quark-disconnect" type="button" disabled>断开连接</button></form></div></details><p id="quark-notice" class="muted" role="status"></p>
      <dialog id="quark-move-dialog" class="form-dialog cloud-move-dialog"><form method="dialog"><div class="dialog-header"><div><span class="eyebrow">整理文件</span><h2>移动到目录</h2></div><button class="icon-button" value="cancel" aria-label="关闭">${icon('close', 16)}</button></div><p id="quark-move-path" class="muted"></p><div id="quark-target-folders" class="cloud-target-list"></div><div class="dialog-actions"><button class="button button-secondary" id="quark-target-up" type="button" disabled>返回上级</button><button class="button button-secondary" value="cancel">取消</button><button class="button button-primary" id="quark-move-confirm" type="button" disabled>移动到此目录</button></div></form></dialog>`;

    const $ = selector => root.querySelector(selector);
    const state = $('#quark-state'), notice = $('#quark-notice'), connect = $('#quark-connect');
    const rows = $('#quark-files'), status = $('#quark-directory-status'), pathLabel = $('#quark-path');
    const up = $('#quark-up'), refreshButton = $('#quark-refresh'), folderButton = $('#quark-folder');
    const selectedPanel = $('#quark-selection'), selectedCount = $('#quark-selected-count'), selectAll = $('#quark-select-all');
    const moveDialog = $('#quark-move-dialog'), movePath = $('#quark-move-path'), targetList = $('#quark-target-folders');
    let authorizationResolved = false, navigationBusy = false, lastLoadError = '', path = [{ fid: '0', name: '夸克网盘' }], items = [], loadSequence = 0;
    let targetPath = [{ fid: '0', name: '夸克网盘' }], moveTarget = null;
    const current = () => path[path.length - 1];
    const currentFids = () => [...rows.querySelectorAll('.cloud-file-select:checked')].map(input => input.value);

    function updateSelection() {
      const all = [...rows.querySelectorAll('.cloud-file-select')], selected = currentFids();
      selectedPanel.hidden = !selected.length;
      selectedCount.textContent = selected.length;
      selectAll.checked = all.length > 0 && selected.length === all.length;
      selectAll.indeterminate = selected.length > 0 && selected.length < all.length;
    }
    function renderPath() {
      pathLabel.innerHTML = path.map((entry, index) => `<button class="text-button" data-crumb="${index}">${esc(entry.name)}</button>`).join(`<span class="cloud-crumb-separator">${icon('chevron', 13)}</span>`);
      up.disabled = path.length < 2;
    }
    function renderItems(nextItems) {
      items = nextItems;
      if (!items.length) {
        rows.innerHTML = '<tr><td colspan="5" class="cloud-empty">当前目录为空。</td></tr>';
        updateSelection();
        return;
      }
      rows.innerHTML = items.map((item, index) => `<tr data-cloud-index="${index}"><td class="select-column"><input class="cloud-file-select" type="checkbox" value="${esc(item.fid)}" aria-label="选择 ${esc(item.name)}"></td><td><div class="file-name-cell"><span class="file-type-icon ${item.type === 'folder' ? 'folder' : 'slate'}">${icon(item.type === 'folder' ? 'folder' : 'file', 18)}</span><span>${item.type === 'folder' ? `<button type="button" class="text-button cloud-folder-name" data-open-name="${index}">${esc(item.name)}</button>` : `<b>${esc(item.name)}</b>`}<small>${item.type === 'folder' ? '文件夹' : '文件'}</small></span></div></td><td>${item.type === 'folder' ? '—' : fmtSize(item.size || 0)}</td><td class="cloud-path-cell">${esc(item.path || '')}</td><td><div class="cloud-row-actions">${item.type === 'folder' ? `<button type="button" class="icon-button" data-open="${index}" title="打开文件夹" aria-label="打开 ${esc(item.name)}">${icon('chevron', 16)}</button>` : `<a class="icon-button" href="/api/cloud/download?fid=${encodeURIComponent(item.fid)}" title="下载 ${esc(item.name)}" aria-label="下载 ${esc(item.name)}">${icon('download', 16)}</a>`}<button type="button" class="icon-button danger-button" data-delete="${index}" title="删除 ${esc(item.name)}" aria-label="删除 ${esc(item.name)}">${icon('trash', 16)}</button></div></td></tr>`).join('');
      rows.querySelectorAll('.cloud-file-select').forEach(input => input.addEventListener('change', updateSelection));
      rows.querySelectorAll('[data-open]').forEach(button => button.addEventListener('click', () => {
        const item = items[Number(button.dataset.open)];
        enterFolder(item);
      }));
      rows.querySelectorAll('[data-delete]').forEach(button => button.addEventListener('click', async () => {
        const item = items[Number(button.dataset.delete)];
        if (!item || !confirm(`确定删除“${item.name}”吗？此操作会从夸克网盘删除该项目。`)) return;
        button.disabled = true;
        try {
          const result = await post('/api/cloud/delete', { fid: item.fid });
          toast(result.missing ? `“${item.name}”已不存在，已刷新列表` : `已删除“${item.name}”`);
          await loadFiles();
        } catch (error) {
          button.disabled = false;
          toast(error.message, 'error');
        }
      }));
      rows.querySelectorAll('[data-open-name]').forEach(button => button.addEventListener('click', () => {
        enterFolder(items[Number(button.dataset.openName)]);
      }));
      rows.querySelectorAll('tr[data-cloud-index]').forEach(row => row.addEventListener('dblclick', event => {
        if (event.target.closest('button,input')) return;
        const item = items[Number(row.dataset.cloudIndex)];
        if (item.type === 'folder') enterFolder(item);
      }));
      updateSelection();
    }
    async function loadFiles() {
      const sequence = ++loadSequence, parentFid = current().fid;
      lastLoadError = '';
      renderPath(); selectAll.checked = false; selectAll.indeterminate = false;
      status.textContent = '正在加载目录…';
      rows.innerHTML = '<tr><td colspan="5" class="cloud-empty">正在读取夸克网盘…</td></tr>';
      try {
        const result = await post('/api/cloud/list', { pdirFid: parentFid });
        if (sequence !== loadSequence) return;
        const nextItems = result.items || [];
        renderItems(nextItems);
        status.textContent = `${nextItems.length} 个项目 · ${current().name}`;
        notice.textContent = '';
        return true;
      } catch (error) {
        if (sequence !== loadSequence) return;
        lastLoadError = error.message;
        items = [];
        rows.innerHTML = `<tr><td colspan="5" class="cloud-empty cloud-error">${esc(error.message)} <button class="text-button" id="quark-retry">重试</button></td></tr>`;
        rows.querySelector('#quark-retry').onclick = loadFiles;
        status.textContent = '目录加载失败';
        return false;
      }
    }
    async function enterFolder(item) {
      if (navigationBusy || item.type !== 'folder' || !item.fid) return;
      navigationBusy = true;
      path.push({ fid: item.fid, name: item.name });
      try {
        if (!await loadFiles()) {
          const reason = lastLoadError || '夸克没有返回子目录内容';
          path.pop();
          await loadFiles();
          notice.textContent = `无法打开文件夹“${item.name}”：${reason}`;
          toast(notice.textContent, 'error');
        }
      } finally { navigationBusy = false; }
    }
    async function refresh() {
      const data = await api('/api/cloud');
      state.textContent = data.connected ? `已连接${data.account ? ` · ${esc(data.account)}` : ''}` : '尚未连接';
      connect.innerHTML = `${icon('cloud', 17)} ${data.connected ? '重新授权' : '连接夸克'}`;
      $('#quark-disconnect').disabled = !data.connected;
      refreshButton.disabled = !data.connected; folderButton.disabled = !data.connected;
      $('#quark-auth-summary').textContent = data.connected ? '已连接' : '非官方夸克接口';
      if (data.connected) { await loadFiles(); }
      else {
        ++loadSequence; items = []; path = [{ fid: '0', name: '夸克网盘' }]; renderPath();
        space.hidden = true;
        rows.innerHTML = '<tr><td colspan="5" class="cloud-empty">连接夸克后会显示网盘内容。</td></tr>';
        status.textContent = '连接后加载当前目录';
      }
    }
    async function loadTargetFolders() {
      const target = targetPath[targetPath.length - 1];
      movePath.textContent = targetPath.map(item => item.name).join(' / ');
      $('#quark-target-up').disabled = targetPath.length < 2;
      $('#quark-move-confirm').disabled = !moveTarget || moveTarget.fid !== target.fid;
      targetList.innerHTML = '<p class="muted">正在读取目录…</p>';
      try {
        const result = await post('/api/cloud/list', { pdirFid: target.fid });
        const folders = (result.items || []).filter(item => item.type === 'folder');
        targetList.innerHTML = `<button class="cloud-target-current ${moveTarget?.fid === target.fid ? 'selected' : ''}" type="button" data-select-target="current">${icon('check', 15)} 选择“${esc(target.name)}”作为目标</button>${folders.map((item, index) => `<button class="cloud-target-folder" type="button" data-target-folder="${index}">${icon('folder', 16)}<span>${esc(item.name)}</span>${icon('chevron', 14)}</button>`).join('') || '<p class="muted">此目录下没有子文件夹。</p>'}`;
        targetList.querySelector('[data-select-target]').onclick = () => { moveTarget = target; loadTargetFolders(); };
        targetList.querySelectorAll('[data-target-folder]').forEach(button => button.onclick = () => {
          const item = folders[Number(button.dataset.targetFolder)];
          targetPath.push({ fid: item.fid, name: item.name }); loadTargetFolders();
        });
      } catch (error) { targetList.innerHTML = `<p class="cloud-error">${esc(error.message)}</p>`; }
    }

    connect.onclick = async () => {
      connect.disabled = true;
      try {
        const { url } = await post('/api/cloud/connect', {});
        window.open(url, '_blank', 'noopener'); authorizationResolved = false;
        notice.textContent = '请在新窗口完成夸克授权；页面显示 AAC 授权码时，粘贴到“授权与连接设置”提交。';
        for (let i = 0; i < 100; i++) {
          await new Promise(resolve => setTimeout(resolve, 3000));
          if (authorizationResolved) return;
          const result = await post('/api/cloud/poll', {});
          if (result.authorized) { notice.textContent = '夸克网盘已连接。'; await refresh(); return; }
        }
        notice.textContent = '尚未收到授权结果，可完成授权后重新连接。';
      } catch (error) { notice.textContent = error.message; toast(error.message, 'error'); }
      finally { connect.disabled = false; }
    };
    $('#quark-code-form').onsubmit = async event => {
      event.preventDefault(); const form = event.currentTarget, button = event.submitter, code = form.elements.code.value.trim();
      if (!code) return;
      button.disabled = true;
      try {
        const result = await post('/api/cloud/code', { code });
        if (result.authorized) { authorizationResolved = true; form.reset(); notice.textContent = '夸克网盘已连接。'; await refresh(); }
      } catch (error) { notice.textContent = error.message; toast(error.message, 'error'); }
      finally { button.disabled = false; }
    };
    $('#quark-disconnect').onclick = async event => {
      event.currentTarget.disabled = true;
      try { await api('/api/cloud/connect', { method: 'DELETE' }); await refresh(); notice.textContent = '已断开夸克连接。'; }
      catch (error) { notice.textContent = error.message; }
    };
    refreshButton.onclick = loadFiles;
    up.onclick = () => { if (path.length > 1) { path.pop(); loadFiles(); } };
    pathLabel.onclick = event => {
      const button = event.target.closest('[data-crumb]');
      if (!button) return;
      path = path.slice(0, Number(button.dataset.crumb) + 1); loadFiles();
    };
    selectAll.onchange = event => { rows.querySelectorAll('.cloud-file-select').forEach(input => { input.checked = event.target.checked; }); updateSelection(); };
    $('#quark-clear-selection').onclick = () => { rows.querySelectorAll('.cloud-file-select').forEach(input => { input.checked = false; }); updateSelection(); };
    $('#quark-delete-selected').onclick = async event => {
      const fids = currentFids();
      if (!fids.length) return;
      const names = items.filter(item => fids.includes(item.fid)).map(item => item.name);
      const preview = names.slice(0, 3).join('、') + (names.length > 3 ? ` 等 ${names.length} 项` : '');
      if (!confirm(`确定删除选中的 ${fids.length} 项吗？${preview}\n此操作会从夸克网盘删除这些项目。`)) return;
      const button = event.currentTarget;
      button.disabled = true;
      try {
        const result = await post('/api/cloud/delete', { fids });
        toast(result.missing ? `已删除 ${result.deleted} 项，${result.missing} 项已不存在` : `已删除 ${result.deleted} 项`);
        await loadFiles();
      } catch (error) {
        toast(error.message, 'error');
      } finally {
        button.disabled = false;
      }
    };
    folderButton.onclick = async event => {
      const name = prompt(`在“${current().name}”中新建的文件夹名称`);
      if (!name?.trim()) return;
      const button = event.currentTarget, folderName = name.trim(), parentFid = current().fid;
      button.disabled = true;
      try {
        const result = await post('/api/cloud/folder', { name: folderName, pdirFid: parentFid });
        let loaded = await loadFiles();
        for (const delay of [300, 700]) {
          if (loaded && items.some(item => item.type === 'folder' && (item.fid === result.folder?.fid || item.name === folderName))) break;
          await new Promise(resolve => setTimeout(resolve, delay));
          loaded = await loadFiles();
        }
        const visible = loaded && items.some(item => item.type === 'folder' && (item.fid === result.folder?.fid || item.name === folderName));
        if (visible) toast('文件夹已创建并显示在当前目录');
        else toast('创建请求已提交，但当前目录暂未显示该文件夹，请刷新后重试', 'error');
      }
      catch (error) { toast(error.message, 'error'); }
      finally { button.disabled = false; }
    };
    $('#quark-move').onclick = async () => {
      if (!currentFids().length) return;
      targetPath = [{ fid: '0', name: '夸克网盘' }]; moveTarget = null;
      await loadTargetFolders(); moveDialog.showModal();
    };
    $('#quark-target-up').onclick = () => { if (targetPath.length > 1) { targetPath.pop(); loadTargetFolders(); } };
    $('#quark-move-confirm').onclick = async event => {
      const fids = currentFids();
      if (!fids.length || !moveTarget) return;
      event.currentTarget.disabled = true;
      try {
        const result = await post('/api/cloud/move', { fids, targetFid: moveTarget.fid });
        moveDialog.close(); toast(`已移动 ${result.moved} 项`); await loadFiles();
      } catch (error) { toast(error.message, 'error'); }
      finally { event.currentTarget.disabled = !moveTarget; }
    };
    $('#quark-search').onsubmit = async event => {
      event.preventDefault(); const button = event.submitter, output = $('#quark-results');
      button.disabled = true; output.innerHTML = '<p class="muted">正在搜索…</p>';
      try {
        const result = await post('/api/cloud/search', { keyword: event.currentTarget.elements.keyword.value.trim() });
        const matches = result.items || [];
        output.innerHTML = matches.length ? `<div class="cloud-search-heading"><b>搜索结果</b><button class="text-button" id="quark-search-clear">清除</button></div>${matches.map(item => `<article class="feature-row"><div><b>${esc(item.filename || '未命名')}</b><small>${String(item.file_type) === '0' ? '文件夹' : '文件'} · ${fmtSize(item.size || 0)} · ${esc(item.full_path || '')}</small></div></article>`).join('')}` : '<p class="muted">没有找到匹配项目。</p>';
        output.querySelector('#quark-search-clear')?.addEventListener('click', () => { output.replaceChildren(); });
      } catch (error) { output.innerHTML = `<p class="cloud-error">${esc(error.message)}</p>`; }
      finally { button.disabled = false; }
    };
    try { await refresh(); }
    catch (error) { state.textContent = '状态读取失败'; notice.textContent = error.message; }
  };
}
