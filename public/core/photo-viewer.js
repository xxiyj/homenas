// Keep the displayed image visible while the next resolution is loading.
export function createPhotoViewer({ viewer, actualSize, thumbnail, preview, original, name, imageCache }) {
  const status = viewer.querySelector('.photo-viewer-status');
  let displayed, displayedKind, pending, disposed = false, full = false, wantActual = false, rotation = 0;
  function releaseDisplayed() {
    if (!displayed) return;
    displayed.onclick = displayed.onload = displayed.onerror = null;
    displayed.style.transform = '';
    displayed.remove();
    if (displayedKind === 'preview' && imageCache) imageCache.putPreview(thumbnail, displayed);
    else displayed.removeAttribute('src');
    displayed = null;
  }
  function show(next, kind) {
    releaseDisplayed(); displayed = next; displayedKind = kind;
    next.onload = next.onerror = null; next.hidden = false; next.alt = name;
    viewer.append(next); full = kind === 'original'; next.onclick = toggle; applyRotation();
    applySize(); message('');
  }
  function message(text) {
    status.textContent = text; status.hidden = !text;
    viewer.setAttribute('aria-busy', String(!!text));
  }
  function applySize() {
    const actual = full && wantActual;
    viewer.classList.toggle('actual-size', actual);
    actualSize.setAttribute('aria-pressed', String(actual));
    actualSize.textContent = wantActual ? (full ? '适应窗口' : '取消原图加载') : '原始尺寸';
    if (displayed) displayed.title = actual ? '点击适应窗口' : '点击查看原始尺寸';
    viewer.scrollTo(0, 0);
  }
  function applyRotation() {
    if (displayed) displayed.style.transform = rotation ? `rotate(${rotation}deg)` : '';
  }
  function rotate(delta = 90) {
    rotation = (rotation + delta + 360) % 360;
    applyRotation();
  }
  function cancelPending() {
    if (!pending) return;
    pending.onload = pending.onerror = null;
    pending.removeAttribute('src'); pending.remove(); pending = null;
  }
  function load(url, kind) {
    cancelPending();
    const cached = kind === 'preview' && imageCache?.takePreview(thumbnail);
    if (cached) { show(cached, kind); return; }
    const next = new Image(); pending = next;
    next.alt = name; next.hidden = true; next.decoding = 'async'; next.fetchPriority = 'high';
    next.onload = () => {
      if (disposed || pending !== next) return;
      pending = null; show(next, kind);
      if (kind === 'thumbnail') { message('正在加载清晰预览…'); load(preview, 'preview'); }
      else message('');
    };
    next.onerror = () => {
      if (disposed || pending !== next) return;
      pending = null; next.remove();
      if (kind === 'thumbnail') load(preview, 'preview');
      else if (kind === 'preview') { message('正在加载原图…'); load(original, 'original'); }
      else { wantActual = false; applySize(); message('原图加载失败，请重试或打开原图。'); }
    };
    viewer.append(next); next.src = url;
  }
  function toggle() {
    wantActual = !wantActual; applySize();
    if (wantActual && !full) { message('正在加载原图…'); load(original, 'original'); }
    else if (!wantActual && !full) {
      message('正在加载清晰预览…'); load(preview, 'preview');
    }
  }
  actualSize.disabled = false; actualSize.addEventListener('click', toggle);
  const cached = imageCache?.takePreview(thumbnail);
  if (cached) show(cached, 'preview');
  else { message('正在加载照片…'); load(thumbnail, 'thumbnail'); }
  const dispose = () => {
    if (disposed) return;
    disposed = true; cancelPending(); releaseDisplayed();
    actualSize.removeEventListener('click', toggle);
  };
  return Object.assign(dispose, { rotate });
}
