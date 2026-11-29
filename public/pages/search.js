export function buildSearch({ state, api, toast, icon, esc, fmtSize, fmtDate, scope, render, filesState }) {
  return async container => {
    const query = state.query.trim();
    if (query.length < 2) {
      container.innerHTML = `<div class="page-heading"><div><span class="eyebrow">跨空间查找</span><h1>统一搜索</h1><p class="muted">输入至少两个字符，搜索文件名、照片中的文字和笔记正文。</p></div></div><div class="search-prompt">${icon('search', 28)}<span>在顶部搜索框输入关键词开始搜索</span></div>`;
      return;
    }
    container.innerHTML = `<div class="page-heading"><div><span class="eyebrow">跨空间查找</span><h1>搜索“${esc(query)}”</h1><p class="muted">仅展示当前账号有权访问的内容。照片文字需先完成 OCR 分析。</p></div></div><div class="unified-results" aria-busy="true">正在查找…</div>`;
    const requests = await Promise.allSettled([
      api(`/api/files/search?q=${encodeURIComponent(query)}&limit=20`),
      api(`/api/photos?text=${encodeURIComponent(query)}&limit=8&timeline=0`),
      api(`/api/notes?q=${encodeURIComponent(query)}&limit=8&offset=0`)
    ]);
    if (scope.signal.aborted) return;
    let files = requests[0].status === 'fulfilled' ? requests[0].value : { items: [] };
    const photos = requests[1].status === 'fulfilled' ? requests[1].value : { items: [] };
    const notes = requests[2].status === 'fulfilled' ? requests[2].value : { items: [] };
    const message = (index, text) => requests[index].status === 'rejected' ? '<p class="inline-error">暂时无法搜索，请稍后重试。</p>' : `<p class="muted">${text}</p>`;
    const fileRows = items => items.map(item => `<tr data-root="${item.rootId}" data-path="${esc(item.path)}" data-type="${item.type}"><td><b>${esc(item.name)}</b></td><td>${esc(item.rootName)} / ${esc(item.path)}</td><td>${fmtSize(item.size)}</td><td><button class="icon-button" data-open-file title="${item.type === 'folder' ? '打开文件夹' : '定位文件'}">${icon('arrow', 16)}</button></td></tr>`).join('');
    container.querySelector('.unified-results').outerHTML = `<div class="unified-results"><section class="unified-result-group"><div class="unified-result-heading"><h2>文件</h2><span id="search-file-count"></span></div><div class="file-table-wrap"><table class="file-table"><thead><tr><th>名称</th><th>位置</th><th>大小</th><th></th></tr></thead><tbody id="search-file-rows">${fileRows(files.items)}</tbody></table></div>${files.items.length ? '' : message(0, '没有匹配文件')}<button class="button button-secondary" id="search-files-more" ${files.hasMore ? '' : 'hidden'}>加载更多文件</button></section><section class="unified-result-group"><div class="unified-result-heading"><h2>照片文字</h2><span>${photos.items.length ? `前 ${photos.items.length} 张` : '0 张'}</span><button class="text-button" data-more="photos">查看照片</button></div>${photos.items.length ? `<div class="search-photo-grid">${photos.items.map((item, index) => `<button class="search-photo" data-photo="${index}"><img loading="lazy" src="${esc(item.thumbnail)}" alt=""><span>${esc(item.name)}</span><small>${esc(item.textPreview || '')}</small></button>`).join('')}</div>` : message(1, state.system?.photoLocationsConfigured ? '没有匹配的照片文字' : '还未配置照片目录')}</section><section class="unified-result-group"><div class="unified-result-heading"><h2>笔记</h2><span>${notes.total ?? notes.items.length} 篇</span><button class="text-button" data-more="notes">查看全部笔记</button></div>${notes.items.length ? `<div class="search-note-list">${notes.items.map(item => `<button class="search-note" data-note="${esc(item.id)}"><b>${esc(item.title || '未命名笔记')}</b><small>${esc(item.ownerName || '')} · ${fmtDate(item.updatedAt)}</small></button>`).join('')}</div>` : message(2, '没有匹配笔记')}</section></div>`;
    const count = () => { container.querySelector('#search-file-count').textContent = `${files.items.length}${files.hasMore ? '+' : ''} 项${files.status === 'indexing' ? ' · 索引中' : ''}`; };
    count();
    container.querySelector('#search-files-more').addEventListener('click', async event => {
      const button = event.currentTarget; button.disabled = true;
      try {
        const next = await api(`/api/files/search?q=${encodeURIComponent(query)}&limit=20&offset=${files.nextOffset}`);
        if (scope.signal.aborted) return;
        container.querySelector('#search-file-rows').insertAdjacentHTML('beforeend', fileRows(next.items));
        files = { ...next, items: [...files.items, ...next.items] }; count(); button.hidden = !next.hasMore;
      } catch (error) { toast(error.message, 'error'); }
      finally { button.disabled = false; }
    });
    container.querySelector('#search-file-rows').addEventListener('click', event => {
      const button = event.target.closest('[data-open-file]'); if (!button) return;
      const row = button.closest('tr');
      state.activeRoot = state.roots.find(root => root.id === Number(row.dataset.root));
      filesState.folder = row.dataset.type === 'folder' ? row.dataset.path : row.dataset.path.split('/').slice(0, -1).join('/');
      filesState.filePage = 0; filesState.fileFilter = row.dataset.type === 'folder' ? '' : row.dataset.path.split('/').at(-1);
      state.view = 'files'; render();
    });
    container.querySelectorAll('[data-more]').forEach(button => button.addEventListener('click', () => {
      if (button.dataset.more === 'photos') state.openPhotoTextSearch = query;
      else state.pendingNoteQuery = query;
      state.view = button.dataset.more; render();
    }));
    container.querySelectorAll('[data-photo]').forEach(button => button.addEventListener('click', () => {
      state.pendingPhoto = photos.items[Number(button.dataset.photo)]; state.view = 'photos'; state.photoSection = null; render();
    }));
    container.querySelectorAll('[data-note]').forEach(button => button.addEventListener('click', () => {
      state.pendingNoteId = button.dataset.note; state.pendingNoteQuery = query; state.view = 'notes'; render();
    }));
  };
}
