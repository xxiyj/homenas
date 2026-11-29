import { displayPath } from '../core/paths.js';
export function createNotesPhotosSettings({ state, api, scope, esc, icon, toast, bindFolderLocations, folderLocationDialog, loadSystem }) {
  return async (target, section, { onSaved } = {}) => {
    if (state.user.role !== 'owner') { target.textContent = '仅所有者可以修改这些设置。'; return; }
    if (section === 'photo-locations') {
      const data = await api('/api/settings/photo-locations');
      const exclusions = state.system?.native ? await api('/api/settings/photo-exclusions') : null;
      if (scope.signal.aborted || !target.isConnected) return;
      target.innerHTML = `<div class="settings-section-head"><div><h2>照片来源文件夹</h2><p>选择要在照片页展示的文件夹，保存后会扫描其中的照片和子文件夹。</p></div></div><form id="photo-locations-form"><button class="button button-secondary" type="button" data-choose-photo-folders>${icon('folder', 17)} 添加照片来源（可多选）</button><p class="muted">可勾选已有共享文件夹，也可添加磁盘上的文件夹或子文件夹。新文件夹将在保存时加入上方共享列表；成员需有读取权限才能查看照片。</p><div class="settings-list" data-photo-folders></div><p class="muted">点击整行勾选或取消，保存后生效。取消勾选会从照片页隐藏该来源，不会删除原始照片；未选择来源时，照片页为空。</p><div class="config-actions"><span data-photo-location-status role="status" aria-live="polite"></span><button class="button button-primary" type="submit">保存照片来源</button></div></form>`;
      const form = target.querySelector('form');
      if (exclusions) {
        const section = document.createElement('section');
        section.className = 'photo-exclusions-section';
        section.innerHTML = `<div class="settings-section-head"><div><h2>排除的文件夹</h2><p>所选文件夹及其子文件夹不会显示在照片中，原文件、收藏和相册记录不会删除。</p></div></div><form id="photo-exclusions-form"><button class="button button-secondary" type="button" data-choose-exclusions>${icon('folder', 17)} 选择文件夹（可多选）</button><div class="photo-exclusion-list" data-exclusion-list></div><div class="config-actions"><span data-exclusion-status role="status" aria-live="polite"></span><button class="button button-primary" type="submit">保存排除文件夹</button></div></form>`;
        target.append(section);
        let names = [...exclusions.folders], paths = [...(exclusions.paths || [])];
        const list = section.querySelector('[data-exclusion-list]');
        const renderExclusions = () => {
          list.innerHTML = [...names.map((name, index) => `<div class="photo-exclusion-row"><span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(name)}</b><small>按名称匹配所有文件夹</small></span><button type="button" class="icon-button danger-button" data-remove-name="${index}" aria-label="移除 ${esc(name)}">${icon('trash', 16)}</button></div>`), ...paths.map((path, index) => `<div class="photo-exclusion-row"><span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(displayPath(path).split(/[\\/]/).filter(Boolean).at(-1) || displayPath(path))}</b><small>${esc(displayPath(path))}</small></span><button type="button" class="icon-button danger-button" data-remove-path="${index}" aria-label="移除 ${esc(displayPath(path))}">${icon('trash', 16)}</button></div>`)].join('') || '<p class="muted">尚未选择排除文件夹。</p>';
        };
        renderExclusions();
        list.addEventListener('click', event => {
          const button = event.target.closest('[data-remove-name], [data-remove-path]');
          if (!button) return;
          if (button.hasAttribute('data-remove-name')) names.splice(Number(button.dataset.removeName), 1);
          else paths.splice(Number(button.dataset.removePath), 1);
          renderExclusions(); section.querySelector('[data-exclusion-status]').textContent = '未保存';
        });
        section.querySelector('[data-choose-exclusions]').addEventListener('click', async () => {
          const selected = await folderLocationDialog('', { multiple: true });
          if (!selected?.length || scope.signal.aborted || !target.isConnected) return;
          for (const path of selected) if (!paths.some(existing => displayPath(existing).replaceAll('\\', '/').toLowerCase() === displayPath(path).replaceAll('\\', '/').toLowerCase())) paths.push(path);
          renderExclusions(); section.querySelector('[data-exclusion-status]').textContent = '未保存';
        });
        section.querySelector('form').addEventListener('submit', async event => {
          event.preventDefault();
          const button = event.currentTarget.querySelector('[type=submit]');
          const status = section.querySelector('[data-exclusion-status]');
          button.disabled = true;
          try {
            const result = await api('/api/settings/photo-exclusions', { method: 'PUT', body: JSON.stringify({ folders: names, paths }) });
            names = result.folders; paths = result.paths; renderExclusions();
            status.textContent = '已保存，照片正在后台更新';
            toast('排除文件夹已保存');
            await loadSystem();
          } catch (error) { status.textContent = '保存失败'; toast(error.message, 'error'); }
          finally { button.disabled = false; }
        });
      }
      const list = form.querySelector('[data-photo-folders]');
      const status = form.querySelector('[data-photo-location-status]');
      const folders = data.roots.map(root => ({ ...root, selected: data.rootIds.includes(root.id) }));
      const pathKey = value => /^(?:[a-z]:[\\/]|\\\\)/i.test(value) ? value.replaceAll('\\', '/').replace(/\/+$/, '').toLowerCase() : value.replace(/\/+$/, '') || '/';
      let saving = false;
      const updateStatus = () => { status.textContent = `已选择 ${folders.filter(folder => folder.selected).length} 个文件夹 · 未保存`; };
      const renderFolders = () => {
        list.innerHTML = folders.map((root, index) => `<label class="settings-row photo-location-choice"><input type="checkbox" data-photo-folder="${index}" ${root.selected ? 'checked' : ''}><span class="settings-row-icon folder">${icon('folder', 18)}</span><span class="settings-row-main"><b>${esc(root.name)}</b><small>${esc(displayPath(root.path))}</small></span><span class="photo-location-state" aria-hidden="true"></span></label>`).join('') || '<p class="muted">尚未添加照片来源，点击上方按钮选择文件夹。</p>';
      };
      renderFolders();
      status.textContent = `已选择 ${data.rootIds.length} 个文件夹`;
      list.addEventListener('change', event => {
        if (!event.target.matches('[data-photo-folder]')) return;
        folders[Number(event.target.dataset.photoFolder)].selected = event.target.checked;
        updateStatus();
      });
      form.querySelector('[data-choose-photo-folders]').addEventListener('click', async () => {
        if (saving) return;
        const selected = await folderLocationDialog('', { multiple: true });
        if (!selected?.length || scope.signal.aborted || !target.isConnected) return;
        for (const rootPath of selected) {
          const existing = folders.find(root => pathKey(root.path) === pathKey(rootPath));
          if (existing) existing.selected = true;
          else folders.push({ path: rootPath, name: rootPath.split(/[\\/]/).filter(Boolean).at(-1) || rootPath, selected: true });
        }
        renderFolders(); updateStatus();
      });
      form.addEventListener('submit', async event => {
        event.preventDefault();
        if (saving) return;
        saving = true;
        form.querySelectorAll('button, input').forEach(control => { control.disabled = true; });
        status.textContent = '正在保存照片来源…';
        let saved = false;
        try {
          const selected = folders.filter(root => root.selected);
          const additions = selected.filter(root => !root.id);
          if (additions.length) {
            const result = await api('/api/roots/batch', { method: 'POST', body: JSON.stringify({ folders: additions.map(root => ({ rootPath: root.path })) }) });
            result.roots.forEach((root, index) => Object.assign(additions[index], root));
          }
          await api('/api/settings/photo-locations', { method: 'PUT', body: JSON.stringify({ rootIds: selected.map(root => root.id) }) });
          saved = true;
          status.textContent = `已保存 ${selected.length} 个文件夹，正在后台更新照片`;
          toast('照片来源已保存，所选目录正在后台更新');
          await loadSystem();
          if (!scope.signal.aborted && target.isConnected) await onSaved?.({ addedRoots: additions.length });
        }
        catch (error) {
          if (!scope.signal.aborted) {
            status.textContent = saved ? '照片来源已保存，状态刷新失败，请刷新页面。' : `照片来源未保存：${error.message}。请重试保存。`;
            toast(error.message, 'error');
          }
        }
        finally { saving = false; form.querySelectorAll('button, input').forEach(control => { control.disabled = false; }); }
      });
      return;
    }
    const data = await api('/api/settings/notes');
    if (scope.signal.aborted) return;
    target.innerHTML = `<div class="settings-section-head"><div><h2>记事本设置</h2><p>笔记标题、正文和图片加密保存在 NAS 主机的磁盘上。</p></div></div><form id="notes-location-form" class="connection-config"><div class="config-field"><label>记事本保存位置</label><div class="folder-location-field"><input type="hidden" name="notesDir" value="${esc(data.notesDir)}"><button class="button button-secondary folder-location-button" type="button" data-choose-folder>${icon('folder', 17)}<span class="folder-location-path" data-folder-path>${esc(data.notesDir)}</span><span data-folder-label>选择位置</span></button></div></div><p class="muted">保存后会复制并校验全部加密笔记和图片，然后重启服务。原位置保留备份。</p><p class="muted">备份时请同时保留记事本数据库及原始应用数据目录中的密钥文件 .homenas-notes-key；缺少密钥将无法读取笔记。</p><div class="config-actions"><span id="notes-location-status" role="status"></span><button class="button button-primary" type="submit">保存并重启</button></div></form>`;
    bindFolderLocations(target);
    target.querySelector('form').addEventListener('submit', async event => {
      event.preventDefault(); const form = event.currentTarget, status = target.querySelector('#notes-location-status');
      form.querySelectorAll('button').forEach(button => { button.disabled = true; });
      try {
        status.textContent = '正在迁移并校验…';
        const result = await api('/api/settings/notes', { method: 'PUT', body: JSON.stringify(Object.fromEntries(new FormData(form))) });
        if (!result.restarting) { status.textContent = '位置未变化'; return; }
        status.textContent = '正在重启，等待恢复…';
        const deadline = Date.now() + 60_000;
        while (!scope.signal.aborted && Date.now() < deadline) {
          await scope.delay(1000);
          try { const current = await api('/api/settings/notes', { signal: AbortSignal.timeout(3000) }); if (current.instanceId !== result.instanceId && current.notesDir === result.notesDir) { form.elements.notesDir.value = current.notesDir; form.querySelector('[data-folder-path]').textContent = current.notesDir; status.textContent = '迁移完成，新位置已生效'; toast('记事本位置已更新'); return; } } catch { /* restarting */ }
        }
        status.textContent = '位置已保存，等待恢复超时，请刷新页面检查。';
      } catch (error) { if (!scope.signal.aborted) { status.textContent = '未完成保存，原位置继续使用。'; toast(error.message, 'error'); } }
      finally { form.querySelectorAll('button').forEach(button => { button.disabled = false; }); }
    });
  };
}
