import { openPhotoImport } from './components/photo-import.js';
import { createVirtualPhotos } from './core/virtual-photos.js';
import { resetPhotoFilters, describePhotoFilters } from './core/photo-filters.js';
export function createPhotoTimeline({ state, api, esc, icon, empty, toast, openPhoto, createAlbum, loadView, setSection, imageCache, scope }) {
  const pageSize = 96;
  let year = null;
  let tileSize = state.tileSize || 140;
  let observer, virtual, controller;
  let generation = 0;

  function dispose() {
    generation++;
    observer?.disconnect(); virtual?.dispose(); controller?.abort();
  }

  function params(page, summary = false) {
    const query = new URLSearchParams({ cursor: page || '', limit: pageSize, favorite: state.favoriteOnly ? '1' : '0' });
    query.set('timeZone', Intl.DateTimeFormat().resolvedOptions().timeZone);
    if (state.albumId) query.set('albumId', state.albumId);
    if (state.personId) query.set('personId', state.personId);
    if (state.cityCode) query.set('cityCode', state.cityCode);
    if (state.label) query.set('label', state.label);
    if (state.text) query.set('text', state.text);
    if (state.hasLocation !== undefined) query.set('hasLocation', state.hasLocation ? '1' : '0');
    if (state.from) query.set('from', state.from);
    if (state.before) query.set('before', state.before);
    if (summary) {
      query.set('timeline', '1');
      query.set('timeZone', Intl.DateTimeFormat().resolvedOptions().timeZone);
    }
    return query;
  }

  async function render(container) {
    dispose();
    state.year = year = null;
    const current = generation;
    controller = new AbortController();
    const request = url => api(url, { signal: controller.signal });
    const [albums, result] = await Promise.all([request('/api/albums'), request(`/api/photos?${params(0, true)}`)]);
    if (current !== generation || state.view !== 'photos' || !container.isConnected) return;
    state.albums = albums.albums;
    state.photos = result.items;
    state.photoTotal = result.total;
    const total = result.total;
    const years = result.years || [];
    const libraryCount = years.reduce((sum, entry) => sum + entry.count, 0);
    let nextCursor = result.nextCursor;
    let firstPage = 0, navigation = 0;
    const byId = new Map(state.photos.map(photo => [`${photo.rootId}:${photo.path}`, photo]));
    let loading = false;
    container.classList.add('photo-page');
    container.style.setProperty('--photo-size', `${tileSize}px`);
    container.innerHTML = `
      <div class="timeline-toolbar">
        <div class="timeline-title">${state.personId || state.cityCode ? `<button class="icon-button" id="photo-back-collection" title="${state.personId ? '返回人物相册' : '返回地图'}" aria-label="${state.personId ? '返回人物相册' : '返回地图'}">${icon('chevron', 17)}</button>` : ''}<h1>${esc(state.personId ? state.personName || '人物相册' : state.cityCode ? state.cityName || '城市照片' : '时间轴')}</h1><span>共 ${libraryCount.toLocaleString('zh-CN')} 张</span></div>
        <div class="timeline-actions">
          <button class="button button-secondary" id="photo-import">${icon('upload', 15)} 导入照片</button>
          <button class="icon-button" id="photo-refresh" title="刷新照片" aria-label="刷新照片">${icon('refresh', 17)}</button>
          <button class="icon-button timeline-zoom" id="photo-smaller" title="缩小缩略图" aria-label="缩小缩略图">${icon('minus', 17)}</button>
          <button class="icon-button timeline-zoom" id="photo-larger" title="放大缩略图" aria-label="放大缩略图">${icon('plus', 17)}</button>
          <button class="button button-secondary" id="create-album">${icon('plus', 15)} 新建相册</button>
        </div>
      </div>
      <div class="timeline-filters">
        <div class="segmented-control">
          <button id="all-photos" class="${state.favoriteOnly ? '' : 'selected'}">${icon('clock', 15)} 时间轴</button>
          <button id="favorite-photos" class="${state.favoriteOnly ? 'selected' : ''}">${icon('star', 15)} 收藏</button>
        </div>
        <div class="timeline-navigation" role="group" aria-label="照片视图">
          <button class="button button-secondary" data-photo-section="albums">智能相册</button><button class="button button-secondary" data-photo-section="people">人物</button><button class="button button-secondary" data-photo-section="map">地图</button><button class="button button-secondary" data-photo-section="text">文字</button>
        </div>
        <label class="album-select-wrap">相册<select id="album-select"><option value="">全部照片</option>${state.albums.map(album => `<option value="${album.id}" ${Number(state.albumId) === album.id ? 'selected' : ''}>${esc(album.name)} (${album.photo_count})</option>`).join('')}</select>${icon('down', 14)}</label>
        <span class="timeline-order">从新到旧</span>
      </div>
      ${describePhotoFilters(state) ? `<div class="timeline-filters"><span>${esc(describePhotoFilters(state))}</span><button class="text-button" id="clear-photo-filters">清除筛选</button></div>` : ''}
      <div class="timeline-load" id="timeline-previous" style="display:none" aria-live="polite"></div>
      <div class="photo-timeline" id="photo-timeline"></div>
      <div class="timeline-load" id="timeline-load" aria-live="polite"></div>
      <nav class="timeline-years" aria-label="按年份浏览照片">
        <button data-year="" class="active" aria-current="true" title="回到时间轴顶部">全部</button>
        ${years.map(entry => `<button data-year="${entry.year}" class="${year === entry.year ? 'active' : ''}" ${year === entry.year ? 'aria-current="true"' : ''} title="${entry.year} 年 · ${entry.count} 张">${entry.year}</button>`).join('')}
      </nav>`;
    container.querySelector('#photo-import').onclick=()=>openPhotoImport({state,esc,toast,onDispose:fn=>scope.onDispose(fn)});
    const gallery = container.querySelector('#photo-timeline');
    const load = container.querySelector('#timeline-load');
    const previousLoad = container.querySelector('#timeline-previous');

    virtual = createVirtualPhotos({ gallery, photos: () => state.photos, tileSize: () => tileSize, esc, icon, onEnd: () => more(), imageCache });

    function updateLoad() {
      observer?.disconnect();
      previousLoad.style.display = firstPage ? '' : 'none';
      if (firstPage) {
        previousLoad.innerHTML = '<button class="button button-secondary">加载较新的照片</button>';
        previousLoad.querySelector('button').addEventListener('click', () => more(true));
      }
      if (nextCursor) {
        load.innerHTML = '<button class="button button-secondary" id="photo-more">加载更多照片</button>';
        load.querySelector('button').addEventListener('click', () => more());
      } else load.innerHTML = total ? `<span>${firstPage ? '已浏览到最早的照片' : '已浏览全部照片'}</span>` : '';
      observer = new IntersectionObserver(entries => {
        const entry = entries.find(entry => entry.isIntersecting);
        if (entry) more(entry.target === previousLoad);
      }, { rootMargin: '300px' });
      if (firstPage) observer.observe(previousLoad);
      if (nextCursor) observer.observe(load);
    }

    async function more(newer = false) {
      if (loading || current !== generation || (newer ? !firstPage : !nextCursor)) return;
      const position = navigation;
      loading = true;
      observer?.disconnect();
      const status = newer ? previousLoad : load;
      status.textContent = '正在加载照片…';
      try {
        const query = params(newer ? '' : nextCursor);
        if (newer) query.set('page', firstPage - 1);
        const next = await request(`/api/photos?${query}`);
        if (current !== generation || position !== navigation || !container.isConnected) return;
        const anchor = newer ? [...gallery.querySelectorAll('[data-photo-id]')].find(node => node.getBoundingClientRect().bottom > 0) : null;
        const anchorTop = anchor?.getBoundingClientRect().top;
        if (newer) { firstPage--; state.photos.unshift(...next.items); }
        else { nextCursor = next.nextCursor; state.photos.push(...next.items); }
        for (const photo of next.items) byId.set(`${photo.rootId}:${photo.path}`, photo);
        previousLoad.style.display = firstPage ? '' : 'none';
        virtual.update();
        if (anchor) virtual.scrollToPhoto(anchor.dataset.photoId, anchorTop);
        loading = false;
        updateLoad();
      } catch (error) {
        if (current !== generation || position !== navigation || !container.isConnected) return;
        status.innerHTML = '<button class="button button-secondary">加载失败，点击重试</button>';
        status.querySelector('button').addEventListener('click', () => more(newer));
        toast(error.message, 'error');
      } finally { if (position === navigation) loading = false; }
    }

    function selectYear(value) {
      year = value;
      container.querySelectorAll('[data-year]').forEach(button => {
        const selected = (Number(button.dataset.year) || null) === year;
        button.classList.toggle('active', selected);
        if (selected) button.setAttribute('aria-current', 'true');
        else button.removeAttribute('aria-current');
      });
    }

    async function jumpToYear(value) {
      const offset = value ? years.filter(entry => entry.year > value).reduce((sum, entry) => sum + entry.count, 0) : 0;
      const page = Math.floor(offset / pageSize);
      const position = ++navigation;
      const previousYear = year;
      controller.abort(); controller = new AbortController();
      observer?.disconnect();
      if (page >= firstPage && offset < firstPage * pageSize + state.photos.length) {
        loading = false;
        selectYear(value);
        if (value) virtual.scrollToYear(value);
        else window.scrollTo({ top: 0, behavior: 'instant' });
        updateLoad();
        return;
      }
      loading = true;
      selectYear(value);
      load.textContent = value ? `正在跳转到 ${value} 年…` : '正在回到时间轴顶部…';
      try {
        const query = params(''); query.set('page', page);
        const next = await request(`/api/photos?${query}`);
        if (current !== generation || position !== navigation || !container.isConnected) return;
        firstPage = page; nextCursor = next.nextCursor;
        state.photos = next.items;
        byId.clear();
        for (const photo of next.items) byId.set(`${photo.rootId}:${photo.path}`, photo);
        previousLoad.style.display = firstPage ? '' : 'none';
        virtual.update();
        if (value) virtual.scrollToYear(value);
        else window.scrollTo({ top: 0, behavior: 'instant' });
      } catch (error) {
        if (current !== generation || position !== navigation || !container.isConnected) return;
        selectYear(previousYear);
        toast(error.message, 'error');
      } finally {
        if (current === generation && position === navigation && container.isConnected) {
          loading = false; updateLoad();
        }
      }
    }

    virtual.update();
    if (!state.photos.length) gallery.innerHTML = empty('photo', state.albumId ? '相册中还没有照片' : state.favoriteOnly ? '还没有收藏照片' : '照片正在整理中', '照片索引完成后会显示在这里。');
    updateLoad();
    gallery.addEventListener('click', event => {
      const tile = event.target.closest('[data-photo-id]');
      if (tile) openPhoto(byId.get(tile.dataset.photoId));
    });
    const reset = () => { state.year = year = null; window.scrollTo({ top: 0 }); loadView(); };
    container.querySelector('#all-photos').addEventListener('click', () => { resetPhotoFilters(state); reset(); });
    container.querySelector('#photo-back-collection')?.addEventListener('click', () => { const section = state.personId ? 'people' : 'map'; resetPhotoFilters(state); setSection?.(section); });
    container.querySelector('#clear-photo-filters')?.addEventListener('click', () => { resetPhotoFilters(state); reset(); });
    container.querySelector('#favorite-photos').addEventListener('click', () => { resetPhotoFilters(state, { favoriteOnly: true }); reset(); });
    container.querySelector('#album-select').addEventListener('change', event => { resetPhotoFilters(state, { albumId: event.target.value || null }); reset(); });
    container.querySelector('#create-album').addEventListener('click', createAlbum);
    container.querySelectorAll('[data-photo-section]').forEach(button => button.addEventListener('click', () => setSection?.(button.dataset.photoSection)));
    container.querySelector('#photo-refresh').addEventListener('click', () => loadView());
    const zoom = amount => {
      tileSize = Math.max(96, Math.min(240, tileSize + amount));
      state.tileSize = tileSize;
      container.style.setProperty('--photo-size', `${tileSize}px`);
      virtual.update();
      container.querySelector('#photo-smaller').disabled = tileSize === 96;
      container.querySelector('#photo-larger').disabled = tileSize === 240;
    };
    zoom(0);
    container.querySelector('#photo-smaller').addEventListener('click', () => zoom(-24));
    container.querySelector('#photo-larger').addEventListener('click', () => zoom(24));
    container.querySelectorAll('[data-year]').forEach(button => button.addEventListener('click', () => {
      jumpToYear(Number(button.dataset.year) || null);
    }));
  }
  return { render, dispose, refresh: () => virtual?.update() };
}
