const project = (longitude, latitude) => [(longitude - 72) * 15, (Math.log(Math.tan(Math.PI / 4 + 55 * Math.PI / 360)) - Math.log(Math.tan(Math.PI / 4 + latitude * Math.PI / 360))) * 650 + 30];
function geometryPath(geometry) {
  const polygons = geometry.type === 'Polygon' ? [geometry.coordinates] : geometry.coordinates;
  return polygons.map(polygon => polygon.map(ring => ring.map(([lng, lat], i) => `${i ? 'L' : 'M'}${project(lng, lat).map(v => v.toFixed(2)).join(',')}`).join('') + 'Z').join('')).join('');
}
const shortName = name => name.replace(/壮族自治区|维吾尔自治区|回族自治区|自治区|特别行政区|省|市/g, '');
let preparedGeography;
async function loadGeography(api) {
  if (preparedGeography) return preparedGeography;
  const geography = await api('/data/china-map.json');
  // Cache public geometry only; photo data is fetched with current permissions.
  preparedGeography = { features: geography.features.map(feature => ({
    name: feature.name, center: feature.center, path: geometryPath(feature.geometry)
  })) };
  return preparedGeography;
}
const candidates = [];
for (let row = -8; row <= 8; row++) for (let col = -8; col <= 8; col++) candidates.push({ dx: col * 84, dy: row * 108 });
candidates.sort((a, b) => a.dx ** 2 + a.dy ** 2 - b.dx ** 2 - b.dy ** 2);

function placeCityPhotos(cities) {
  const placed = [];
  return cities.map(city => {
    const [x, y] = project(city.longitude, city.latitude);
    const position = candidates.find(({ dx, dy }) => {
      const box = { left: x + dx - 37, right: x + dx + 44, top: y + dy - 102, bottom: y + dy - 2 };
      if (box.left < 12 || box.right > 988 || box.top < 12 || box.bottom > 760) return false;
      if (placed.some(other => box.left < other.right && box.right > other.left && box.top < other.bottom && box.bottom > other.top)) return false;
      placed.push(box); return true;
    }) || { dx: 0, dy: 0 };
    return { ...city, x, y, ...position };
  });
}

export async function renderChinaPhotoMap(view, { api, esc, icon, onOpen }) {
  view.innerHTML = '<p class="muted" role="status">正在整理照片足迹，首次打开需要加载本地地图…</p>';
  const [data, geography] = await Promise.all([api('/api/photos/map?view=cities'), loadGeography(api)]);
  if (!view.isConnected) return;
  const cities = data.cities || [];
  const markers = placeCityPhotos(cities);
  view.innerHTML = `<div class="collection-toolbar"><div><strong>${cities.length} 个城市与地区 · ${Number(data.locatedCount || 0).toLocaleString('zh-CN')} 张照片</strong><span>点击城市上方的照片，查看当地的时间轴</span></div><span class="map-local-note">中国 · 照片足迹</span></div>
    <div class="china-map-layout"><div class="china-map-panel"><div class="china-map-controls"><button class="icon-button" data-map-zoom="1" aria-label="放大地图" title="放大地图">${icon('plus', 17)}</button><button class="icon-button" data-map-zoom="-1" aria-label="缩小地图" title="缩小地图">${icon('minus', 17)}</button><button class="button button-secondary" data-map-reset>全国</button></div>
    <svg class="china-photo-map" viewBox="0 0 1000 800" aria-label="中国照片城市地图"><defs><pattern id="map-grid" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M40 0H0V40" class="china-map-grid" fill="none"/></pattern></defs><rect width="1000" height="800" fill="url(#map-grid)"/>
    <g class="china-map-regions">${geography.features.map(feature => `<path d="${feature.path}" fill-rule="evenodd"><title>${esc(feature.name || '南海诸岛')}</title></path>`).join('')}</g>
    <g class="china-map-labels">${geography.features.filter(f => f.name && f.center).map(f => { const [x, y] = project(...f.center); return `<text x="${x}" y="${y}" text-anchor="middle">${esc(shortName(f.name))}</text>`; }).join('')}</g>
    <g class="china-map-markers">${[...markers].reverse().map(city => { const { x, y, dx, dy } = city; return `<g class="city-photo-marker" data-city-code="${city.code}" transform="translate(${x},${y})" role="button" tabindex="0" aria-label="查看 ${esc(city.name)} ${city.photoCount} 张照片"><title>${esc(city.name)} · ${city.photoCount} 张照片</title><path d="M0 0L${dx} ${dy - 24}" class="city-marker-stem" fill="none"/><circle r="4" class="city-marker-dot"/><g transform="translate(${dx},${dy})"><rect class="city-marker-frame" x="-33" y="-94" width="66" height="70" rx="8"/><svg x="-29" y="-90" width="58" height="58" viewBox="0 0 58 58">${city.cover?.thumbnail ? `<image href="${esc(city.cover.thumbnail)}" width="58" height="58" preserveAspectRatio="xMidYMid slice"/>` : ''}</svg><rect class="city-marker-badge" x="5" y="-98" width="36" height="19" rx="9"/><text class="city-marker-count" x="23" y="-85" text-anchor="middle">${city.photoCount > 999 ? '999+' : city.photoCount}</text><text class="city-marker-name" y="-9" text-anchor="middle">${esc(shortName(city.name))}</text></g></g>`; }).join('')}</g></svg>
    <div class="china-map-caption">${cities.length ? '拖动地图移动 · 使用 + / − 放大查看' : '暂无可归属城市的照片，带 GPS 的照片会自动显示在地图上'}</div><a class="china-map-source" href="https://datav.aliyun.com/portal/school/atlas/area_selector" target="_blank" rel="noopener">地图数据 © 阿里云 DataV</a></div>
    <aside class="city-photo-list"><div class="city-list-heading"><h2>有照片的城市</h2><label class="collection-search">${icon('search', 15)}<input type="search" aria-label="搜索照片城市" placeholder="搜索城市"></label></div><div class="city-list-items"></div></aside></div>
    <p class="muted map-location-note">根据照片的 GPS 信息整理。${data.unlocatedCount ? `另有 ${data.unlocatedCount} 张带 GPS 的照片位于境外或未匹配行政区。` : ''}未携带 GPS 信息的照片不会显示在地图上。</p>`;
  const list = view.querySelector('.city-list-items');
  function drawList() {
    const keyword = view.querySelector('.city-list-heading input').value.trim();
    const matches = cities.filter(city => `${city.name}${city.province}`.includes(keyword));
    list.innerHTML = matches.map(city => `<button class="city-album-row" data-city-code="${city.code}">${city.cover?.thumbnail ? `<img src="${esc(city.cover.thumbnail)}" alt="${esc(city.name)}的照片" loading="lazy">` : `<span class="city-cover-placeholder">${icon('image', 20)}</span>`}<span><b>${esc(city.name)}</b><small>${city.photoCount.toLocaleString('zh-CN')} 张照片</small></span>${icon('chevron', 15)}</button>`).join('') || '<p class="muted">暂无匹配的城市照片</p>';
  }
  drawList(); view.querySelector('.city-list-heading input').addEventListener('input', drawList);
  function open(target) { const city = cities.find(city => city.code === target?.dataset.cityCode); if (city) onOpen(city); }
  list.addEventListener('click', event => open(event.target.closest('[data-city-code]')));
  const svg = view.querySelector('.china-photo-map');
  let zoom = 1, panX = 0, panY = 0, drag;
  const plus = view.querySelector('[data-map-zoom="1"]'), minus = view.querySelector('[data-map-zoom="-1"]');
  function update() {
    const w = 1000 / zoom, h = 800 / zoom;
    panX = Math.max(-100, Math.min(1100 - w, panX)); panY = Math.max(-100, Math.min(900 - h, panY));
    svg.setAttribute('viewBox', `${panX} ${panY} ${w} ${h}`);
    plus.disabled = zoom >= 4; minus.disabled = zoom <= 1;
  }
  view.querySelectorAll('[data-map-zoom]').forEach(button => button.addEventListener('click', () => {
    const old = zoom; zoom = Math.max(1, Math.min(4, zoom * (Number(button.dataset.mapZoom) > 0 ? 1.5 : 1 / 1.5)));
    panX += 500 / old - 500 / zoom; panY += 400 / old - 400 / zoom;
    if (zoom === 1) panX = panY = 0; update();
  }));
  view.querySelector('[data-map-reset]').addEventListener('click', () => { zoom = 1; panX = panY = 0; update(); });
  svg.addEventListener('click', event => open(event.target.closest('[data-city-code]')));
  svg.addEventListener('keydown', event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); open(event.target.closest('[data-city-code]')); } });
  svg.addEventListener('pointerdown', event => {
    if (event.target.closest('[data-city-code]')) return;
    drag = { x: event.clientX, y: event.clientY, startX: panX, startY: panY, moved: false }; svg.setPointerCapture(event.pointerId);
  });
  svg.addEventListener('pointermove', event => {
    if (!drag || !svg.hasPointerCapture(event.pointerId)) return;
    const rect = svg.getBoundingClientRect(), scale = Math.min(rect.width / 1000, rect.height / 800) * zoom;
    drag.moved ||= Math.abs(event.clientX - drag.x) + Math.abs(event.clientY - drag.y) > 5;
    panX = drag.startX - (event.clientX - drag.x) / scale; panY = drag.startY - (event.clientY - drag.y) / scale; update();
  });
  svg.addEventListener('pointerup', event => { if (svg.hasPointerCapture(event.pointerId)) svg.releasePointerCapture(event.pointerId); drag = undefined; });
  svg.addEventListener('pointercancel', () => { drag = undefined; });
  update();
}
