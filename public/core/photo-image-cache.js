// Decoded images belong to the current login and are reused only after a fresh
// photo listing authorizes the item. Never retain full-resolution originals.
export function createPhotoImageCache(owner) {
  const thumbnails = new Map(), previews = new Map();
  let closed = false;
  const release = value => {
    const image = value.image || value;
    image.onload = image.onerror = image.onclick = null;
    image.removeAttribute('src');
    (value.node || image).remove();
  };
  function take(map, key) {
    const value = map.get(key); map.delete(key); return value;
  }
  function put(map, key, value, limit, pixels) {
    if (closed) { release(value); return; }
    const previous = take(map, key);
    if (previous && previous !== value) release(previous);
    map.set(key, value);
    let size = [...map.values()].reduce((sum, item) => {
      const image = item.image || item;
      return sum + image.naturalWidth * image.naturalHeight;
    }, 0);
    while (map.size > limit || size > pixels) {
      const [oldKey, old] = map.entries().next().value;
      const image = old.image || old;
      size -= image.naturalWidth * image.naturalHeight;
      map.delete(oldKey); release(old);
    }
  }
  return {
    owner,
    takeThumbnail: key => take(thumbnails, key),
    putThumbnail: (key, tile) => put(thumbnails, key, tile, 256, 32 * 1024 * 1024),
    takePreview: key => take(previews, key),
    putPreview: (key, image) => put(previews, key, image, 4, 8 * 1024 * 1024),
    clear() {
      closed = true;
      for (const map of [thumbnails, previews]) { for (const value of map.values()) release(value); map.clear(); }
    },
  };
}
