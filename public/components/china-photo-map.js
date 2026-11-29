const TILE = 256;
const MIN_ZOOM = 1;
const MAX_ZOOM = 19;
const INITIAL_ZOOM = 5;
const INDEX_ZOOM = 6;
const INDEX_CELL = 64;
const INDEX_WORLD = TILE * 2 ** INDEX_ZOOM;
const INDEX_COLUMNS = Math.ceil(INDEX_WORLD / INDEX_CELL);
const tileUrl = (z, x, y) => {
  const shard = ((x + y) % 4) + 1;
  return `https://webrd0${shard}.is.autonavi.com/appmaptile?lang=zh_cn&size=1&scale=1&style=8&x=${x}&y=${y}&z=${z}`;
};
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));
function transformLatitude(x, y) {
  let value = -100 + 2*x + 3*y + .2*y*y + .1*x*y + .2*Math.sqrt(Math.abs(x));
  value += (20*Math.sin(6*x*Math.PI) + 20*Math.sin(2*x*Math.PI))*2/3;
  value += (20*Math.sin(y*Math.PI) + 40*Math.sin(y/3*Math.PI))*2/3;
  value += (160*Math.sin(y/12*Math.PI) + 320*Math.sin(y*Math.PI/30))*2/3;
  return value;
}
function transformLongitude(x, y) {
  let value = 300 + x + 2*y + .1*x*x + .1*x*y + .1*Math.sqrt(Math.abs(x));
  value += (20*Math.sin(6*x*Math.PI) + 20*Math.sin(2*x*Math.PI))*2/3;
  value += (20*Math.sin(x*Math.PI) + 40*Math.sin(x/3*Math.PI))*2/3;
  value += (150*Math.sin(x/12*Math.PI) + 300*Math.sin(x/30*Math.PI))*2/3;
  return value;
}
export function mapCoordinates(longitude, latitude) {
  if (longitude < 72.004 || longitude > 137.8347 || latitude < .8293 || latitude > 55.8271) return { longitude, latitude };
  const a = 6378245, ee = .00669342162296594323, rad = latitude * Math.PI / 180;
  let dLat = transformLatitude(longitude - 105, latitude - 35);
  let dLon = transformLongitude(longitude - 105, latitude - 35);
  const magic = 1 - ee*Math.sin(rad)**2, sqrtMagic = Math.sqrt(magic);
  dLat = dLat*180/((a*(1-ee)/(magic*sqrtMagic))*Math.PI);
  dLon = dLon*180/(a/sqrtMagic*Math.cos(rad)*Math.PI);
  return { longitude: longitude+dLon, latitude: latitude+dLat };
}
export function zoomCenterAt(center, ratio, offsetX, offsetY) {
  return {
    x: (center.x + offsetX) * ratio - offsetX,
    y: (center.y + offsetY) * ratio - offsetY
  };
}
function project(longitude, latitude, zoom) {
  ({ longitude, latitude } = mapCoordinates(longitude, latitude));
  const size = TILE * 2 ** zoom;
  const lat = clamp(latitude, -85.05112878, 85.05112878) * Math.PI / 180;
  return {
    x: (longitude + 180) / 360 * size,
    y: (1 - Math.asinh(Math.tan(lat)) / Math.PI) / 2 * size
  };
}
function unproject(x, y, zoom) {
  const size = TILE * 2 ** zoom;
  return {
    longitude: x / size * 360 - 180,
    latitude: Math.atan(Math.sinh(Math.PI * (1 - 2 * y / size))) * 180 / Math.PI
  };
}
const photoLabel = photo => photo.name || photo.path?.split(/[\\/]/).pop() || '照片';
function densestCenter(photos, zoom) {
  if (!photos.length) return project(0, 15, zoom);
  const groups = new Map();
  for (const photo of photos) {
    const point = project(photo.longitude, photo.latitude, zoom);
    const key = `${Math.floor(point.x / TILE)}:${Math.floor(point.y / TILE)}`;
    let group = groups.get(key);
    if (!group) groups.set(key, group = { x: 0, y: 0, count: 0 });
    group.x += point.x; group.y += point.y; group.count++;
  }
  const busiest = [...groups.values()].sort((a, b) => b.count - a.count)[0];
  return { x: busiest.x / busiest.count, y: busiest.y / busiest.count };
}

export async function renderChinaPhotoMap(view, { api, esc, icon, onOpen, onOpenPhoto }) {
  view.innerHTML = '<p class="muted" role="status">正在整理照片足迹…</p>';
  const data = await api('/api/photos/map?view=cities');
  if (!view.isConnected) return;
  const photos = (data.points || []).filter(photo => Number.isFinite(photo.latitude) && Number.isFinite(photo.longitude));
  const photosByPath = new Map(photos.map(photo => [`${photo.rootId}:${photo.path}`, photo]));
  const photoGrid = new Map();
  const photoRows = new Map();
  for (const photo of photos) {
    const point = project(photo.longitude, photo.latitude, INDEX_ZOOM);
    const x = Math.floor(point.x / INDEX_CELL) % INDEX_COLUMNS;
    const y = Math.floor(point.y / INDEX_CELL);
    const key = `${x}:${y}`;
    let bucket = photoGrid.get(key);
    if (!bucket) photoGrid.set(key, bucket = []);
    bucket.push(photo);
    let row = photoRows.get(y);
    if (!row) photoRows.set(y, row = []);
    row.push(photo);
  }
  const cities = data.cities || [];
  view.innerHTML = `<div class="collection-toolbar"><div><strong>${Number(data.locatedCount || 0).toLocaleString('zh-CN')} 张照片有 GPS 位置</strong><span>方形为单张照片，圆形为附近多张照片；滚轮以鼠标位置缩放，按住地图拖动</span></div><span class="map-local-note">世界地图 · 街道级缩放</span></div>
    <div class="china-map-layout"><div class="china-map-panel"><div class="china-map-controls"><button class="icon-button" data-map-zoom="1" aria-label="放大地图" title="放大地图">${icon('plus', 17)}</button><button class="icon-button" data-map-zoom="-1" aria-label="缩小地图" title="缩小地图">${icon('minus', 17)}</button><button class="button button-secondary" data-map-reset>照片最多</button><span class="map-zoom-level" aria-live="polite"></span></div>
    <div class="world-photo-map" role="application" aria-label="世界照片足迹地图" tabindex="0"><div class="world-map-tiles" aria-hidden="true"></div><div class="world-map-markers"></div></div>
    <div class="china-map-caption">照片只在本机标记；底图由高德地图提供，显示地图区域时会连接高德地图服务器。</div><a class="china-map-source" href="https://www.amap.com/" target="_blank" rel="noopener">© 高德地图</a></div>
    <aside class="city-photo-list"><div class="city-list-heading"><h2>有照片的地点</h2><label class="collection-search">${icon('search', 15)}<input type="search" aria-label="搜索照片地点" placeholder="搜索城市"></label></div><div class="city-list-items"></div></aside></div>
    <p class="muted map-location-note">地图上的照片按 GPS 坐标显示；未携带 GPS 的照片不会出现在地图上。${data.unlocatedCount ? `当前有 ${Number(data.unlocatedCount).toLocaleString('zh-CN')} 张照片没有可用位置。` : ''}</p>`;
  const map = view.querySelector('.world-photo-map');
  const tiles = view.querySelector('.world-map-tiles');
  const markers = view.querySelector('.world-map-markers');
  const zoomText = view.querySelector('.map-zoom-level');
  const plus = view.querySelector('[data-map-zoom="1"]'), minus = view.querySelector('[data-map-zoom="-1"]');
  const list = view.querySelector('.city-list-items');
  let zoom = INITIAL_ZOOM, center = densestCenter(photos, INITIAL_ZOOM), drag = null, suppressClick = false;
  let frame = 0;

  function photosInView(left, top, width, height) {
    const factor = 2 ** (INDEX_ZOOM - zoom);
    const minX = Math.floor((left - 96) * factor / INDEX_CELL);
    const maxX = Math.floor((left + width + 96) * factor / INDEX_CELL);
    const minY = clamp(Math.floor((top - 96) * factor / INDEX_CELL), 0, INDEX_COLUMNS - 1);
    const maxY = clamp(Math.floor((top + height + 96) * factor / INDEX_CELL), 0, INDEX_COLUMNS - 1);
    const columns = maxX - minX + 1;
    const result = [];
    if (columns >= INDEX_COLUMNS) {
      for (let y = minY; y <= maxY; y++) result.push(...(photoRows.get(y) || []));
      return result;
    }
    const seen = new Set();
    for (let x = minX; x <= maxX; x++) {
      const wrappedX = ((x % INDEX_COLUMNS) + INDEX_COLUMNS) % INDEX_COLUMNS;
      for (let y = minY; y <= maxY; y++) {
        const key = `${wrappedX}:${y}`;
        if (seen.has(key)) continue;
        seen.add(key);
        const bucket = photoGrid.get(key);
        if (bucket) result.push(...bucket);
      }
    }
    return result;
  }

  function visiblePoints(width, height) {
    const world = TILE * 2 ** zoom;
    const left = center.x - width / 2, top = center.y - height / 2;
    const groups = new Map();
    const markerSize = clamp(20 * 2 ** ((zoom - 5) / 3), 20, 68);
    const cell = clamp(markerSize + 18, 38, 88);
    for (const photo of photosInView(left, top, width, height)) {
      const p = project(photo.longitude, photo.latitude, zoom);
      let x = p.x;
      x += Math.round((center.x - x) / world) * world;
      const sx = x - left, sy = p.y - top;
      if (sx < -cell || sx > width + cell || sy < -cell || sy > height + cell) continue;
      const key = `${Math.floor(sx / cell)}:${Math.floor(sy / cell)}`;
      let group = groups.get(key);
      if (!group) groups.set(key, group = { x: (Math.floor(sx / cell) + .5) * cell, y: (Math.floor(sy / cell) + .5) * cell, count: 0, photo, cityCode: photo.cityCode });
      group.count++;
      if (!group.photo.thumbnail && photo.thumbnail) group.photo = photo;
      if (group.cityCode !== photo.cityCode) group.cityCode = null;
    }
    return [...groups.values()];
  }

  function renderTiles(width, height) {
    const tileZoom = Math.floor(zoom), scale = 2 ** (zoom - tileZoom);
    const tileSize = TILE * scale, worldTiles = 2 ** tileZoom;
    const world = TILE * 2 ** zoom;
    const left = center.x - width / 2, top = center.y - height / 2;
    const firstX = Math.floor(left / tileSize) - 1, lastX = Math.ceil((left + width) / tileSize) + 1;
    const firstY = Math.max(0, Math.floor(top / tileSize) - 1), lastY = Math.min(worldTiles - 1, Math.floor((top + height) / tileSize) + 1);
    const wanted = new Set(), frag = document.createDocumentFragment();
    for (let tx = firstX; tx <= lastX; tx++) for (let ty = firstY; ty <= lastY; ty++) {
      const wrappedX = ((tx % worldTiles) + worldTiles) % worldTiles, key = `${tileZoom}/${wrappedX}/${ty}`;
      wanted.add(key);
      let image = tiles.querySelector(`[data-tile="${key}"]`);
      if (!image) {
        image = document.createElement('img'); image.dataset.tile = key; image.alt = ''; image.draggable = false;
        image.src = tileUrl(tileZoom, wrappedX, ty);
      }
      image.style.width = `${tileSize}px`; image.style.height = `${tileSize}px`;
      image.style.left = `${tx * tileSize - left}px`; image.style.top = `${ty * tileSize - top}px`;
      frag.append(image);
    }
    tiles.replaceChildren(frag);
    for (const image of [...tiles.children]) if (!wanted.has(image.dataset.tile)) image.remove();
    tiles.style.setProperty('--world-width', `${world}px`);
  }

  function render() {
    frame = 0;
    const rect = map.getBoundingClientRect(), width = rect.width, height = rect.height;
    if (!width || !height) return;
    map.dataset.centerX = String(center.x); map.dataset.centerY = String(center.y); map.dataset.zoom = String(zoom);
    renderTiles(width, height);
    const groups = visiblePoints(width, height);
    markers.replaceChildren(...groups.map(group => {
      const button = document.createElement('button');
      button.type = 'button'; button.className = `world-photo-marker${group.count > 1 ? ' is-cluster' : ''}`;
      button.style.left = `${group.x}px`; button.style.top = `${group.y}px`;
      button.style.setProperty('--photo-marker-size', `${clamp(20 * 2 ** ((zoom - 5) / 3), 20, 68)}px`);
      button.dataset.photoKey = `${group.photo.rootId}:${group.photo.path}`;
      button.title = group.count > 1 ? `${group.count} 张附近的照片` : photoLabel(group.photo);
      button.setAttribute('aria-label', button.title);
      if (group.photo.thumbnail) {
        const image = document.createElement('img'); image.src = group.photo.thumbnail; image.alt = ''; image.loading = 'lazy'; button.append(image);
      } else button.classList.add('no-cover');
      if (group.count > 1) { const count = document.createElement('span'); count.textContent = group.count > 999 ? '999+' : String(group.count); button.append(count); }
      return button;
    }));
    zoomText.textContent = `z${zoom.toFixed(1)} · 最多 z${MAX_ZOOM}`;
    plus.disabled = zoom >= MAX_ZOOM; minus.disabled = zoom <= MIN_ZOOM;
  }
  function scheduleRender() { if (!frame) frame = requestAnimationFrame(render); }
  function zoomAt(next, clientX, clientY) {
    const rect = map.getBoundingClientRect();
    const px = clientX == null ? rect.width / 2 : clientX - rect.left;
    const py = clientY == null ? rect.height / 2 : clientY - rect.top;
    const previousZoom = zoom;
    zoom = clamp(next, MIN_ZOOM, MAX_ZOOM);
    const ratio = 2 ** (zoom - previousZoom);
    const anchored = zoomCenterAt(center, ratio, px - rect.width / 2, py - rect.height / 2);
    center.x = anchored.x; center.y = anchored.y;
    scheduleRender();
  }

  function drawList() {
    const keyword = view.querySelector('.city-list-heading input').value.trim().toLocaleLowerCase();
    const places = cities.filter(city => `${city.name}${city.province}`.toLocaleLowerCase().includes(keyword));
    const foreign = photos.filter(photo => !photo.cityCode && (!keyword || photoLabel(photo).toLocaleLowerCase().includes(keyword))).slice(0, 100);
    const rows = [
      ...places.map(city => ({ code: city.code, name: city.name, count: city.photoCount, photo: city.cover, city })),
      ...foreign.map(photo => ({ code: null, name: photoLabel(photo), count: 1, photo, photoKey: `${photo.rootId}:${photo.path}` }))
    ].filter(place => !keyword || place.name.toLocaleLowerCase().includes(keyword));
    list.innerHTML = rows.map(place => `<button class="city-album-row" ${place.code ? `data-city-code="${place.code}"` : `data-photo-key="${esc(place.photoKey)}"`}>${place.photo?.thumbnail ? `<img src="${esc(place.photo.thumbnail)}" alt="" loading="lazy">` : `<span class="city-cover-placeholder">${icon('image', 20)}</span>`}<span><b>${esc(place.name)}</b><small>${Number(place.count).toLocaleString('zh-CN')} 张照片</small></span>${icon('chevron', 15)}</button>`).join('') || '<p class="muted">暂无匹配的地点</p>';
  }
  drawList();
  view.querySelector('.city-list-heading input').addEventListener('input', drawList);
  function openPhoto(photo) { if (photo && onOpenPhoto) onOpenPhoto(photo); }
  list.addEventListener('click', event => {
    const row = event.target.closest('.city-album-row');
    if (!row) return;
    if (row.dataset.cityCode) { const city = cities.find(item => item.code === row.dataset.cityCode); if (city) onOpen(city); }
    else openPhoto(photosByPath.get(row.dataset.photoKey));
  });
  markers.addEventListener('click', event => { const marker = event.target.closest('.world-photo-marker'); if (marker) openPhoto(photosByPath.get(marker.dataset.photoKey)); });
  view.querySelectorAll('[data-map-zoom]').forEach(button => button.addEventListener('click', () => zoomAt(zoom + (Number(button.dataset.mapZoom) > 0 ? 1 : -1))));
  view.querySelector('[data-map-reset]').addEventListener('click', () => { zoom = INITIAL_ZOOM; center = densestCenter(photos, zoom); scheduleRender(); });
  map.addEventListener('wheel', event => { event.preventDefault(); zoomAt(zoom + (event.deltaY < 0 ? 0.35 : -0.35), event.clientX, event.clientY); }, { passive: false });
  map.addEventListener('pointerdown', event => {
    if (event.target.closest('.world-photo-marker')) return;
    if (event.button !== 0 && event.pointerType === 'mouse') return;
    drag = { x: event.clientX, y: event.clientY, center: { ...center }, moved: false };
    map.setPointerCapture(event.pointerId); map.classList.add('is-dragging'); event.preventDefault();
  });
  map.addEventListener('pointermove', event => {
    if (!drag || !map.hasPointerCapture(event.pointerId)) return;
    const scale = 2 ** zoom;
    drag.moved ||= Math.abs(event.clientX - drag.x) + Math.abs(event.clientY - drag.y) > 5;
    center.x = drag.center.x - (event.clientX - drag.x); center.y = drag.center.y - (event.clientY - drag.y);
    center.y = clamp(center.y, 0, TILE * scale);
    scheduleRender();
  });
  map.addEventListener('pointerup', event => {
    if (map.hasPointerCapture(event.pointerId)) map.releasePointerCapture(event.pointerId);
    if (drag?.moved) { suppressClick = true; setTimeout(() => { suppressClick = false; }, 0); }
    drag = null; map.classList.remove('is-dragging');
  });
  map.addEventListener('pointercancel', () => { drag = null; map.classList.remove('is-dragging'); });
  map.addEventListener('click', event => { if (suppressClick) event.preventDefault(); });
  map.addEventListener('keydown', event => {
    if (event.key === '+' || event.key === '=') zoomAt(zoom + 1);
    else if (event.key === '-') zoomAt(zoom - 1);
  });
  const resize = new ResizeObserver(scheduleRender); resize.observe(map);
  render();
  return () => { resize.disconnect(); if (frame) cancelAnimationFrame(frame); };
}
