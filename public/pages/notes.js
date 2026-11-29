export function buildNotes({ state, api, scope, esc, icon, toast, fmtDate }) {
  let current = null, dirty = false, busy = false, pendingUploads = 0, selectedOwner = '', selectedCategory = null, offset = 0, total = 0, sequence = 0;
  let host, list, panel, status, editor, listSequence = 0, editRevision = 0, query = '', searchTimer, searchController, listKey = '', availableCategories = [], managedCategories = [], editingCategoryId = null, creatingCategory = false;
  const pageSize = 30;
  const emptyEditor = () => `<div class="notes-empty-editor">${icon('edit', 32)}<h2>留一点空间，记录生活</h2><p>从左侧选择笔记，或新建一篇开始记录。</p><span>${icon('lock', 14)} 笔记与图片加密保存</span></div>`;
  const notify = () => { if (status) { status.textContent = pendingUploads ? '正在上传图片…' : dirty ? '有未保存的更改' : current ? '已保存 · 加密存储' : ''; status.dataset.dirty = String(dirty); } };
  const markDirty = () => { editRevision++; dirty = true; notify(); };
  const beforeUnload = event => { if (dirty || pendingUploads || busy) { event.preventDefault(); event.returnValue = ''; } };
  const leave = event => { if ((dirty || pendingUploads || busy) && event.target.closest('[data-view], #profile-button') && !confirm('当前笔记尚未保存，确定离开？')) { event.preventDefault(); event.stopImmediatePropagation(); } };
  window.addEventListener('beforeunload', beforeUnload);
  document.addEventListener('click', leave, true);
  scope.onDispose(() => { sequence++; listSequence++; clearTimeout(searchTimer); searchController?.abort(); editor?.dispose(); current = null; dirty = false; window.removeEventListener('beforeunload', beforeUnload); document.removeEventListener('click', leave, true); host?.classList.remove('notes-page'); panel?.replaceChildren(); list?.replaceChildren(); });
  function canSwitch() { return !busy && !pendingUploads && (!dirty || confirm('当前笔记尚未保存，确定放弃更改？')); }
  async function refreshList() {
    const token = ++listSequence;
    searchController?.abort();
    searchController = new AbortController();
    const params = new URLSearchParams({ limit: pageSize, offset, q: query });
    if (selectedOwner) params.set('ownerUuid', selectedOwner);
    if (selectedCategory !== null) params.set('category', selectedCategory);
    list.setAttribute('aria-busy', 'true');
    host.querySelector('#notes-results').textContent = '正在加载…';
    let data;
    try { data = await api(`/api/notes?${params}`, { signal: searchController.signal }); }
    catch (error) {
      if (scope.signal.aborted || token !== listSequence || error.name === 'AbortError') return;
      list.removeAttribute('aria-busy');
      host.querySelector('#notes-results').textContent = '加载失败，请重试';
      list.innerHTML = '<div class="notes-list-empty"><p>暂时无法加载笔记</p><button class="button button-secondary" id="notes-retry">重新加载</button></div>';
      host.querySelector('#notes-retry').addEventListener('click', () => refreshList().catch(error => toast(error.message, 'error')));
      throw error;
    }
    if (scope.signal.aborted || token !== listSequence) return;
    total = data.total;
    const categoryResponse = await api(`/api/notes/categories${selectedOwner ? `?ownerUuid=${encodeURIComponent(selectedOwner)}` : ''}`);
    if (scope.signal.aborted || token !== listSequence) return;
    managedCategories = categoryResponse.categories || [];
    const counts = new Map((data.categories || []).filter(item => item.name).map(item => [item.name, item.count]));
    availableCategories = [...new Set([...counts.keys(), ...managedCategories.map(item => item.name)])].sort((a, b) => a.localeCompare(b, 'zh-CN'));
    const categoryList = host.querySelector('#notes-categories');
    if (categoryList) {
      const allCount = (data.categories || []).reduce((sum, item) => sum + item.count, 0);
      categoryList.innerHTML = `<div class="notes-category-row notes-category-row-all"><button type="button" class="notes-category ${selectedCategory === null ? 'active' : ''}" data-category="all"><span>${icon('grid', 16)} 全部</span><small>${allCount}</small></button><button type="button" id="notes-category-add" class="notes-category-icon" aria-label="添加分类" title="添加分类">${icon('plus', 15)}</button></div>` + (creatingCategory ? `<div class="notes-category-row notes-category-row-editing"><input class="notes-category-inline-input" data-create-category-input maxlength="40" placeholder="分类名称"></div>` : '') + availableCategories.map(name => {
        const managed = managedCategories.find(item => item.name === name);
        if (managed && editingCategoryId === managed.id) return `<div class="notes-category-row notes-category-row-editing"><input class="notes-category-inline-input" data-edit-category-input="${esc(managed.id)}" maxlength="40" value="${esc(name)}" aria-label="编辑分类名称"></div>`;
        const actions = managed ? `<span class="notes-category-actions"><button type="button" data-edit-category="${esc(managed.id)}" aria-label="编辑分类 ${esc(name)}" title="编辑分类">${icon('edit', 14)}</button><button type="button" data-delete-category="${esc(managed.id)}" aria-label="删除分类 ${esc(name)}" title="删除分类">${icon('trash', 14)}</button></span>` : '';
        return `<div class="notes-category-row"><button type="button" class="notes-category ${selectedCategory === name ? 'active' : ''}" data-category="${esc(name)}"><span><i class="notes-category-dot"></i>${esc(name)}</span><small>${counts.get(name) || 0}</small></button>${actions}</div>`;
      }).join('');
      categoryList.querySelectorAll('[data-category]').forEach(button => button.addEventListener('click', () => {
        selectedCategory = button.dataset.category === 'all' ? null : button.dataset.category;
        offset = 0; refreshList().catch(error => toast(error.message, 'error'));
      }));
      categoryList.querySelector('#notes-category-add').addEventListener('click', async () => {
        if (creatingCategory) return;
        creatingCategory = true; editingCategoryId = null;
        await refreshList();
        categoryList.querySelector('[data-create-category-input]')?.focus();
      });
      categoryList.querySelectorAll('[data-edit-category]').forEach(button => button.addEventListener('click', async event => {
        event.stopPropagation(); editingCategoryId = button.dataset.editCategory; creatingCategory = false;
        await refreshList();
        const input = categoryList.querySelector('[data-edit-category-input]'); input?.focus(); input?.select();
      }));
      categoryList.querySelectorAll('[data-delete-category]').forEach(button => button.addEventListener('click', async event => {
        event.stopPropagation(); const item = managedCategories.find(category => category.id === button.dataset.deleteCategory);
        if (!item || !confirm(`删除分类“${item.name}”？其中的笔记会保留并变为未分类。`)) return;
        try { await api(`/api/notes/categories/${encodeURIComponent(item.id)}`, { method: 'DELETE', body: JSON.stringify({ ownerUuid: item.ownerUuid }) }); if (selectedCategory === item.name) selectedCategory = null; offset = 0; await refreshList(); if (current?.category === item.name) await open(current.id); }
        catch (error) { toast(error.message, 'error'); }
      }));
      const submitCreate = async input => {
        if (!creatingCategory || input.dataset.saving === 'true') return;
        const name = input.value.trim();
        if (!name) { creatingCategory = false; await refreshList(); return; }
        input.dataset.saving = 'true';
        try { await api('/api/notes/categories', { method: 'POST', body: JSON.stringify({ name, ownerUuid: selectedOwner || undefined }) }); creatingCategory = false; selectedCategory = name; offset = 0; await refreshList(); }
        catch (error) { input.dataset.saving = 'false'; toast(error.message, 'error'); input.focus(); }
      };
      const submitEdit = async input => {
        if (input.dataset.saving === 'true') return;
        const item = managedCategories.find(category => category.id === input.dataset.editCategoryInput);
        const name = input.value.trim();
        if (!item || !name) { editingCategoryId = null; await refreshList(); return; }
        if (name === item.name) { editingCategoryId = null; await refreshList(); return; }
        input.dataset.saving = 'true';
        try { await api(`/api/notes/categories/${encodeURIComponent(item.id)}`, { method: 'PUT', body: JSON.stringify({ name, ownerUuid: item.ownerUuid }) }); if (selectedCategory === item.name) selectedCategory = name; editingCategoryId = null; offset = 0; await refreshList(); if (current?.category === item.name) await open(current.id); }
        catch (error) { input.dataset.saving = 'false'; toast(error.message, 'error'); input.focus(); }
      };
      const createInput = categoryList.querySelector('[data-create-category-input]');
      createInput?.addEventListener('keydown', event => { if (event.key === 'Enter') { event.preventDefault(); submitCreate(createInput); } else if (event.key === 'Escape') { creatingCategory = false; refreshList(); } });
      createInput?.addEventListener('blur', () => { if (createInput.dataset.saving !== 'true') submitCreate(createInput); });
      const editInput = categoryList.querySelector('[data-edit-category-input]');
      editInput?.addEventListener('keydown', event => { if (event.key === 'Enter') { event.preventDefault(); submitEdit(editInput); } else if (event.key === 'Escape') { editingCategoryId = null; refreshList(); } });
      editInput?.addEventListener('blur', () => { if (editInput.dataset.saving !== 'true') submitEdit(editInput); });
      const options = host.querySelector('#note-category');
      if (options) options.innerHTML = '<option value="">未分类</option>' + availableCategories.map(name => `<option value="${esc(name)}">${esc(name)}</option>`).join('');
    }
    if (offset && !data.items.length) { offset = Math.max(0, (Math.ceil(total / pageSize) - 1) * pageSize); return refreshList(); }
    list.removeAttribute('aria-busy');
    const highlight = value => {
      const text = String(value || ''), index = query ? text.toLocaleLowerCase().indexOf(query.toLocaleLowerCase()) : -1;
      return index < 0 ? esc(text) : `${esc(text.slice(0, index))}<mark>${esc(text.slice(index, index + query.length))}</mark>${esc(text.slice(index + query.length))}`;
    };
    list.innerHTML = data.items.length ? data.items.map(note => `<button class="note-card ${current?.id === note.id ? 'selected' : ''}" data-note="${esc(note.id)}" aria-current="${current?.id === note.id}"><b>${highlight(note.title || '未命名笔记')}</b>${note.category ? `<span class="note-card-category">${esc(note.category)}</span>` : ''}<span class="note-card-meta">${state.user.role === 'owner' ? `<small>${esc(note.ownerName)}</small>` : ''}<time datetime="${esc(note.updatedAt)}">${esc(fmtDate(note.updatedAt))}</time></span></button>`).join('') : `<div class="notes-list-empty">${icon(query ? 'search' : 'edit', 24)}<b>${query ? '没有找到相关笔记' : '还没有笔记'}</b><p>${query ? '试试其他关键词，或清空搜索。' : '点击“新建笔记”开始记录。'}</p></div>`;
    list.querySelectorAll('[data-note]').forEach(button => button.addEventListener('click', () => open(button.dataset.note).catch(error => toast(error.message, 'error'))));
    if (listKey !== params.toString()) list.scrollTop = 0;
    listKey = params.toString();
    host.querySelector('#notes-prev').disabled = !offset;
    host.querySelector('#notes-next').disabled = offset + pageSize >= total;
    host.querySelector('#notes-count').textContent = `${total ? Math.floor(offset / pageSize) + 1 : 0} / ${Math.ceil(total / pageSize)} 页`;
    host.querySelector('#notes-results').textContent = query ? `找到 ${total} 篇笔记` : `共 ${total} 篇 · 最近更新`;
    host.querySelector('#notes-page').max = Math.max(1, Math.ceil(total / pageSize));
    host.querySelector('#notes-jump').hidden = total <= pageSize;
    const filter = host.querySelector('#notes-owner');
    if (filter) {
      filter.innerHTML = '<option value="">全部用户</option>' + (data.owners || []).map(owner => `<option value="${esc(owner.uuid)}">${esc(owner.username)}${owner.deleted ? '（已删除账号）' : ''}</option>`).join('');
      filter.value = selectedOwner;
    }
  }
  async function open(id) {
    if (!canSwitch()) return;
    const token = ++sequence, revision = editRevision, data = await api(`/api/notes/${id}`);
    if (token !== sequence || scope.signal.aborted) return;
    // The previous editor remains usable while loading. Ask again if it changed.
    if (busy || pendingUploads || (revision !== editRevision && !canSwitch())) return;
    current = data.note; dirty = false; drawEditor(); await refreshList();
  }
  async function save() {
    if (!current || busy || pendingUploads) return;
    busy = true; sequence++;
    const id = current.id, title = panel.querySelector('#note-title').value, html = editor.html();
    panel.querySelector('#note-save').disabled = true;
    try {
      const category = panel.querySelector('#note-category').value.trim();
      const data = await api(`/api/notes/${id}`, { method: 'PUT', body: JSON.stringify({ title, html, category, version: current.version }) });
      if (scope.signal.aborted || current?.id !== id) return;
      current = data.note;
      panel.querySelector('.note-owner span').textContent = `更新于 ${fmtDate(current.updatedAt)}`;
      // Preserve typing performed while the request was in flight.
      dirty = title !== panel.querySelector('#note-title').value || category !== panel.querySelector('#note-category').value.trim() || html !== editor.html();
      if (!dirty) editor.replaceHtml(current.html);
      notify(); await refreshList(); toast('笔记已保存');
    } catch (error) { toast(error.message, 'error'); if (error.status === 409) { status.textContent = error.message; panel.querySelector('#note-reload').hidden = false; } }
    finally { busy = false; if (panel?.querySelector('#note-save')) panel.querySelector('#note-save').disabled = false; }
  }
  function drawEditor() {
    editor?.dispose();
    panel.innerHTML = `<div class="note-editor-controls"><div class="note-editor-head"><div class="note-title-field"><input id="note-title" aria-label="笔记标题" maxlength="200" placeholder="笔记标题" value="${esc(current.title)}"></div><div class="note-category-field"><label for="note-category">分类</label><select id="note-category" aria-label="选择笔记分类"></select></div><div class="note-actions"><button class="button button-secondary" id="note-reload" hidden>重新加载</button><button class="button button-secondary danger-button" id="note-delete">${icon('trash', 16)} 删除</button><button class="button button-primary" id="note-save">保存</button></div></div><p class="muted note-owner">${icon('user', 14)} ${esc(current.ownerName)}<span>更新于 ${esc(fmtDate(current.updatedAt))}</span></p><div class="note-toolbar" role="toolbar" aria-label="文字排版"><button type="button" class="button button-secondary" data-command="bold" aria-label="粗体"><b>B</b></button><button type="button" class="button button-secondary" data-command="formatBlock" data-value="h2">标题</button><button type="button" class="button button-secondary" data-command="insertUnorderedList">列表</button><button type="button" class="button button-secondary" id="note-insert-image">${icon('photo', 16)} 上传/粘贴图片</button><button type="button" class="button button-secondary" id="note-insert-file">上传文件</button><button type="button" class="button button-secondary" id="note-download-image" disabled>下载选中图片</button><button type="button" class="button button-secondary" id="note-rotate-left" disabled>↶ 左旋</button><button type="button" class="button button-secondary" id="note-rotate-right" disabled>↷ 右旋</button><input id="note-file" type="file" accept="image/jpeg,image/png,image/webp" hidden><input id="note-attachment-file" type="file" hidden></div></div><div id="note-body" class="note-body" contenteditable="true" role="textbox" aria-multiline="true" aria-label="笔记正文"></div><div class="note-editor-footer"><div id="note-status" class="muted" role="status"></div><span class="note-save-hint">图片可旋转；点击文件名即可下载</span><span class="note-save-hint">Ctrl / ⌘ + S 保存</span></div>`;
    const body = panel.querySelector('#note-body');
    const prepareAttachments = () => body.querySelectorAll(`a[href^="/api/notes/${current.id}/attachments/"]`).forEach(link => {
      link.classList.add('note-attachment');
      link.download = '';
    });
    body.innerHTML = current.html; prepareAttachments();
    status = panel.querySelector('#note-status'); notify();
    panel.querySelector('#note-title').addEventListener('input', markDirty);
    panel.querySelector('#note-category').addEventListener('input', markDirty);
    body.addEventListener('input', markDirty);
    panel.querySelector('#note-save').addEventListener('click', save);
    panel.querySelector('#note-reload').addEventListener('click', () => open(current.id).catch(error => toast(error.message, 'error')));
    panel.querySelector('#note-delete').addEventListener('click', async () => {
      if (busy || pendingUploads || !confirm('确定删除这篇笔记及全部图片？')) return;
      busy = true; sequence++;
      try { await api(`/api/notes/${current.id}`, { method: 'DELETE', body: JSON.stringify({ version: current.version }) }); editor?.dispose(); current = null; dirty = false; status = null; panel.innerHTML = emptyEditor(); await refreshList(); }
      catch (error) { toast(error.message, 'error'); }
      finally { busy = false; }
    });
    let selectedImage = null;
    const imageButtons = [...panel.querySelectorAll('#note-download-image, #note-rotate-left, #note-rotate-right')];
    const imageHint = panel.querySelector('.note-save-hint');
    const selectImage = image => {
      selectedImage?.parentElement?.classList.remove('selected');
      selectedImage = image && body.contains(image) ? image : null;
      selectedImage?.parentElement.classList.add('selected');
      imageButtons.forEach(button => { button.disabled = !selectedImage; });
      imageHint.textContent = selectedImage ? `已选中：${selectedImage.alt || '图片'} · 可下载或旋转` : '点击图片选中，再使用上方下载、左旋或右旋';
    };
    const layoutImage = image => {
      if (!image.naturalWidth || !body.contains(image)) return;
      const sideways = Number(image.dataset.rotation || 0) % 180 !== 0;
      const available = Math.max(1, image.parentElement.parentElement.clientWidth - 24);
      const scale = Math.min(1, available / (sideways ? image.naturalHeight : image.naturalWidth));
      const width = image.naturalWidth * scale, height = image.naturalHeight * scale;
      image.style.width = `${width}px`; image.style.height = `${height}px`;
      image.parentElement.style.width = `${sideways ? height : width}px`;
      image.parentElement.style.height = `${sideways ? width : height}px`;
    };
    const prepareImages = () => {
      body.querySelectorAll('img').forEach(image => {
        if (!image.parentElement.classList.contains('note-image-frame')) {
          const frame = document.createElement('span');
          frame.className = 'note-image-frame'; frame.contentEditable = 'false'; frame.tabIndex = 0;
          frame.setAttribute('role', 'button'); frame.setAttribute('aria-label', `选中图片：${image.alt || '图片'}`);
          image.replaceWith(frame); frame.append(image);
          image.draggable = false;
          image.addEventListener('load', () => layoutImage(image));
        }
        layoutImage(image);
      });
    };
    let layoutFrame = 0, lastWidth = -1;
    const observer = new ResizeObserver(entries => {
      const width = entries[0].contentRect.width;
      if (width === lastWidth) return;
      lastWidth = width; cancelAnimationFrame(layoutFrame);
      layoutFrame = requestAnimationFrame(() => body.querySelectorAll('img').forEach(layoutImage));
    });
    observer.observe(body);
    editor = {
      html() {
        const copy = body.cloneNode(true);
        copy.querySelectorAll('.note-image-frame').forEach(frame => frame.replaceWith(...frame.childNodes));
        copy.querySelectorAll('img').forEach(image => { image.removeAttribute('style'); image.removeAttribute('draggable'); });
        return copy.innerHTML;
      },
      replaceHtml(html) {
        const index = [...body.querySelectorAll('img')].indexOf(selectedImage);
        body.innerHTML = html; savedRange = null; prepareAttachments(); prepareImages();
        selectImage(body.querySelectorAll('img')[index]);
      },
      dispose() { observer.disconnect(); cancelAnimationFrame(layoutFrame); }
    };
    const downloadImage = image => {
      if (!image?.src || !body.contains(image)) return;
      const link = document.createElement('a');
      link.href = `${image.src}${image.src.includes('?') ? '&' : '?'}download=1`;
      link.download = '记事本图片'; link.rel = 'noopener';
      document.body.append(link); link.click(); link.remove();
    };
    const rotateImage = delta => {
      if (!selectedImage || !body.contains(selectedImage)) return selectImage(null);
      const angle = (Number(selectedImage.dataset.rotation || 0) + delta + 360) % 360;
      selectedImage.dataset.rotation = String(angle);
      layoutImage(selectedImage);
      markDirty();
    };
    panel.querySelector('#note-download-image').addEventListener('click', () => downloadImage(selectedImage));
    panel.querySelector('#note-rotate-left').addEventListener('click', () => rotateImage(-90));
    panel.querySelector('#note-rotate-right').addEventListener('click', () => rotateImage(90));
    let savedRange;
    prepareImages(); selectImage(null);
    body.addEventListener('input', () => { prepareImages(); if (!body.contains(selectedImage)) selectImage(null); });
    const capture = () => { const selection = window.getSelection(); if (selection.rangeCount && body.contains(selection.anchorNode)) savedRange = selection.getRangeAt(0).cloneRange(); };
    for (const event of ['keyup','mouseup','focusout']) body.addEventListener(event, capture);
    const restore = range => { body.focus(); if (range && body.contains(range.commonAncestorContainer)) { const selection = window.getSelection(); selection.removeAllRanges(); selection.addRange(range); } };
    panel.querySelectorAll('[data-command]').forEach(button => {
      button.addEventListener('mousedown', event => event.preventDefault());
      button.addEventListener('click', () => { restore(savedRange); document.execCommand(button.dataset.command, false, button.dataset.value || null); capture(); markDirty(); });
    });
    const upload = async (file, insertionRange) => {
      if (file.size > 100 * 1024 * 1024) return toast('文件不能超过 100 MiB', 'error');
      const isImage = ['image/jpeg','image/png','image/webp'].includes(file.type);
      const noteId = current.id; pendingUploads++; notify();
      try {
        const form = new FormData();
        form.append(isImage ? 'image' : 'attachment', file, file.name || (isImage ? '粘贴图片.png' : '粘贴文件'));
        const data = await api(`/api/notes/${noteId}/${isImage ? 'images' : 'attachments'}`, { method: 'POST', body: form });
        if (scope.signal.aborted || current?.id !== noteId) return;
        restore(insertionRange);
        const selection = window.getSelection();
        const node = isImage ? document.createElement('img') : document.createElement('a');
        if (isImage) { node.src = data.image.url; node.alt = file.name || '粘贴图片'; node.dataset.rotation = '0'; }
        else { node.href = data.attachment.url; node.textContent = data.attachment.name || file.name || '附件'; node.download = ''; node.className = 'note-attachment'; }
        if (selection.rangeCount && body.contains(selection.anchorNode)) { const range = selection.getRangeAt(0); range.deleteContents(); range.insertNode(node); range.setStartAfter(node); range.collapse(true); selection.removeAllRanges(); selection.addRange(range); }
        else body.append(node);
        capture(); if (isImage) { prepareImages(); selectImage(node); } markDirty();
      } catch (error) { toast(error.message, 'error'); }
      finally { pendingUploads--; notify(); }
    };
    panel.querySelector('#note-insert-image').addEventListener('click', () => panel.querySelector('#note-file').click());
    panel.querySelector('#note-insert-file').addEventListener('click', () => panel.querySelector('#note-attachment-file').click());
    panel.querySelector('#note-file').addEventListener('change', async event => { const file = event.target.files[0]; if (file) await upload(file, savedRange); event.target.value = ''; });
    panel.querySelector('#note-attachment-file').addEventListener('change', async event => { const file = event.target.files[0]; if (file) await upload(file, savedRange); event.target.value = ''; });
    body.addEventListener('mousedown', event => { if (event.target.closest('.note-image-frame')) event.preventDefault(); });
    body.addEventListener('click', event => {
      const attachment = event.target.closest('a[href]');
      if (attachment && !attachment.classList.contains('note-attachment')) prepareAttachments();
      if (attachment && body.contains(attachment)) {
        event.preventDefault();
        event.stopPropagation();
        const link = document.createElement('a');
        link.href = attachment.href;
        link.download = attachment.textContent.trim() || '附件';
        link.rel = 'noopener';
        document.body.append(link);
        link.click();
        link.remove();
        return;
      }
      const frame = event.target.closest('.note-image-frame');
      if (frame) { event.preventDefault(); selectImage(frame.querySelector('img')); }
      else selectImage(null);
    });
    body.addEventListener('keydown', event => {
      const frame = event.target.closest('.note-image-frame');
      if (frame && (event.key === 'Enter' || event.key === ' ')) { event.preventDefault(); selectImage(frame.querySelector('img')); }
    });
    body.addEventListener('paste', async event => {
      event.preventDefault(); capture();
      const fromItems = [...(event.clipboardData?.items || [])].filter(item => item.kind === 'file').map(item => item.getAsFile()).filter(Boolean);
      const files = fromItems.length ? fromItems : [...(event.clipboardData?.files || [])];
      if (files.length) { for (const file of files) await upload(file, savedRange); }
      else { document.execCommand('insertText', false, event.clipboardData?.getData('text/plain') || ''); markDirty(); }
    });
    body.addEventListener('drop', event => event.preventDefault());
  }
  const keydown = event => {
    if (event.key === 'Enter' && event.target.id === 'global-search' && (dirty || busy || pendingUploads) && !confirm('当前笔记尚未保存，确定离开？')) { event.preventDefault(); event.stopImmediatePropagation(); return; }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') { event.preventDefault(); save(); }
  };
  document.addEventListener('keydown', keydown, true); scope.onDispose(() => document.removeEventListener('keydown', keydown, true));
  return async container => {
    host = container; host.classList.add('notes-page');
    container.innerHTML = `<div class="page-heading notes-heading"><div><div class="eyebrow">私人记录</div><h1>记事本</h1><p class="muted">${state.user.role === 'owner' ? '整理灵感与日常，管理全部用户的笔记。' : '记录灵感与日常，只有你和管理员可以访问。'}</p></div><button class="button button-primary" id="notes-new">${icon('plus', 16)} 新建笔记</button></div><div class="notes-layout"><aside class="notes-sidebar" aria-label="笔记列表"><div class="notes-sidebar-tools"><div class="notes-sidebar-title"><b>我的笔记</b><span>分类与搜索</span></div><div id="notes-categories" class="notes-categories" aria-label="按分类筛选"></div><label class="notes-search-label" for="notes-search">搜索</label><div class="notes-search">${icon('search', 17)}<input id="notes-search" type="search" maxlength="200" placeholder="标题或正文" autocomplete="off" aria-describedby="notes-search-hint"><button type="button" id="notes-clear" aria-label="清空搜索" hidden>${icon('close', 15)}</button></div><p id="notes-search-hint">搜索全部笔记，无需逐页查找</p>${state.user.role === 'owner' ? '<label class="notes-owner-filter" for="notes-owner">用户<select id="notes-owner"><option value="">全部用户</option></select></label>' : ''}<div id="notes-results" role="status" aria-live="polite"></div></div><div id="notes-list"></div><div class="notes-pagination"><button class="button button-secondary" id="notes-prev" aria-label="上一页笔记" disabled>${icon('chevron', 14)}</button><span id="notes-count"></span><button class="button button-secondary" id="notes-next" aria-label="下一页笔记" disabled>${icon('chevron', 14)}</button></div><form id="notes-jump" class="notes-jump" hidden><label for="notes-page">跳至</label><input id="notes-page" type="number" min="1" value="1" required aria-label="跳转页码"><span>页</span><button class="button button-secondary" type="submit">前往</button></form></aside><section class="notes-editor" id="notes-editor" aria-label="笔记编辑区">${emptyEditor()}</section></div>`;
    list = container.querySelector('#notes-list'); panel = container.querySelector('#notes-editor');
    const refresh = () => refreshList().catch(error => toast(error.message, 'error'));
    const search = container.querySelector('#notes-search'), clear = container.querySelector('#notes-clear');
    const updateSearch = (immediate = false) => {
      clearTimeout(searchTimer); listSequence++; searchController?.abort();
      query = search.value.trim(); offset = 0; clear.hidden = !search.value;
      host.querySelector('#notes-prev').disabled = true;
      host.querySelector('#notes-next').disabled = true;
      host.querySelector('#notes-jump').hidden = true;
      host.querySelector('#notes-results').textContent = '正在搜索…';
      if (immediate) refresh(); else searchTimer = setTimeout(refresh, 300);
    };
    search.addEventListener('input', event => { if (!event.isComposing) updateSearch(); });
    search.addEventListener('compositionend', () => updateSearch());
    search.addEventListener('keydown', event => { if (event.key === 'Enter' && !event.isComposing) { event.preventDefault(); updateSearch(true); } });
    clear.addEventListener('click', () => { search.value = ''; updateSearch(true); search.focus(); });
    container.querySelector('#notes-jump').addEventListener('submit', event => {
      event.preventDefault();
      const page = Number(container.querySelector('#notes-page').value);
      if (!Number.isInteger(page) || page < 1 || page > Math.ceil(total / pageSize)) return;
      offset = (page - 1) * pageSize; refresh();
    });
    container.querySelector('#notes-owner')?.addEventListener('change', event => { selectedOwner = event.target.value; offset = 0; refresh(); });
    container.querySelector('#notes-prev').addEventListener('click', () => { offset = Math.max(0, offset - pageSize); refresh(); });
    container.querySelector('#notes-next').addEventListener('click', () => { offset += pageSize; refresh(); });
    container.querySelector('#notes-new').addEventListener('click', async () => {
      if (!canSwitch()) return; busy = true; sequence++;
      try { const data = await api('/api/notes', { method: 'POST', body: JSON.stringify({ title: '未命名笔记', html: '', category: '' }) }); if (scope.signal.aborted) return; current = data.note; dirty = false; selectedOwner = ''; selectedCategory = null; query = ''; search.value = ''; clear.hidden = true; clearTimeout(searchTimer); offset = 0; drawEditor(); await refreshList(); panel.querySelector('#note-title').select(); }
      catch (error) { toast(error.message, 'error'); }
      finally { busy = false; }
    });
    if (state.pendingNoteQuery) { query = state.pendingNoteQuery; state.pendingNoteQuery = ''; search.value = query; clear.hidden = false; }
    await refreshList();
    if (state.pendingNoteId) {
      const id = state.pendingNoteId; state.pendingNoteId = null;
      await open(id);
    }
  };
}
