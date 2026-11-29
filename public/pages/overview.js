import { buildHealth } from './health.js';
import { buildTransfers } from './transfers.js';

export function buildOverview({ state, api, toast, icon, esc, fmtSize, fmtDate, scope, render, loadSystem, filesState }) {
async function renderOverview(container) {
  await loadSystem();
  if (scope.signal.aborted) return;
  const disks = [...new Map(state.roots.filter(r => r.health?.online && r.health.totalBytes).map(r => [r.health.diskId || r.id, r.health])).values()];
  const diskTotal = disks.reduce((n, d) => n + d.totalBytes, 0), diskAvailable = disks.reduce((n, d) => n + d.availableBytes, 0);
  const offline = state.roots.filter(r => !r.health?.online).length;
  const lowSpace = disks.some(d => d.totalBytes && d.availableBytes / d.totalBytes <= 0.1);
  const size = fmtSize;
  const used = diskTotal ? Math.round((diskTotal - diskAvailable) / diskTotal * 100) : 0;
  const greeting = new Date().getHours() < 12 ? '上午好' : new Date().getHours() < 18 ? '下午好' : '晚上好';
  container.innerHTML = `<div class="page-heading home-heading"><div><div class="eyebrow">${new Intl.DateTimeFormat('zh-CN', { weekday: 'long', month: 'long', day: 'numeric' }).format(new Date())} · ${greeting}，${esc(state.user.username)}</div><h1>首页</h1><p class="muted">${state.system?.indexing ? '照片索引正在更新' : '你的家庭文件空间'}</p></div><button class="button button-secondary" data-view="settings">${icon('settings', 16)} 管理空间</button></div><div class="overview-grid"><article class="storage-panel"><div class="panel-topline"><div><span class="eyebrow">存储空间</span><h2>${diskTotal ? `${size(diskAvailable)} 可用` : '容量暂不可读'}</h2></div><span class="storage-icon">${icon('folder', 22)}</span></div><div class="storage-info"><span>${diskTotal ? `共 ${size(diskTotal)}` : '检查共享目录与磁盘'}</span><span class="dot-separator"></span><strong>${state.roots.filter(r => r.health?.online).length}/${state.roots.length}</strong><span>个目录在线</span></div><div class="storage-bar"><i class="${lowSpace ? 'low-space' : ''}" style="width:${used}%"></i></div><div class="storage-foot"><span>${offline ? `${offline} 个目录离线` : lowSpace ? '可用空间低于 10%' : `${state.roots.length} 个共享目录`}</span><button class="text-button" id="home-storage-details">空间详情 ${icon('arrow', 14)}</button></div></article><article class="access-panel"></article></div><div class="section-heading"><div><h2>常用功能</h2><p>快速进入文件与内容</p></div></div><div class="quick-grid"><button class="quick-card quick-files" data-view="files"><span class="quick-symbol">${icon('folder', 21)}</span><span class="quick-card-copy"><b>文件</b><small>${state.roots.length ? `${state.roots.length} 个共享目录` : '添加共享目录'}</small></span>${icon('arrow', 17)}</button><button class="quick-card quick-photos" data-view="photos"><span class="quick-symbol">${icon('photo', 21)}</span><span class="quick-card-copy"><b>照片</b><small>${state.system?.photoCount || 0} 张已索引</small></span>${icon('arrow', 17)}</button><button class="quick-card" data-view="notes"><span class="quick-symbol">${icon('edit', 21)}</span><span class="quick-card-copy"><b>记事本</b><small>打开家庭记事</small></span>${icon('arrow', 17)}</button></div><section class="home-section" id="home-transfers"><div id="overview-transfers"></div></section><details class="feature-panel home-details" id="home-health"><summary><span><b>存储详情与空间工具</b><small>磁盘和共享目录明细、空间分析、应用自检</small></span></summary><div id="overview-health"></div></details><div class="home-secondary-grid"><details class="feature-panel home-details"><summary><span><b>收藏文件夹</b><small>常用目录快捷入口</small></span></summary><div id="overview-bookmarks" aria-live="polite">正在读取…</div></details>${state.user.role==='owner'?'<details class="feature-panel home-details"><summary><span><b>最近通知</b><small>需要关注的运行事件</small></span></summary><div id="overview-recent" aria-live="polite">正在读取…</div><button class="text-button" id="overview-notices">查看通知中心</button></details>':''}</div>`;
  container.querySelector('.access-panel').innerHTML = `<div class="panel-topline"><div><span class="eyebrow">远程访问</span><h2 id="overview-access-title">正在读取连接状态</h2></div><span class="access-status">${icon('wifi', 19)}</span></div><p id="overview-access-detail" role="status">正在读取外网连接设置…</p><div class="access-actions">${state.user.role === 'owner' ? '<label class="access-toggle"><span>外网访问</span><span class="settings-switch"><input id="overview-access-switch" type="checkbox" role="switch" aria-label="启用外网访问" aria-describedby="overview-access-detail" disabled><span aria-hidden="true"></span></span></label>' : '<span class="muted">由所有者管理外网连接</span>'}<button class="text-button" data-view="settings" data-section="connectivity">连接设置 ${icon('arrow', 14)}</button></div>`;
  container.querySelectorAll('[data-view]').forEach(el => el.addEventListener('click', () => {
    if (el.dataset.section) state.settingsSection = el.dataset.section;
    state.view = el.dataset.view; render();
  }));
  container.querySelector('#home-storage-details').addEventListener('click', () => { const details=container.querySelector('#home-health'); details.open=true; details.scrollIntoView({behavior:'smooth',block:'start'}); });
  void buildTransfers({ state, api, esc, fmtSize, fmtDate, toast, scope })(container.querySelector('#overview-transfers'));
  void buildHealth({ state, api, scope, esc, icon, fmtSize, toast })(container.querySelector('#overview-health'));
  async function bookmarks(){
    const target=container.querySelector('#overview-bookmarks');
    try{const data=await api('/api/bookmarks');if(scope.signal.aborted)return;
      target.innerHTML=data.items.map((item,i)=>`<article class="feature-row"><button class="text-button" data-bookmark="${i}">${esc(item.rootName)} / ${esc(item.path || '根目录')}</button><button class="text-button" data-remove-bookmark="${i}" aria-label="移除收藏">移除</button></article>`).join('')||'<p class="muted">在文件夹的“更多操作”中收藏常用目录。</p>';
      target.querySelectorAll('[data-bookmark]').forEach(button=>button.onclick=()=>{const item=data.items[Number(button.dataset.bookmark)];state.activeRoot=state.roots.find(r=>r.id===item.rootId);filesState.folder=item.path;filesState.fileFilter='';filesState.filePage=0;state.view='files';render();});
      target.querySelectorAll('[data-remove-bookmark]').forEach(button=>button.onclick=async()=>{try{await api(`/api/bookmarks/${data.items[Number(button.dataset.removeBookmark)].id}`,{method:'DELETE'});await bookmarks();}catch(e){toast(e.message,'error');}});
    }catch(e){if(!scope.signal.aborted)target.textContent=e.message;}
  }
  void bookmarks();
  if(state.user.role==='owner'){
    container.querySelector('#overview-notices').onclick=()=>{state.view='activity';render();};
    void (async()=>{const target=container.querySelector('#overview-recent');try{const data=await api('/api/activity');if(scope.signal.aborted)return;
      target.innerHTML=data.notifications.filter(n=>n.active).slice(0,3).map(n=>`<article class="feature-row"><div><b>${esc(n.title)}</b><small>${esc(n.detail)}</small></div></article>`).join('')||'<p class="muted">暂无异常通知。</p>';
    }catch(e){if(!scope.signal.aborted)target.textContent=e.message;}})();
  }
  const title = container.querySelector('#overview-access-title');
  const detail = container.querySelector('#overview-access-detail');
  const badge = container.querySelector('.access-status');
  const toggle = container.querySelector('#overview-access-switch');
  if (!toggle) {
    title.textContent = state.system?.relay?.configured ? '中继已配置' : '仅限本地网络';
    detail.textContent = state.system?.relay?.configured ? '外网访问地址已配置，连接状态由所有者管理。' : '连接 VPS 中继后，可在外网访问家庭空间。';
    return;
  }
  let config, busy = false, revision = 0;
  const alive = () => !scope.signal.aborted && container.isConnected;
  const active = data => !!data.enabled || ['running', 'starting', 'retrying'].includes(data.status);
  const update = data => {
    config = data;
    const enabled = active(data);
    const configured = data.mode === 'external' ? !!data.configPath : !!data.serverAddr && Number(data.remotePort) > 0;
    toggle.checked = enabled;
    toggle.disabled = busy || (!enabled && (!data.installed || !configured));
    badge.classList.toggle('ok', data.status === 'running');
    title.textContent = data.status === 'running' ? '外网客户端运行中' : enabled ? (data.status === 'error' ? '外网连接异常' : '外网连接已启用') : '外网访问已关闭';
    detail.textContent = !enabled ? (!configured ? '先在连接设置中填写服务器信息，再开启外网访问。' : !data.installed ? '先在连接设置中安装 FRP 组件，再开启外网访问。' : '开启后可通过已保存的配置连接外网，并随 NAS 自动启动。') : data.status === 'error' ? (data.lastError || '连接启动失败，请在连接设置中检查。') : data.status === 'running' ? '客户端已启动，实际公网连通请通过外网地址确认。' : '正在等待客户端连接，可在连接设置中查看详情。';
  };
  const refresh = async () => {
    const current = revision;
    try {
      const data = await api('/api/settings/frpc');
      if (alive() && !busy && current === revision) update(data);
    } catch (error) {
      if (!alive() || busy || current !== revision) return;
      config = null;
      toggle.disabled = true;
      title.textContent = '连接状态暂不可用';
      detail.textContent = error.message;
    }
  };
  toggle.addEventListener('change', async () => {
    if (busy || !config) return;
    const enabled = toggle.checked;
    revision++; busy = true; toggle.disabled = true;
    title.textContent = enabled ? '正在开启外网访问' : '正在关闭外网访问';
    detail.textContent = '正在应用连接设置…';
    try {
      const data = await api('/api/settings/frpc', { method: 'PUT', body: JSON.stringify({ enabled }) });
      if (!alive()) return;
      busy = false; update(data);
      toast(enabled ? '外网连接已启用' : '外网访问已关闭');
    } catch (error) {
      if (!alive()) return;
      busy = false; update(config);
      detail.textContent = `切换失败：${error.message}`;
      toast(error.message, 'error');
    }
  });
  await refresh();
  const poll = async () => {
    while (alive()) {
      try { await scope.delay(5000); } catch { return; }
      if (!busy) await refresh();
    }
  };
  void poll();
}


return renderOverview;
}
