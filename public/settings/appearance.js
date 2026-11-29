export function createAppearance({ state, api, post, toast, icon, esc, fmtSize, fmtDate, initials, empty, dialog, scope, render, loadView, loadSystem, renderNoRoots, promptDialog, confirmDialog, folderLocationField, bindFolderLocations, validateFolderLocations, folderLocationDialog, formDialog, showShare, menuDialog, albumDialog, grantLabel }) {
function syncAppearanceControls() {
  const preferences = window.HomeNASAppearance.get();
  document.querySelectorAll('[data-appearance]').forEach(input => { input.checked = preferences[input.dataset.appearance] === input.value; });
  document.querySelectorAll('.theme-picker-option').forEach(option => option.setAttribute('aria-selected', String(option.dataset.theme === preferences.theme)));
  const theme = window.HomeNASAppearance.themes.find(item => item.id === preferences.theme);
  document.querySelectorAll('.theme-picker-trigger').forEach(trigger => {
    trigger.setAttribute('aria-label', `主题：${theme.label}，${theme.description}`);
    const label = trigger.querySelector('[data-theme-current]');
    if (label) label.innerHTML = `${icon(theme.icon, 16)} ${theme.label}`;
    const description = trigger.querySelector('[data-theme-description]');
    if (description) description.textContent = theme.description;
    const swatch = trigger.querySelector('[data-theme-swatch]');
    if (swatch) swatch.className = `theme-swatch theme-swatch-mini theme-swatch-${theme.id}`;
  });
}

function renderAppearanceSettings(target) {
  target.innerHTML = `<div class="settings-section-head"><div><h2>外观</h2><p>选择你喜欢的主题和字体大小，所有界面即时生效。</p></div></div>
    <fieldset class="appearance-group"><legend>主题</legend><p>首页、文件、照片与弹窗使用统一主题。</p>
      <div class="theme-picker">
        <button type="button" class="theme-picker-trigger" aria-haspopup="listbox" aria-expanded="false">
          <span class="theme-swatch theme-swatch-mini theme-swatch-light" data-theme-swatch aria-hidden="true"><span></span><span></span></span>
          <span class="theme-picker-trigger-copy"><strong data-theme-current></strong><small data-theme-description></small></span>
          <span class="theme-picker-chevron" aria-hidden="true">${icon('down', 16)}</span>
        </button>
        <div class="theme-picker-menu" role="listbox" aria-label="选择主题" hidden>
          ${window.HomeNASAppearance.themes.map(({ id, label, description, icon: symbol }) => `<button type="button" class="theme-picker-option" role="option" aria-selected="false" data-theme="${id}"><span class="theme-swatch theme-swatch-mini theme-swatch-${id}" aria-hidden="true"><span></span><span></span></span><span class="theme-picker-option-copy"><strong>${icon(symbol, 14)} ${label}</strong><small>${description}</small></span><span class="theme-picker-option-check" aria-hidden="true">${icon('check', 16)}</span></button>`).join('')}
        </div>
      </div>
    </fieldset>
    <fieldset class="appearance-group font-size-group"><legend>字体大小</legend><p>导航、正文、按钮与提示文字同步调整。</p><div class="appearance-options font-options">
      ${[['small', '小'], ['medium', '中'], ['large', '大'], ['extra-large', '超大']].map(([value, label]) => `<label class="appearance-choice"><input type="radio" name="fontSize" value="${value}" data-appearance="fontSize"><span class="appearance-choice-body"><span class="font-sample font-sample-${value}" aria-hidden="true">Aa</span><span class="appearance-choice-label">${label}<span class="appearance-check">${icon('check', 16)}</span></span></span></label>`).join('')}
    </div></fieldset>
    <div class="appearance-preview"><span class="eyebrow">效果预览</span><h3>你的家庭空间</h3><p>文件与照片，按照你喜欢的方式呈现。</p><span class="permission-pill">设置后自动保存</span></div>
    <div class="settings-note">${icon('check', 16)} 外观偏好保存在当前浏览器，刷新或重新登录后仍然生效。</div>`;
  syncAppearanceControls();
  target.querySelectorAll('[data-appearance]').forEach(input => input.addEventListener('change', () => {
    const saved = window.HomeNASAppearance.update({ [input.dataset.appearance]: input.value });
    toast(saved ? '外观设置已保存' : '外观已生效，但浏览器未允许保存，刷新后可能重置', saved ? 'success' : 'error');
  }));
  const picker = target.querySelector('.theme-picker');
  const trigger = picker.querySelector('.theme-picker-trigger');
  const menu = picker.querySelector('.theme-picker-menu');
  const options = [...picker.querySelectorAll('.theme-picker-option')];
  const closeMenu = (restoreFocus = false) => {
    menu.hidden = true;
    trigger.setAttribute('aria-expanded', 'false');
    if (restoreFocus) trigger.focus();
  };
  const openMenu = (focusIndex = options.findIndex(option => option.getAttribute('aria-selected') === 'true')) => {
    menu.hidden = false;
    trigger.setAttribute('aria-expanded', 'true');
    options[Math.max(0, focusIndex)]?.focus();
  };
  trigger.addEventListener('click', () => menu.hidden ? openMenu() : closeMenu());
  trigger.addEventListener('keydown', event => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') { event.preventDefault(); openMenu(); }
  });
  options.forEach((option, index) => {
    option.addEventListener('click', () => {
      const saved = window.HomeNASAppearance.update({ theme: option.dataset.theme });
      closeMenu(true);
      toast(saved ? '外观设置已保存' : '外观已生效，但浏览器未允许保存，刷新后可能重置', saved ? 'success' : 'error');
    });
    option.addEventListener('keydown', event => {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        options[(index + (event.key === 'ArrowDown' ? 1 : options.length - 1)) % options.length].focus();
      } else if (event.key === 'Home' || event.key === 'End') {
        event.preventDefault(); options[event.key === 'Home' ? 0 : options.length - 1].focus();
      } else if (event.key === 'Escape') { event.preventDefault(); closeMenu(true); }
      else if (event.key === 'Tab') closeMenu();
    });
  });
  target.addEventListener('click', event => { if (!picker.contains(event.target)) closeMenu(); });
}

window.addEventListener('appearancechange', syncAppearanceControls, { signal: scope.signal });


return renderAppearanceSettings;
}
