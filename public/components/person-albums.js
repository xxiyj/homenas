export async function renderPersonAlbums(view, { api, state, esc, icon, empty, toast, promptDialog, confirmDialog, onOpen }) {
  const owner = state.user.role === 'owner', selected = new Map();
  view.innerHTML = '<div class="collection-toolbar"><div><strong>人物相册</strong><span>按照片数量从多到少排列</span></div><label class="collection-search">'+icon('search',16)+'<input type="search" placeholder="搜索人物名称" aria-label="搜索人物名称"></label></div>'+(owner ? '<div class="person-selection-bar"><label><input type="checkbox" data-select-loaded> 全选已加载</label><span data-selection-count role="status">已选 0 个相册</span><button class="text-button" data-clear-selection disabled>取消选择</button><button class="button button-primary" data-merge-selection disabled>合并所选</button></div>' : '')+'<div class="person-albums"></div><div class="collection-more" aria-live="polite"></div>';
  const grid = view.querySelector('.person-albums'), more = view.querySelector('.collection-more'), search = view.querySelector('input[type="search"]');
  let people = [], nextOffset = 0, total = 0, generation = 0, loading = false, busy = false, loadedSearch = '', timer;
  function syncSelection() {
    if (!owner) return;
    const all = view.querySelector('[data-select-loaded]'), count = people.filter(person => selected.has(person.id)).length;
    all.checked = people.length > 0 && count === people.length;
    all.indeterminate = count > 0 && count < people.length;
    all.disabled = busy || !people.length;
    view.querySelector('[data-selection-count]').textContent = '已选 '+selected.size+' 个相册';
    view.querySelector('[data-clear-selection]').disabled = busy || !selected.size;
    view.querySelector('[data-merge-selection]').disabled = busy || selected.size < 2;
    search.disabled = busy;
    grid.querySelectorAll('[data-person-card]').forEach(element => {
      const checked = selected.has(Number(element.dataset.personCard));
      element.classList.toggle('is-selected', checked);
      element.querySelector('[data-select-person]').checked = checked;
      element.querySelectorAll('button,input').forEach(control => { control.disabled = busy; });
    });
    more.querySelectorAll('button').forEach(button => { button.disabled = busy; });
  }
  function card(person) {
    return `<article class="person-album${selected.has(person.id) ? ' is-selected' : ''}" data-person-card="${person.id}">
      ${owner ? `<label class="person-album-select"><input type="checkbox" data-select-person="${person.id}" aria-label="选择相册 ${esc(person.name)}" ${selected.has(person.id) ? 'checked' : ''}></label>` : ''}
      <button class="person-album-open" data-person-id="${person.id}" aria-label="打开 ${esc(person.name)}，${person.photo_count} 张照片">
        <span class="person-album-cover"><span class="person-cover-placeholder">${icon('user',42)}</span>${person.cover?.thumbnail ? `<img src="${esc(person.cover.thumbnail)}" alt="${esc(person.name)}的相册封面" loading="lazy" decoding="async">` : ''}<span class="person-album-count">${person.photo_count.toLocaleString('zh-CN')} 张</span></span>
        <span class="person-album-title">${icon('folder',16)}<b>${esc(person.name)}</b></span>
      </button>
      ${state.user.role === 'owner' ? `<div class="person-album-actions"><button class="text-button" data-person-cover="${person.id}" title="选择 ${esc(person.name)} 的封面">${icon('image',14)} 设置封面</button><button class="icon-button" data-rename-person="${person.id}" title="重命名 ${esc(person.name)}" aria-label="重命名 ${esc(person.name)}">${icon('edit',15)}</button><button class="icon-button" data-delete-person="${person.id}" title="删除人物 ${esc(person.name)}" aria-label="删除人物 ${esc(person.name)}">${icon('trash',14)}</button></div>` : ''}
    </article>`;
  }
  async function load(reset = false) {
    if (busy || (!reset && (loading || nextOffset === null))) return;
    const current = reset ? ++generation : generation;
    loading = true; more.textContent = '正在加载人物…';
    if (reset) { people = []; nextOffset = 0; grid.innerHTML = ''; loadedSearch = search.value.trim(); }
    try {
      const data = await api('/api/people?limit=48&offset='+nextOffset+'&search='+encodeURIComponent(search.value.trim()));
      if (!view.isConnected || current !== generation) return;
      people.push(...data.people); total = data.total; nextOffset = data.nextOffset;
      data.people.forEach(person => { if (selected.has(person.id)) selected.set(person.id, person); });
      grid.insertAdjacentHTML('beforeend',data.people.map(card).join(''));
      view.querySelector('.collection-toolbar strong').textContent = total.toLocaleString('zh-CN')+' 个人物相册';
      if (!people.length) grid.innerHTML = search.value.trim() ? '<p class="muted">没有找到这个人物。</p>' : empty('user','还没有人物相册','人物识别完成后，会自动整理出照片相册。');
      more.innerHTML = nextOffset !== null ? '<button class="button button-secondary">加载更多人物（'+people.length+' / '+total+'）</button>' : '';
      more.querySelector('button')?.addEventListener('click',()=>load());
    } catch (error) {
      if (!view.isConnected || current !== generation) return;
      more.innerHTML = '<button class="button button-secondary">加载失败，点击重试</button>';
      more.querySelector('button').addEventListener('click',()=>load()); toast(error.message,'error');
    } finally { if (current === generation) { loading = false; syncSelection(); } }
  }
  const replaceCard = person => { const element = grid.querySelector('[data-person-card="'+person.id+'"]'); if (element) element.outerHTML = card(person); };
  search.addEventListener('input',()=>{ clearTimeout(timer); generation++; timer = setTimeout(()=>load(true),250); });
  function selectPerson(person, checked) {
    if (checked && !selected.has(person.id) && selected.size >= 500) { toast('一次最多选择 500 个相册','error'); return; }
    if (checked) selected.set(person.id,person); else selected.delete(person.id);
  }
  grid.addEventListener('change',event=>{
    const input = event.target.closest('[data-select-person]'); if (!input || busy) return;
    const person = people.find(row => row.id === Number(input.dataset.selectPerson));
    if (person) selectPerson(person,input.checked);
    syncSelection();
  });
  view.querySelector('[data-select-loaded]')?.addEventListener('change',event=>{
    for (const person of people) {
      if (event.target.checked && !selected.has(person.id) && selected.size >= 500) { toast('一次最多选择 500 个相册','error'); break; }
      selectPerson(person,event.target.checked);
    }
    syncSelection();
  });
  view.querySelector('[data-clear-selection]')?.addEventListener('click',()=>{ selected.clear(); syncSelection(); });
  view.querySelector('[data-merge-selection]')?.addEventListener('click',async()=>{
    if (busy || selected.size < 2) return;
    clearTimeout(timer); busy = true; syncSelection();
    let merged = false;
    try {
      const targetPersonId = await chooseMergeTarget([...selected.values()],{esc,icon});
      if (targetPersonId === undefined || !view.isConnected) return;
      const result = await api('/api/people/merge',{method:'POST',body:JSON.stringify({personIds:[...selected.keys()],targetPersonId})});
      selected.clear(); merged = true; toast('已合并到“'+result.name+'”');
    } catch(error) { toast(error.message,'error'); }
    finally { busy = false; syncSelection(); if (view.isConnected && (merged || loading || loadedSearch !== search.value.trim())) await load(true); }
  });
  grid.addEventListener('error',event=>{ if(event.target.tagName === 'IMG') event.target.classList.add('cover-unavailable'); },true);
  grid.addEventListener('click',async event=>{
    const button = event.target.closest('button'); if (!button || busy) return;
    const id = Number(button.dataset.personId || button.dataset.renamePerson || button.dataset.personCover || button.dataset.deletePerson);
    const person = people.find(row=>row.id === id); if (!person) return;
    if (button.dataset.personId) return onOpen(person);
    try {
      if (button.dataset.renamePerson) {
        const name = await promptDialog('修改人物相册名称','人物名称',person.name); if (!name || name === person.name) return;
        const result = await api('/api/people/'+id,{method:'PATCH',body:JSON.stringify({name})}); person.name = result.name; replaceCard(person); toast('相册名称已更新');
      } else if (button.dataset.personCover) {
        const cover = await choosePersonCover(person,{api,esc,icon,toast}); if (cover === undefined) return;
        const result = await api('/api/people/'+id,{method:'PATCH',body:JSON.stringify({cover})});
        person.cover = result.cover;
        replaceCard(person); toast('人物相册封面已更新');
      } else if (button.dataset.deletePerson) {
        if (!await confirmDialog('删除人物相册','删除“'+person.name+'”的人物分组？原始照片会保留。')) return;
        await api('/api/people/'+id,{method:'DELETE'}); selected.delete(id); toast('人物相册已删除'); await load(true);
      }
    } catch(error) { toast(error.message,'error'); }
  });
  await load(true);
}

function chooseMergeTarget(people, { esc, icon }) {
  return new Promise(resolve => {
    const picker = document.createElement('dialog');
    picker.className = 'person-cover-picker person-merge-picker';
    picker.setAttribute('aria-labelledby','person-merge-title');
    people.sort((a,b) => b.photo_count-a.photo_count);
    picker.innerHTML = `<div class="cover-picker-heading"><div><h2 id="person-merge-title">合并 ${people.length} 个人物相册</h2><p class="muted">选择要保留名称和封面的相册，所有照片将归入该人物。原始照片不会移动或删除。</p></div><button class="icon-button" data-close aria-label="关闭合并窗口">${icon('close',20)}</button></div><div class="cover-picker-scroll"><div class="person-merge-options">${people.map((person,index)=>`<label class="person-merge-option"><input type="radio" name="merge-target" value="${person.id}" ${index === 0 ? 'checked' : ''}><span class="person-merge-cover">${person.cover?.thumbnail ? `<img src="${esc(person.cover.thumbnail)}" alt="" loading="lazy">` : icon('user',32)}</span><span><b>${esc(person.name)}</b><small>${person.photo_count.toLocaleString('zh-CN')} 张照片</small></span></label>`).join('')}</div></div><div class="cover-picker-footer"><span>合并后可继续修改名称和封面</span><button class="button button-secondary" data-close>取消</button><button class="button button-primary" data-confirm>确认合并</button></div>`;
    let result;
    picker.querySelectorAll('[data-close]').forEach(button=>button.addEventListener('click',()=>picker.close()));
    picker.querySelector('[data-confirm]').addEventListener('click',()=>{ result = Number(picker.querySelector('input:checked').value); picker.close(); });
    picker.addEventListener('close',()=>{ picker.remove(); resolve(result); },{once:true});
    document.body.append(picker); picker.showModal();
  });
}

function choosePersonCover(person, { api, esc, icon, toast }) {
  return new Promise(resolve => {
    const picker = document.createElement('dialog');
    picker.className = 'person-cover-picker';
    picker.setAttribute('aria-labelledby', 'person-cover-title');
    picker.innerHTML = `<div class="cover-picker-heading"><div><h2 id="person-cover-title">选择相册封面</h2><p class="muted">${esc(person.name)} · 从这个人物的照片中选择</p></div><button class="icon-button" data-close aria-label="关闭封面选择">${icon('close', 20)}</button></div><div class="cover-picker-scroll"><div class="cover-picker-grid"></div><div class="cover-picker-more" aria-live="polite"></div></div><div class="cover-picker-footer"><button class="text-button" data-auto>使用默认封面</button><span></span><button class="button button-secondary" data-close>取消</button><button class="button button-primary" data-save disabled>设为封面</button></div>`;
    document.body.append(picker);
    const controller = new AbortController(), grid = picker.querySelector('.cover-picker-grid'), more = picker.querySelector('.cover-picker-more');
    let selected, result, cursor = '', loading = false, done = false;
    const photos = [];
    const save = picker.querySelector('[data-save]');
    async function load() {
      if (loading || done) return;
      loading = true; more.textContent = '正在加载照片…';
      try {
        const data = await api(`/api/photos?personId=${person.id}&limit=48&cursor=${encodeURIComponent(cursor)}`, { signal: controller.signal });
        if (!picker.open) return;
        const start = photos.length; photos.push(...data.items);
        grid.insertAdjacentHTML('beforeend', data.items.map((photo, index) => `<button class="cover-picker-photo" data-index="${start + index}" aria-label="选择 ${esc(photo.name)}" aria-pressed="false"><img src="${esc(photo.thumbnail)}" alt="${esc(photo.name)}" loading="lazy" decoding="async"><span>${esc(new Date(photo.takenAt).toLocaleDateString('zh-CN'))}</span></button>`).join(''));
        cursor = data.nextCursor; done = !cursor;
        more.innerHTML = cursor ? '<button class="button button-secondary">加载更多照片</button>' : `<span class="muted">共 ${data.total} 张照片</span>`;
        more.querySelector('button')?.addEventListener('click', load);
      } catch (error) {
        if (controller.signal.aborted) return;
        more.innerHTML = '<button class="button button-secondary">加载失败，点击重试</button>';
        more.querySelector('button').addEventListener('click', load); toast(error.message, 'error');
      } finally { loading = false; }
    }
    grid.addEventListener('click', event => {
      const button = event.target.closest('[data-index]'); if (!button) return;
      selected = photos[Number(button.dataset.index)];
      grid.querySelectorAll('[aria-pressed]').forEach(el => el.setAttribute('aria-pressed', String(el === button)));
      save.disabled = false;
    });
    save.addEventListener('click', () => { if (selected) { result = { rootId: selected.rootId, path: selected.path }; picker.close(); } });
    picker.querySelector('[data-auto]').addEventListener('click', () => { result = null; picker.close(); });
    picker.querySelectorAll('[data-close]').forEach(button => button.addEventListener('click', () => picker.close()));
    picker.addEventListener('close', () => { controller.abort(); picker.remove(); resolve(result); }, { once: true });
    picker.showModal(); load();
  });
}
