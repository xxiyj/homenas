// Keep metadata separately from the bounded set of rendered rows and image nodes.
export function createVirtualPhotos({ gallery, photos, tileSize, esc, icon, onEnd, imageCache }) {
  let rows = [], height = 0, columns = 1, frame, closed = false, measuredWidth = -1;
  const tiles = new Map(), rendered = new Map(), active = new Map();
  const weekday = new Intl.DateTimeFormat('zh-CN', { weekday: 'long' });
  const photoId = photo => `${photo.rootId}:${photo.path}`;
  const maxConcurrent = 300, maxPrefetch = 2, cacheLimit = 800;

  function layout() {
    const width = gallery.clientWidth, gap = window.innerWidth < 720 ? 5 : 7;
    measuredWidth = width;
    const minimum = tileSize() * (window.innerWidth < 720 ? .7 : 1);
    columns = Math.max(1, Math.floor((width + gap) / (minimum + gap)));
    const cell = Math.max(1, (width - gap * (columns - 1)) / columns);
    rows = []; height = 0; let previous, row;
    for (const photo of photos()) {
      const date = new Date(photo.takenAt);
      const day = `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, '0')}-${String(date.getDate()).padStart(2, '0')}`;
      if (day !== previous) { rows.push({ key: `day:${day}`, top: height, height: 48, day, weekday: weekday.format(date) }); height += 48; previous = day; row = null; }
      if (!row || row.photos.length === columns) { row = { key: `row:${photoId(photo)}`, top: height, height: cell + gap, photos: [] }; rows.push(row); height += row.height; }
      row.photos.push(photo);
    }
    gallery.style.height = `${height}px`; schedule();
  }
  function firstAt(y) { let lo = 0, hi = rows.length; while (lo < hi) { const mid = (lo + hi) >>> 1; if (rows[mid].top + rows[mid].height < y) lo = mid + 1; else hi = mid; } return lo; }
  function tileFor(photo) {
    const key = photoId(photo);
    let tile = tiles.get(key);
    if (tile && tile.source !== photo.thumbnail) {
      stop(tile); tile.node.remove(); tiles.delete(key); tile = null;
    }
    if (!tile) tile = imageCache?.takeThumbnail(photo.thumbnail);
    if (!tile) {
      const node = document.createElement('button');
      node.className = 'photo-tile'; node.dataset.photoId = key;
      node.setAttribute('aria-label', `查看 ${photo.name}`); node.title = photo.name;
      node.innerHTML = `<img alt="${esc(photo.name)}" decoding="async"><span class="photo-overlay"><span>${esc(photo.name)}</span><i></i></span>`;
      tile = { node, image: node.querySelector('img'), source: photo.thumbnail, loaded: false, failures: 0, retryAt: 0 };
    }
    tile.node.dataset.photoId = key;
    tile.node.classList.toggle('image-ready', tile.loaded);
    tile.node.setAttribute('aria-label', `查看 ${photo.name}`); tile.node.title = photo.name; tile.image.alt = photo.name;
    tile.node.querySelector('i').innerHTML = photo.favorite ? icon('star', 15) : '';
    // Map insertion order is the thumbnail node LRU, including detached images.
    tiles.delete(key); tiles.set(key, tile);
    return tile;
  }
  function stop(tile) {
    const cleanup = active.get(tile);
    if (cleanup) { cleanup(); active.delete(tile); tile.image.removeAttribute('src'); }
    clearTimeout(tile.retryTimer);
  }
  function start(tile, visible) {
    const image = tile.image;
    image.loading = 'eager'; image.fetchPriority = visible ? 'high' : 'low';
    const cleanup = () => { image.removeEventListener('load', loaded); image.removeEventListener('error', failed); };
    const finish = () => { cleanup(); active.delete(tile); schedule(); };
    const loaded = () => { tile.loaded = true; tile.node.classList.add('image-ready'); tile.node.classList.remove('image-error'); finish(); };
    const failed = () => {
      tile.failures++;
      if (tile.failures >= 3) tile.node.classList.add('image-error');
      else {
        tile.retryAt = Date.now() + 350 * tile.failures;
        tile.retryTimer = setTimeout(schedule, 350 * tile.failures);
      }
      finish();
    };
    active.set(tile, cleanup);
    image.addEventListener('load', loaded); image.addEventListener('error', failed);
    // Retry the stable versioned URL; an attempt number would bypass HTTP caches.
    if (tile.failures) image.removeAttribute('src');
    image.src = tile.source;
  }
  function paint() {
    frame = null; if (closed) return;
    const top = -gallery.getBoundingClientRect().top, viewport = window.innerHeight;
    const startRow = firstAt(top - viewport * .75), end = Math.min(rows.length, firstAt(top + viewport * 1.75) + 1);
    const wantedRows = new Set(), wantedTiles = new Set(), candidates = [];
    // Remove obsolete rows first, leaving every overlapping image node intact.
    for (let i = startRow; i < end; i++) wantedRows.add(rows[i].key);
    for (const [key, node] of rendered) if (!wantedRows.has(key)) { node.remove(); rendered.delete(key); }
    let previous = null;
    for (let i = startRow; i < end; i++) {
      const row = rows[i];
      let node = rendered.get(row.key);
      if (!node) {
        node = document.createElement(row.photos ? 'div' : 'header');
        node.className = `virtual-photo-row ${row.photos ? 'photo-grid' : 'photo-day-heading'}`;
        if (!row.photos) node.innerHTML = `<span class="photo-day-marker"></span><h2><time datetime="${row.day}">${row.day}</time></h2><span>${row.weekday}</span>`;
        rendered.set(row.key, node);
      }
      node.style.top = `${row.top}px`; node.style.height = `${row.height}px`;
      if (row.photos) {
        node.style.gridTemplateColumns = `repeat(${columns},minmax(0,1fr))`;
        const desired = row.photos.map(photo => tileFor(photo));
        const children = new Set(desired.map(tile => tile.node));
        for (const child of [...node.children]) if (!children.has(child)) child.remove();
        desired.forEach((tile, index) => {
          if (node.children[index] !== tile.node) node.insertBefore(tile.node, node.children[index] || null);
          wantedTiles.add(tile);
          const visible = row.top < top + viewport && row.top + row.height > top;
          const distance = Math.max(top - row.top - row.height, row.top - top - viewport, 0);
          candidates.push({ tile, visible, distance });
        });
      }
      const next = previous ? previous.nextSibling : gallery.firstChild;
      if (next !== node) gallery.insertBefore(node, next);
      previous = node;
    }
    candidates.sort((a, b) => a.distance - b.distance);
    const ready = tile => !tile.loaded && tile.failures < 3 && Date.now() >= tile.retryAt;
    let prefetching = 0;
    const requests = candidates.filter(({ tile, visible }) => ready(tile) && (visible || prefetching++ < maxPrefetch)).slice(0, maxConcurrent);
    const requestedTiles = new Set(requests.map(({ tile }) => tile));
    // Prioritize the viewport within the 300-image limit, with at most two
    // offscreen images. Scrolling cancels old work even inside overscan rows.
    for (const tile of active.keys()) if (!requestedTiles.has(tile)) stop(tile);
    for (const { tile, visible } of requests) {
      if (active.has(tile)) tile.image.fetchPriority = visible ? 'high' : 'low';
      else start(tile, visible);
    }
    for (const [key, tile] of tiles) {
      if (!wantedTiles.has(tile) && (!tile.loaded || tiles.size > cacheLimit)) { stop(tile); tile.node.remove(); tiles.delete(key); }
    }
    if (height - top < viewport * 3) onEnd();
  }
  function schedule() { if (!closed && frame == null) frame = requestAnimationFrame(paint); }
  window.addEventListener('scroll', schedule, { passive: true });
  const resize = new ResizeObserver(() => { if (gallery.clientWidth !== measuredWidth) layout(); }); resize.observe(gallery);
  window.addEventListener('resize', layout);
  function scrollToRow(row, offset = 0) {
    if (!row || closed) return false;
    window.scrollTo({ top: window.scrollY + gallery.getBoundingClientRect().top + row.top - offset, behavior: 'instant' });
    schedule();
    return true;
  }
  return { update: layout,
    scrollToYear: year => {
      const topbar = gallery.closest('.main-area')?.querySelector('.topbar');
      const offset = topbar ? topbar.getBoundingClientRect().height + 12 : 0;
      return scrollToRow(rows.find(row => row.day?.startsWith(`${year}-`)), offset);
    },
    scrollToPhoto: (id, offset) => scrollToRow(rows.find(row => row.photos?.some(photo => photoId(photo) === id)), offset),
    dispose() {
    if (closed) return;
    closed = true; resize.disconnect(); cancelAnimationFrame(frame);
    for (const tile of tiles.values()) {
      stop(tile); tile.node.remove();
      if (tile.loaded) imageCache?.putThumbnail(tile.source, tile);
    }
    tiles.clear(); rendered.clear(); window.removeEventListener('scroll', schedule); window.removeEventListener('resize', layout);
  } };
}
