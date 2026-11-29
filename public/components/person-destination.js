export function movePhotoToPerson(photo, { api, esc, icon, toast }) {
  return new Promise(resolve => {
    const faces = photo.people || [];
    if (!faces.length) { toast('此照片尚未识别到人脸，请先重新分析','error'); resolve(); return; }
    const picker = document.createElement('dialog');
    picker.className = 'person-cover-picker person-destination-picker';
    picker.setAttribute('aria-labelledby','person-destination-title');
    const thumbnail = `/api/photos/${photo.rootId}/thumbnail?path=${encodeURIComponent(photo.path)}`;
    picker.innerHTML = `<div class="cover-picker-heading"><div><h2 id="person-destination-title">移动到人物文件夹</h2><p class="muted">${faces.length > 1 ? '先选择要移动的人物，再选择目标文件夹。其他人物的归属会保留。' : '更正这张照片的人物归属，原始照片的位置不变。'}</p></div><button class="icon-button" data-close aria-label="关闭人物文件夹选择">${icon('close',20)}</button></div><div class="cover-picker-scroll">${faces.length > 1 ? `<fieldset class="person-source-faces"><legend>要移动的人物</legend>${faces.map((face,index)=>`<label class="person-source-face"><input type="radio" name="source-face" value="${face.id}" ${index === 0 ? 'checked' : ''}><img src="${esc(thumbnail+'&faceId='+face.id)}" alt=""><span>${esc(face.name || '未识别人物')}</span></label>`).join('')}</fieldset>` : ''}<label class="collection-search person-destination-search">${icon('search',16)}<input type="search" placeholder="搜索人物文件夹名称" aria-label="搜索人物文件夹名称"></label><div class="person-destination-selection" role="status">请选择目标人物文件夹</div><div class="person-merge-options" data-destinations></div><div class="cover-picker-more" aria-live="polite"></div></div><div class="cover-picker-footer"><span>仅移动所选人物在这张照片中的归属</span><button class="button button-secondary" data-close>取消</button><button class="button button-primary" data-move disabled>移动到此人物文件夹</button></div>`;
    document.body.append(picker);
    const controller = new AbortController(), search = picker.querySelector('input[type="search"]');
    const grid = picker.querySelector('[data-destinations]'), more = picker.querySelector('.cover-picker-more');
    const save = picker.querySelector('[data-move]'), selection = picker.querySelector('[role="status"]');
    let source = faces[0], selected, people = [], offset = 0, generation = 0, loading = false, busy = false, timer, result;
    function updateSelection() {
      selection.textContent = selected ? '目标文件夹：'+selected.name+(selected.id === source.person_id ? '（当前所在文件夹）' : '') : '请选择目标人物文件夹';
      save.disabled = busy || !selected || selected.id === source.person_id;
      grid.querySelectorAll('input').forEach(input=>{ input.checked = Number(input.value) === selected?.id; });
    }
    async function load(reset = false) {
      if (busy || (!reset && (loading || offset === null))) return;
      const current = reset ? ++generation : generation;
      if (reset) { offset = 0; people = []; grid.innerHTML = ''; }
      loading = true; more.textContent = '正在加载人物文件夹…';
      try {
        const data = await api(`/api/people?limit=48&offset=${offset}&search=${encodeURIComponent(search.value.trim())}`,{signal:controller.signal});
        if (!picker.open || current !== generation) return;
        people.push(...data.people); offset = data.nextOffset;
        grid.insertAdjacentHTML('beforeend',data.people.map(person=>`<label class="person-merge-option"><input type="radio" name="destination-person" value="${person.id}"><span class="person-merge-cover">${person.cover?.thumbnail ? `<img src="${esc(person.cover.thumbnail)}" alt="" loading="lazy">` : icon('user',32)}</span><span><b>${esc(person.name)}</b><small>${person.photo_count.toLocaleString('zh-CN')} 张照片</small></span></label>`).join(''));
        if (!people.length) grid.innerHTML = '<p class="muted">没有找到人物文件夹，请尝试其他名称。</p>';
        more.innerHTML = offset !== null ? '<button class="button button-secondary">加载更多人物文件夹</button>' : '';
        more.querySelector('button')?.addEventListener('click',()=>load());
        updateSelection();
        if (busy) grid.querySelectorAll('input').forEach(input=>{ input.disabled = true; });
      } catch(error) {
        if (controller.signal.aborted || current !== generation) return;
        more.innerHTML = '<button class="button button-secondary">加载失败，点击重试</button>';
        more.querySelector('button').addEventListener('click',()=>load()); toast(error.message,'error');
      } finally { if (current === generation) loading = false; }
    }
    grid.addEventListener('change',event=>{
      if (busy || !event.target.matches('[name="destination-person"]')) return;
      selected = people.find(person=>person.id === Number(event.target.value)); updateSelection();
    });
    picker.querySelector('.person-source-faces')?.addEventListener('change',event=>{
      if (busy) return;
      source = faces.find(face=>face.id === Number(event.target.value)); updateSelection();
    });
    search.addEventListener('input',()=>{ clearTimeout(timer); generation++; timer = setTimeout(()=>load(true),250); });
    save.addEventListener('click',async()=>{
      if (busy || !selected || selected.id === source.person_id) return;
      busy = true; clearTimeout(timer); picker.querySelectorAll('button,input').forEach(control=>{ control.disabled = true; });
      save.textContent = '正在移动…';
      try {
        await api(`/api/photo-faces/${source.id}/assign`,{method:'POST',body:JSON.stringify({personId:selected.id}),signal:controller.signal});
        result = faces.map(face=>face.id === source.id ? {...face,person_id:selected.id,name:selected.name} : face);
        picker.close(); toast('照片已移动到“'+selected.name+'”');
      } catch(error) {
        if (!controller.signal.aborted) toast(error.message,'error');
        busy = false; picker.querySelectorAll('button,input').forEach(control=>{ control.disabled = false; }); save.textContent = '移动到此人物文件夹'; updateSelection();
      }
    });
    picker.querySelectorAll('[data-close]').forEach(button=>button.addEventListener('click',()=>{ if (!busy) picker.close(); }));
    picker.addEventListener('cancel',event=>{ if (busy) event.preventDefault(); });
    picker.addEventListener('close',()=>{ clearTimeout(timer); controller.abort(); picker.remove(); resolve(result); },{once:true});
    picker.showModal(); load(true);
  });
}
