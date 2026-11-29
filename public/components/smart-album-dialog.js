const localTime = value => {
  if (!value) return '';
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return '';
  return new Date(date.getTime() - date.getTimezoneOffset() * 60_000).toISOString().slice(0, 19);
};

export function smartAlbumDialog({ api, esc, icon, scope, album }) {
  return new Promise(resolve => {
    const query = album?.queryJson || {};
    const dialog = document.createElement('dialog');
    dialog.className = 'form-dialog smart-album-dialog';
    dialog.setAttribute('aria-labelledby', 'smart-album-title');
    const input = (name, label, value, attributes = '') => `<label>${label}<input name="${name}" value="${esc(value ?? '')}" ${attributes}></label>`;
    dialog.innerHTML = `<form><button type="button" class="dialog-close" data-cancel aria-label="关闭">${icon('close', 19)}</button><span class="eyebrow">HomeNAS</span><h2 id="smart-album-title">${album ? '编辑' : '新建'}智能相册</h2><p class="dialog-message">填写相册名称，并选择筛选条件。留空表示不限，多个条件需同时满足。</p>
      ${input('name', '相册名称', album?.name, 'required maxlength="60" autocomplete="off" autofocus')}
      <div class="smart-album-fields">
      ${input('personId', '人物 ID（可选）', query.personId, 'type="number" min="1" step="1" placeholder="不限人物"')}
      ${input('label', '场景 / 物体标签（可选）', query.label, 'maxlength="120" placeholder="例如：旅行"')}
      ${input('text', '照片中的文字（可选）', query.text, 'maxlength="120" placeholder="例如：发票"')}
      <label>GPS 位置<select name="hasLocation"><option value="">不限</option><option value="true" ${query.hasLocation === true ? 'selected' : ''}>有 GPS 位置</option><option value="false" ${query.hasLocation === false ? 'selected' : ''}>无 GPS 位置</option></select></label>
      ${input('from', '起始时间（含，可选）', localTime(query.from), 'type="datetime-local" step="1"')}
      ${input('before', '结束时间（不含，可选）', localTime(query.before), 'type="datetime-local" step="1"')}
      </div><p class="dialog-message">时间按本机时区填写。人物、自动标签和照片文字需先完成对应的 AI 分析。</p><p class="smart-album-error" role="alert" hidden></p><div class="dialog-actions"><button type="button" class="button button-secondary" data-cancel>取消</button><button type="submit" class="button button-primary" data-save>${album ? '保存修改' : '创建相册'}</button></div></form>`;
    document.body.append(dialog);
    let saving = false, saved = false;
    const form = dialog.querySelector('form');
    const errorLabel = dialog.querySelector('[role=alert]');
    const save = dialog.querySelector('[data-save]');
    const cancelButtons = dialog.querySelectorAll('[data-cancel]');
    form.addEventListener('input', () => { errorLabel.hidden = true; });
    cancelButtons.forEach(button => button.addEventListener('click', () => dialog.close()));
    dialog.addEventListener('cancel', event => { if (saving) event.preventDefault(); });
    dialog.addEventListener('close', () => { dialog.remove(); resolve(saved); }, { once: true });
    scope.onDispose(() => { if (dialog.open) dialog.close(); });
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (saving) return;
      errorLabel.hidden = true;
      const values = Object.fromEntries(new FormData(form));
      const name = values.name.trim();
      if (!name) { errorLabel.textContent = '请填写相册名称'; errorLabel.hidden = false; form.elements.name.focus(); return; }
      const next = {};
      if (values.personId) next.personId = Number(values.personId);
      for (const key of ['label', 'text']) if (values[key].trim()) next[key] = values[key].trim();
      if (values.hasLocation) next.hasLocation = values.hasLocation === 'true';
      for (const key of ['from', 'before']) if (values[key]) next[key] = new Date(values[key]).toISOString();
      if (next.from && next.before && next.from >= next.before) {
        errorLabel.textContent = '结束时间必须晚于起始时间'; errorLabel.hidden = false; return;
      }
      saving = true; save.disabled = true; save.textContent = '正在保存…';
      cancelButtons.forEach(button => { button.disabled = true; });
      try {
        await api(album ? `/api/smart-albums/${album.id}` : '/api/smart-albums', {
          method: album ? 'PATCH' : 'POST', body: JSON.stringify({ name, query: next })
        });
        if (dialog.open) { saved = true; dialog.close(); }
      } catch (error) {
        if (dialog.open) { errorLabel.textContent = error.message || '保存失败，请重试'; errorLabel.hidden = false; }
      } finally {
        saving = false; save.disabled = false; save.textContent = album ? '保存修改' : '创建相册';
        cancelButtons.forEach(button => { button.disabled = false; });
      }
    });
    dialog.showModal();
  });
}
