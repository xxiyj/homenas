export function buildActivity({ state, api, post, scope, esc, fmtDate, toast, render }) {
  return async container => {
    if (state.user.role !== 'owner') { container.innerHTML = '<p class="muted">运行通知由所有者查看。</p>'; return; }
    container.innerHTML = '<div class="page-heading"><div><span class="eyebrow">需要关注的事项</span><h1>通知中心</h1><p class="muted">目录离线、磁盘空间、外网连接和备份异常会保留在这里；恢复后自动更新。</p></div><button class="button button-secondary" id="notices-read">全部标为已读</button></div><section class="feature-panel" id="notices" aria-live="polite"></section>';
    async function refresh() {
      const { notifications } = await api('/api/activity');
      container.querySelector('#notices').innerHTML = notifications.length ? notifications.map((n,i) => `<article class="feature-row notice-row ${n.active ? 'notice-active' : ''}"><div><b>${n.unread ? '● ' : ''}${esc(n.title)}</b><small>${esc(n.detail)}</small><small>${n.active ? '待处理' : '已恢复'} · ${fmtDate(n.updatedAt)}</small></div><button class="button button-secondary" data-notice="${i}">查看</button></article>`).join('') : '<p class="muted">目前没有运行异常通知。</p>';
      container.querySelectorAll('[data-notice]').forEach(b => b.onclick = () => { const target = notifications[Number(b.dataset.notice)].target; if (target === 'backups') { state.view = 'settings'; state.settingsSection = 'backups'; } else state.view = target; render(); });
    }
    container.querySelector('#notices-read').onclick = async () => { try { await post('/api/activity/read', {}); await refresh(); document.querySelector('.notification-button i')?.setAttribute('hidden', ''); toast('通知已标为已读'); } catch (e) { toast(e.message,'error'); } };
    await refresh();
    void (async () => { while (!scope.signal.aborted) { try { await scope.delay(10000); await refresh(); } catch { if (scope.signal.aborted) return; } } })();
  };
}
