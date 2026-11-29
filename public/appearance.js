// Load before the stylesheet so saved preferences also apply to the first paint.
(() => {
  const storageKey = 'homenas.appearance';
  const themes = Object.freeze([
    Object.freeze({ id: 'light', label: '浅色', description: '清新绿意 · 明亮简洁', icon: 'sun', color: '#f7f9f8' }),
    Object.freeze({ id: 'dark', label: '深色', description: '沉静墨绿 · 柔和夜色', icon: 'moon', color: '#141b18' }),
    Object.freeze({ id: 'midnight', label: '午夜蓝', description: '深海蓝灰 · 冰川青光', icon: 'moon', color: '#111925' }),
    Object.freeze({ id: 'amethyst', label: '暮紫', description: '暗夜紫调 · 柔和薰衣草', icon: 'moon', color: '#1b1724' }),
    Object.freeze({ id: 'graphite', label: '石墨灰', description: '纯粹炭灰 · 清透薄荷', icon: 'moon', color: '#191b1e' }),
    Object.freeze({ id: 'espresso', label: '浓咖', description: '醇厚深棕 · 琥珀暖光', icon: 'moon', color: '#211a16' }),
    Object.freeze({ id: 'ocean', label: '海湾蓝', description: '澄澈海蓝 · 清爽通透', icon: 'waves', color: '#f3f7fc' }),
    Object.freeze({ id: 'sand', label: '暖沙', description: '温润陶棕 · 纸感暖白', icon: 'sun', color: '#faf6ef' })
  ]);
  const defaults = { theme: 'light', fontSize: 'medium' };
  const normalize = value => ({
    theme: themes.some(theme => theme.id === value?.theme) ? value.theme : defaults.theme,
    fontSize: ['small', 'medium', 'large', 'extra-large'].includes(value?.fontSize) ? value.fontSize : defaults.fontSize
  });
  const read = () => {
    try { return normalize(JSON.parse(localStorage.getItem(storageKey))); }
    catch { return { ...defaults }; }
  };
  let preferences = read();
  const apply = () => {
    document.documentElement.dataset.theme = preferences.theme;
    document.documentElement.dataset.fontSize = preferences.fontSize;
    document.querySelector('meta[name="theme-color"]')?.setAttribute('content', themes.find(theme => theme.id === preferences.theme).color);
    window.dispatchEvent(new CustomEvent('appearancechange', { detail: { ...preferences } }));
  };
  window.HomeNASAppearance = Object.freeze({
    themes,
    get: () => ({ ...preferences }),
    update: changes => {
      preferences = normalize({ ...preferences, ...changes });
      apply();
      try { localStorage.setItem(storageKey, JSON.stringify(preferences)); return true; }
      catch { return false; }
    }
  });
  window.addEventListener('storage', event => {
    if (event.key === storageKey || event.key === null) { preferences = read(); apply(); }
  });
  apply();
})();
