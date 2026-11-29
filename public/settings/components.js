export async function renderComponentSettings(target, component, { api, post, toast, scope }) {
  const name = component === 'ai' ? '照片 AI' : 'FRP';
  target.innerHTML = `<section class="native-section"><div class="native-section-title"><h3>${name} 组件</h3><p>按需下载并校验；安装后可在本页配置和使用。</p></div><div class="native-component"><div class="native-setting-copy"><b>${name} <span class="native-component-state" data-state="${component}"></span></b><small>${component === 'ai' ? '提供本机人物、文字和场景识别。' : '提供连接 VPS 的隧道客户端，也可使用自行安装的程序。'}</small></div><button type="button" class="button button-secondary" data-install="${component}">下载 / 重试</button></div><p class="native-progress" role="status" aria-live="polite"></p></section>`;
  const button = target.querySelector('[data-install]'), badge = target.querySelector('[data-state]'), progress = target.querySelector('.native-progress');
  const alive = () => !scope.signal.aborted && target.isConnected;
  let timer, requesting = false, lastStatus;
  const show = status => {
    if (!alive()) return;
    lastStatus = status;
    const installed = Boolean(status[component === 'ai' ? 'aiInstalled' : 'frpcInstalled']);
    badge.textContent = installed ? '已安装' : '未安装';
    badge.classList.toggle('installed', installed);
    const downloading = status.state === 'downloading';
    button.disabled = requesting || downloading;
    button.textContent = downloading && status.component === component ? '正在下载…' : installed ? '重新校验 / 下载' : '下载 / 重试';
    const labels = { downloading: '正在下载', installed: '安装完成', failed: '安装失败，可重试' };
    progress.textContent = status.component === component ? [labels[status.state] || '', Number.isFinite(status.progress) ? `${Math.round(status.progress)}%` : '', status.error || ''].filter(Boolean).join(' · ') : downloading ? `正在下载${status.component === 'ai' ? '照片 AI' : 'FRP'}组件，请完成后再试。` : installed ? '组件已就绪。' : '尚未安装，可按需下载。';
  };
  const refresh = async () => {
    if (!alive()) return;
    try { show(await api('/api/settings/components')); }
    catch (error) { if (alive()) progress.textContent = error.message; }
    if (alive()) timer = setTimeout(refresh, 1500);
  };
  scope.onDispose(() => clearTimeout(timer));
  button.addEventListener('click', async () => {
    if (button.disabled) return;
    requesting = true; button.disabled = true;
    try { show(await post('/api/settings/components', { component })); }
    catch (error) { if (alive()) { progress.textContent = error.message; toast(error.message, 'error'); } }
    finally { requesting = false; if (alive()) button.disabled = lastStatus?.state === 'downloading'; }
  });
  await refresh();
}
