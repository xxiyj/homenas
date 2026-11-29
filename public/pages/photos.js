import { createPhotoViewer } from '../core/photo-viewer.js';
import { createPhotoImageCache } from '../core/photo-image-cache.js';
import { createPhotoTimeline } from '../photo-timeline.js';
import { resetPhotoFilters } from '../core/photo-filters.js';
import { renderPersonAlbums } from '../components/person-albums.js';
import { movePhotoToPerson } from '../components/person-destination.js';
import { renderChinaPhotoMap } from '../components/china-photo-map.js';
import { smartAlbumDialog } from '../components/smart-album-dialog.js';

function smartAlbumDescription(query) {
  const rules = [];
  if (query.personId !== undefined) rules.push(`人物 #${query.personId}`);
  if (query.label) rules.push(`标签：${query.label}`);
  if (query.text) rules.push(`照片文字：${query.text}`);
  if (query.hasLocation !== undefined) rules.push(query.hasLocation ? '有 GPS 位置' : '无 GPS 位置');
  if (query.from) rules.push(`拍摄于 ${new Date(query.from).toLocaleString('zh-CN')} 起`);
  if (query.before) rules.push(`拍摄于 ${new Date(query.before).toLocaleString('zh-CN')} 之前`);
  return rules.join(' · ') || '全部可访问的照片';
}

export function buildPhotos({ state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog }) {
if (state.photoImages?.owner !== state.user) { state.photoImages?.clear(); state.photoImages = createPhotoImageCache(state.user); }
const imageCache = state.photoImages;
const photoTimeline = createPhotoTimeline({ state, api, esc, icon, empty, toast, openPhoto, createAlbum, loadView, imageCache, scope, setSection: section => { state.photoSection = section; loadView(); } });

async function renderPhotos(container) {
  if (state.openPhotoTextSearch) { state.photoSection = 'text'; state.textSearch = state.openPhotoTextSearch; state.openPhotoTextSearch = ''; }
  if (state.pendingPhoto) {
    const photo = state.pendingPhoto; state.pendingPhoto = null; state.photoSection = null; resetPhotoFilters(state);
    await openPhoto(photo);
  }
  if (state.system?.photoLocationsConfigured === false) {
    container.innerHTML = `<div class="page-heading"><h1>照片</h1></div>${empty('photo', '尚未配置照片来源', state.user.role === 'owner' ? '请在“设置 → 存储目录”中选择照片来源文件夹。' : '请联系管理员设置照片来源文件夹。')}${state.user.role === 'owner' ? '<button class="button button-primary" id="configure-photo-locations">设置照片来源</button>' : ''}`;
    container.querySelector('#configure-photo-locations')?.addEventListener('click', () => { state.view = 'settings'; state.settingsSection = 'storage'; render(); });
    return;
  }
  if (!state.roots.length) return renderNoRoots(container);
  if (state.photoSection && state.photoSection !== 'timeline') return renderAIView(container, state.photoSection);
  return photoTimeline.render(container);
}

async function renderAIView(container, section) {
  disposePhotoMap();
  photoTimeline.dispose();
  const tabs = `<div class="timeline-filters photo-section-tabs">${[['timeline', '时间轴'], ['albums', '智能相册'], ['people', '人物'], ['map', '地图'], ['text', '文字']].map(([key, label]) => `<button class="button button-secondary ${section === key ? 'is-active' : ''}" data-photo-section="${key}" ${section === key ? 'aria-current="page"' : ''}>${label}</button>`).join('')}</div>`;
  container.classList.add('photo-page'); container.innerHTML = `<div class="timeline-toolbar"><div class="timeline-title"><h1>${({ albums: '智能相册', people: '人物', map: '足迹地图', text: '文字搜索' })[section]}</h1></div><div class="timeline-actions"><button class="icon-button" data-photo-section="timeline" title="返回时间轴">${icon('clock', 17)}</button></div></div>${tabs}<div class="ai-view" aria-busy="true">正在加载…</div>`;
  container.querySelectorAll('[data-photo-section]').forEach(button => button.addEventListener('click', () => { state.photoSection = button.dataset.photoSection === 'timeline' ? null : button.dataset.photoSection; if (!state.photoSection) resetPhotoFilters(state); loadView(); }));
  const view = container.querySelector('.ai-view');
  if (section === 'people') {
    await renderPersonAlbums(view, { api, state, esc, icon, empty, toast, promptDialog, confirmDialog, onOpen: person => { state.photoSection = null; resetPhotoFilters(state, { personId: String(person.id), personName: person.name }); window.scrollTo({ top: 0 }); loadView(); } });
  } else if (section === 'albums') {
    const data = await api('/api/smart-albums'); view.innerHTML = `<p>保存筛选条件，自动汇集符合条件的照片。新照片完成索引后，再打开相册就能看到，无需手动添加。</p><p class="muted">例如：“有 GPS 的旅行照片”“包含发票文字的照片”或指定日期内的人物照片。多个条件需要同时满足。人物、自动标签和文字搜索需先完成对应的 AI 分析；日期、GPS 和手动标签可直接使用。智能相册不会复制或移动原文件，删除相册也不会删除照片。</p><button class="button button-primary" id="new-smart-album">${icon('plus', 15)} 新建智能相册</button><div class="ai-list">${data.albums.map(album => `<div class="ai-list-item"><button class="ai-list-item-main" data-smart-query='${esc(JSON.stringify(album.queryJson))}'><b>${esc(album.name)}</b><span>${esc(smartAlbumDescription(album.queryJson))}</span></button><span class="ai-list-actions"><button class="icon-button" data-edit-smart="${album.id}" title="编辑">${icon('edit', 15)}</button><button class="icon-button danger-button" data-delete-smart="${album.id}" title="删除">${icon('trash', 15)}</button></span></div>`).join('') || '<p class="muted">还没有智能相册。点击“新建智能相册”，保存你经常使用的筛选条件。</p>'}</div>`;
    view.querySelector('#new-smart-album').addEventListener('click', async () => {
      if (await smartAlbumDialog({ api, esc, icon, scope })) { toast('智能相册已创建'); loadView(); }
    });
    view.querySelectorAll('[data-smart-query]').forEach(button => button.addEventListener('click', () => { const query = JSON.parse(button.dataset.smartQuery); state.photoSection = null; resetPhotoFilters(state, query); loadView(); }));
    view.querySelectorAll('[data-edit-smart]').forEach(button => button.addEventListener('click', async () => {
      const album = data.albums.find(row => row.id === Number(button.dataset.editSmart)); if (!album) return;
      if (await smartAlbumDialog({ api, esc, icon, scope, album })) { toast('智能相册已更新'); loadView(); }
    }));
    view.querySelectorAll('[data-delete-smart]').forEach(button => button.addEventListener('click', async () => {
      if (!await confirmDialog('删除智能相册', '删除这个智能相册？照片不会删除。')) return;
      try { await api(`/api/smart-albums/${button.dataset.deleteSmart}`, { method: 'DELETE' }); toast('智能相册已删除'); loadView(); }
      catch (error) { toast(error.message, 'error'); }
    }));
  } else if (section === 'map') {
    disposePhotoMap();
    disposePhotoMap = await renderChinaPhotoMap(view, { api, esc, icon, onOpen: city => { state.photoSection = null; resetPhotoFilters(state, { cityCode: city.code, cityName: city.name }); window.scrollTo({ top: 0 }); loadView(); }, onOpenPhoto: openPhoto });
  } else if (section === 'text') {
    view.innerHTML = `<form class="ai-search-form"><input name="text" type="search" placeholder="搜索照片中的文字" value="${esc(state.textSearch || '')}"><button class="button button-primary">搜索</button></form><div id="ai-text-results"></div>`;
    const form = view.querySelector('form'); const results = view.querySelector('#ai-text-results'); const search = async () => { state.textSearch = form.elements.text.value.trim(); if (!state.textSearch) return; const data = await api(`/api/photos?text=${encodeURIComponent(state.textSearch)}&limit=100`); results.innerHTML = data.items.length ? `<div class="ai-list">${data.items.map(photo => `<button class="ai-list-item" data-photo-id="${esc(`${photo.rootId}:${photo.path}`)}"><b>${esc(photo.name)}</b><span>${esc(photo.textPreview || '')}</span></button>`).join('')}</div>` : '<p class="muted">没有匹配照片。</p>'; results.querySelectorAll('[data-photo-id]').forEach(button => button.addEventListener('click', () => { const [rootId, ...pathParts] = button.dataset.photoId.split(':'); const photo = data.items.find(item => `${item.rootId}:${item.path}` === button.dataset.photoId); if (photo) openPhoto(photo); })); }; form.addEventListener('submit', event => { event.preventDefault(); search().catch(error => toast(error.message, 'error')); }); if (state.textSearch) await search();
  }
  view.setAttribute('aria-busy', 'false');
}

let closePhoto = () => {};
let disposePhotoMap = () => {};
async function openPhoto(photo) {
  closePhoto();
  const metadata = new AbortController();
  let active = true;
  state.selectedPhoto = photo;
  const photoRoot = state.roots.find(root => Number(root.id) === Number(photo.rootId));
  const pathBase = photoRoot?.path || photoRoot?.name || '';
  const pathSeparator = pathBase.includes('\\') ? '\\' : '/';
  const photoPath = pathBase ? `${pathBase.replace(/[\\/]+$/, '')}${pathSeparator}${photo.path.replace(/[\\/]/g, pathSeparator)}` : photo.path;
  const timeSource = { exif_original: '拍摄时间', exif_digitized: '数字化时间', filename: '文件名', mtime: '文件修改时间' }[photo.timeSource] || '时间来源待更新';
  const fullDate = new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23' }).format(new Date(photo.takenAt));
  const original = photo.original || `/api/photos/${photo.rootId}/original?path=${encodeURIComponent(photo.path)}`;
  dialog.className = 'photo-dialog'; dialog.innerHTML = `<button class="dialog-close" id="close-photo" title="关闭" aria-label="关闭">${icon('close', 20)}</button><div class="photo-viewer" aria-busy="true"><p class="photo-viewer-status" role="status">正在加载原图…</p></div><div class="photo-dialog-footer"><div><b class="photo-path" title="${esc(photoPath)}">${esc(photoPath)}</b><small>${esc(fullDate)} · ${esc(timeSource)} · ${fmtSize(photo.size)}</small></div><div class="photo-dialog-actions"><button class="button button-secondary" id="photo-actual-size" aria-pressed="false" disabled>原始尺寸</button><button class="button button-secondary" id="photo-rotate" title="旋转照片">↻ 旋转</button><a class="button button-secondary" href="${esc(original)}" target="_blank" rel="noopener">打开原图</a><button class="button button-secondary" id="add-to-album">${icon('plus', 15)} 加入相册</button><button class="icon-button ${photo.favorite ? 'favorite-active' : ''}" id="toggle-favorite" title="收藏">${icon('star', 19)}</button></div></div><section class="photo-ai-summary"></section>`;
  let personMoved = false;
  const onClose = () => { closePhoto(); if (personMoved) loadView(); };
  dialog.addEventListener('close', onClose, { once: true });
  const imageVersion = photo.thumbnail && new URL(photo.thumbnail, location.href).searchParams.get('v');
  const disposeViewer = createPhotoViewer({
    viewer: dialog.querySelector('.photo-viewer'), actualSize: dialog.querySelector('#photo-actual-size'),
    thumbnail: photo.thumbnail || `/api/photos/${photo.rootId}/thumbnail?path=${encodeURIComponent(photo.path)}`,
    preview: `/api/photos/${photo.rootId}/preview?path=${encodeURIComponent(photo.path)}${imageVersion ? `&v=${encodeURIComponent(imageVersion)}` : ''}`,
    original, name: photo.name, imageCache,
  });
  dialog.querySelector('#photo-rotate').addEventListener('click', () => disposeViewer.rotate());
  closePhoto = () => {
    active = false; metadata.abort(); disposeViewer(); dialog.removeEventListener('close', onClose);
  };
  dialog.returnValue = ''; if (!dialog.open) dialog.showModal();
  dialog.querySelector('#close-photo').addEventListener('click', () => dialog.close());
  dialog.querySelector('#toggle-favorite').addEventListener('click', async () => {
    try { const result = await post('/api/photos/favorite', { rootId: photo.rootId, path: photo.path, favorite: !photo.favorite }); photo.favorite = result.favorite; dialog.querySelector('#toggle-favorite')?.classList.toggle('favorite-active', photo.favorite); photoTimeline.refresh(); }
    catch (error) { toast(error.message, 'error'); }
  });
  dialog.querySelector('#add-to-album').addEventListener('click', async () => {
    if (!state.albums.length) { const create = await confirmDialog('还没有相册', '是否先创建一个相册？'); if (create) { await createAlbum(); } return; }
    const albumId = await albumDialog(state.albums);
    if (!albumId) return;
    try { await api(`/api/albums/${albumId}/photos`, { method: 'POST', body: JSON.stringify({ rootId: photo.rootId, path: photo.path }) }); toast('照片已加入相册'); }
    catch (error) { toast(error.message, 'error'); }
  });
  function renderMetadata() {
    const locationText = photo.location ? `${Number(photo.location.latitude).toFixed(5)}, ${Number(photo.location.longitude).toFixed(5)}` : '没有 GPS 信息';
    const labels = (photo.labels || []).map(label => `<span class="access-chip">${esc(label.label)}</span>`).join('');
    dialog.querySelector('.photo-ai-summary').outerHTML = `<section class="photo-ai-summary"><div><b>AI 状态</b><span>${esc(photo.aiStatus?.status || 'disabled')}${photo.aiStatus?.error ? ` · ${esc(photo.aiStatus.error)}` : ''}</span></div><div><b>地点</b><span>${esc(locationText)} ${photo.location ? '<button type="button" class="text-button" id="photo-show-map">查看地图</button>' : ''}</span></div><div><b>人物</b><span class="photo-person-entry"><span id="photo-person-names">${(photo.people || []).map(person => esc(person.name || '未命名人物')).join('、') || '未识别'}</span>${state.user.role === 'owner' ? `<button type="button" class="button button-secondary" id="photo-move-person" ${(photo.people || []).length ? '' : 'disabled title="尚未识别到人脸，请先重新分析"'}>${icon('folder',15)} 移动到人物文件夹</button>` : ''}</span></div><div><b>标签</b><span>${labels || '暂无标签'}</span></div><div><b>文字</b><span>${photo.textPreview ? esc(photo.textPreview) : '暂无 OCR 文字'}</span></div><div class="photo-ai-actions"><button class="button button-secondary" id="photo-add-label">添加文字标签</button><button class="button button-secondary" id="photo-copy-text" ${photo.textPreview ? '' : 'disabled'}>复制 OCR 文字</button><button class="button button-secondary" id="photo-reindex-ai">重新分析</button></div></section>`;
    dialog.querySelector('#photo-move-person')?.addEventListener('click', async event => {
      const button = event.currentTarget; button.disabled = true;
      try {
        const people = await movePhotoToPerson(photo, { api, esc, icon, toast });
        if (!people) return;
        photo.people = people; personMoved = true;
        dialog.querySelector('#photo-person-names').textContent = people.map(person => person.name || '未识别人物').join('、');
      } catch(error) { toast(error.message, 'error'); }
      finally { button.disabled = false; }
    });
    dialog.querySelector('#photo-show-map')?.addEventListener('click', () => { dialog.close(); state.photoSection = 'map'; loadView(); });
    dialog.querySelector('#photo-copy-text').addEventListener('click', async () => { try { await navigator.clipboard.writeText(photo.text || photo.textPreview || ''); toast('OCR 文字已复制'); } catch { toast('复制失败', 'error'); } });
    dialog.querySelector('#photo-add-label').addEventListener('click', async () => {
      const label = prompt('添加文字标签'); if (!label?.trim()) return;
      try { await post(`/api/photos/${photo.rootId}/labels`, { path: photo.path, label: label.trim() }); photo.labels = [...(photo.labels || []), { label: label.trim(), source: 'manual' }]; toast('标签已添加'); openPhoto(photo); }
      catch (error) { toast(error.message, 'error'); }
    });
    dialog.querySelector('#photo-reindex-ai').addEventListener('click', async () => { try { await post(`/api/photos/${photo.rootId}/ai/reindex`, { path: photo.path }); toast('已加入重新分析队列'); } catch (error) { toast(error.message, 'error'); } });
  }
  renderMetadata();
  // Metadata never delays opening the image or applies to a later photo.
  api(`/api/photos/${photo.rootId}/ai?path=${encodeURIComponent(photo.path)}`, { signal: metadata.signal })
    .then(data => { if (active && dialog.open) { Object.assign(photo, data); renderMetadata(); } })
    .catch(() => {});

}

async function createAlbum() {
  const name = await promptDialog('新建相册', '给相册起个名字'); if (!name) return;
  try { await post('/api/albums', { name }); toast('相册已创建'); loadView(); }
  catch (error) { toast(error.message, 'error'); }
}


scope.onDispose(() => { closePhoto(); disposePhotoMap(); photoTimeline.dispose(); });

return renderPhotos;
}
