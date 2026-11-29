export function buildHealth({ state, api, scope, esc, icon, fmtSize, toast }) {
  return async container => {
    container.innerHTML = `<div class="health-detail-toolbar"><span id="health-summary" class="muted" role="status">正在读取…</span><button class="button button-secondary" id="health-refresh">${icon('refresh', 16)} 刷新</button></div><div id="health-disks" class="health-disks"></div><h3 class="health-subheading">共享目录</h3><div id="health-roots"></div><section class="feature-panel health-tool-panel"><h3>空间分析</h3><p class="muted">查看文件类型、一级目录和占用最大的文件；不会自动删除文件。</p><label>共享目录 <select id="analysis-root">${state.roots.map(r => `<option value="${r.id}">${esc(r.name)}</option>`).join('')}</select></label> <button class="button button-secondary" id="analysis-run" ${state.roots.length ? '' : 'disabled'}>分析空间</button><div id="analysis-result" aria-live="polite"></div></section>${state.user.role === 'owner' ? '<section class="health-diagnostics"><h3>应用自检</h3><p class="muted">检查数据库完整性和可选组件状态。</p><button class="button button-secondary" id="health-diagnose">运行检查</button><div id="health-diagnostic-result" role="status"></div></section>' : ''}<p class="muted health-footnote">容量按磁盘卷统计；文件数据来自索引，可能延迟。此处不检测硬盘硬件故障。</p>`;
    let loading = false;
    const refresh = async () => {
      if (loading || scope.signal.aborted) return;
      loading = true;
      const button = container.querySelector('#health-refresh'); button.disabled = true;
      try {
        const data = await api('/api/system');
        if (scope.signal.aborted) return;
        const disks = new Map();
        for (const root of data.roots) {
          const h = root.health;
          if (!h?.online || !h.totalBytes) continue;
          const key = h.diskId || root.id;
          if (!disks.has(key)) disks.set(key, { ...h, names: [] });
          disks.get(key).names.push(root.name);
        }
        container.querySelector('#health-summary').textContent = `${data.indexing ? '照片索引正在更新' : '目录、容量和索引明细'} · 更新于 ${new Date().toLocaleTimeString()}`;
        container.querySelector('#health-disks').innerHTML = [...disks.values()].map(disk => {
          const used = Math.max(0, Math.min(100, (1 - disk.availableBytes / disk.totalBytes) * 100));
          return `<article class="health-disk"><h2>${esc(disk.names.join('、'))}</h2><strong>${fmtSize(disk.availableBytes)} 可用</strong><p class="muted">总容量 ${fmtSize(disk.totalBytes)} · 已用 ${used.toFixed(1)}%</p><div class="storage-bar"><i class="${used >= 90 ? 'low-space' : ''}" style="width:${used}%"></i></div>${used >= 90 ? '<p class="inline-error">可用空间不足 10%，请及时整理或扩展存储。</p>' : ''}</article>`;
        }).join('') || '<p class="muted">暂无可读取容量的磁盘卷。</p>';
        container.querySelector('#health-roots').innerHTML = `<h2>共享目录</h2><div class="health-root-list">${data.roots.map(root => `<article><div><b>${esc(root.name)}</b><span class="permission-pill">${root.health?.online ? '在线' : '离线'}</span></div><p>${root.health?.indexedFiles || 0} 个文件 · 索引大小 ${fmtSize(root.health?.indexedBytes || 0)}</p><small class="muted">${root.health?.online ? (root.health.totalBytes ? '磁盘容量可读' : '磁盘容量暂不可读') : '请检查盘符、外接磁盘或网络目录连接'}</small></article>`).join('') || '<p class="muted">还没有共享目录。</p>'}</div>`;
      } catch (error) {
        if (!scope.signal.aborted) { container.querySelector('#health-summary').textContent = `读取失败：${error.message}`; toast(error.message, 'error'); }
      } finally { loading = false; button.disabled = false; }
    };
    container.querySelector('#health-refresh').addEventListener('click', refresh);
    container.querySelector('#health-diagnose')?.addEventListener('click', async event => {
      const button = event.currentTarget, result = container.querySelector('#health-diagnostic-result');
      button.disabled = true; result.textContent = '正在检查…';
      try {
        const data = await api('/api/system/diagnostics');
        if (scope.signal.aborted) return;
        result.textContent = `数据库：${data.integrity === 'ok' ? '检查通过' : data.integrity}；照片索引：${data.indexing ? '更新中' : '空闲'}；AI 组件：${data.components.aiInstalled ? '已安装' : '未安装'}；FRP 组件：${data.components.frpcInstalled ? '已安装' : '未安装'}。`;
      } catch (error) { if (!scope.signal.aborted) result.textContent = `检查失败：${error.message}`; }
      finally { button.disabled = false; }
    });
    container.querySelector('#analysis-run').addEventListener('click', async event => {
      const button=event.currentTarget, result=container.querySelector('#analysis-result');
      button.disabled=true;result.textContent='正在分析文件索引…';
      try {
        const data=await api(`/api/storage/analysis?rootId=${container.querySelector('#analysis-root').value}`);
        if(scope.signal.aborted)return;
        const rows=items=>items.map(item=>`<li><span>${esc(item.name)}</span><b>${fmtSize(item.bytes)}</b><small>${item.files} 个文件</small></li>`).join('');
        result.innerHTML=`<p><b>${fmtSize(data.bytes)}</b> · ${data.files.toLocaleString()} 个文件${data.truncated ? ' · 仅统计最大的 50 万条索引' : ''}</p><div class="analysis-grid"><div><h3>文件类型</h3><ul class="analysis-list">${rows(data.types)}</ul></div><div><h3>一级目录（前 50）</h3><ul class="analysis-list">${rows(data.folders)}</ul></div></div><h3>大文件（前 30）</h3><ul class="analysis-list">${data.largest.map(item=>`<li><span>${esc(item.path)}</span><b>${fmtSize(item.size)}</b></li>`).join('')}</ul><p class="muted">更新于 ${new Date(data.generatedAt).toLocaleString()}；索引可能延迟，重叠的共享目录请分别查看。</p>`;
      }catch(error){if(!scope.signal.aborted)result.textContent=`分析失败：${error.message}`;}
      finally{button.disabled=false;}
    });
    await refresh();
    const poll = async () => { while (!scope.signal.aborted) { try { await scope.delay(15000); } catch { return; } await refresh(); } };
    void poll();
  };
}
