import { subscribeTransfers, retryTransfer, pauseTransfer, cancelTransfer, clearFinishedTransfers, restoreTransfers, reselectTransfer } from '../core/transfers.js';
export function buildTransfers({state,api,esc,fmtSize,fmtDate,toast,scope}) {
  return async container=>{
    container.innerHTML='<div class="section-heading"><div><h2>上传任务</h2><p>待处理与失败任务优先显示</p></div><button class="button button-secondary" id="clear-transfers" hidden>清除已完成</button></div><div id="uploads"></div><details class="home-history" id="background-work" hidden><summary>备份与恢复记录</summary><div id="work-history"></div></details>';
    container.querySelector('#clear-transfers').onclick=clearFinishedTransfers;
    const labels={queued:'等待中',paused:'已暂停',awaiting_file:'等待选择原文件',complete:'已完成',failed:'失败',cancelled:'已取消'};
    let filter='active';
    const draw=items=>{
      const counts={active:items.filter(t=>['uploading','queued','paused','awaiting_file'].includes(t.status)).length,failed:items.filter(t=>t.status==='failed').length,complete:items.filter(t=>t.status==='complete').length};
      const visible=items.filter(t=>filter==='all'||(filter==='active'?['uploading','queued','paused','awaiting_file'].includes(t.status):filter==='failed'?t.status==='failed':['complete','cancelled'].includes(t.status)));
      const clear=container.querySelector('#clear-transfers'); clear.hidden=!counts.complete&&!items.some(t=>t.status==='cancelled');
      container.querySelector('#uploads').innerHTML=`<div class="transfer-filters" role="tablist" aria-label="筛选上传任务">${[['active','待处理',counts.active],['failed','失败',counts.failed],['done','已完成',counts.complete],['all','全部',items.length]].map(([key,label,count])=>`<button type="button" role="tab" aria-selected="${filter===key}" class="transfer-filter ${filter===key?'selected':''}" data-filter="${key}">${label}<span>${count}</span></button>`).join('')}</div><div class="transfer-list">${visible.map(t=>{
        const percent=t.size?Math.min(100,Math.round(t.loaded/t.size*100)):t.status==='complete'?100:0;
        return `<article class="transfer-item"><div class="transfer-item-main"><div class="transfer-item-title"><b>${esc(t.name)}</b><span>${t.status==='uploading'?(t.saving?'正在保存…':`上传中 ${percent}%`):labels[t.status]}</span></div><div class="transfer-progress"><i style="width:${percent}%"></i></div><small>${esc(t.path)} · ${fmtSize(t.loaded)} / ${fmtSize(t.size)}${t.error?` · ${esc(t.error)}`:''}</small></div><div class="transfer-actions">${!t.saving&&['uploading','queued'].includes(t.status)?`<button class="button button-secondary" data-pause="${t.id}">暂停</button>`:''}${['paused','failed'].includes(t.status)&&t.file?`<button class="button button-secondary" data-retry="${t.id}">继续</button>`:''}${t.status==='awaiting_file'||(t.status==='failed'&&!t.file)?`<label class="button button-secondary">选择原文件<input type="file" hidden data-reselect="${t.id}"></label>`:''}${!t.saving&&!['complete','cancelled'].includes(t.status)?`<button class="button button-secondary" data-cancel="${t.id}">取消</button>`:''}</div></article>`;
      }).join('')||(items.length?`<div class="transfer-empty">${filter==='active'?'当前没有待处理任务。':filter==='failed'?'没有失败任务。':filter==='done'?'还没有已完成的上传。':'暂无任务记录。'}</div>`:'<div class="transfer-empty transfer-empty-first"><div><b>暂无上传任务</b><p>从文件页选择文件或文件夹即可开始。</p></div><button class="button button-primary" id="start-upload">开始上传</button></div>')}</div>`;
      container.querySelectorAll('[data-filter]').forEach(button=>button.onclick=()=>{filter=button.dataset.filter;draw(items);});
      container.querySelector('#start-upload')?.addEventListener('click',()=>document.querySelector('.nav-item[data-view="files"]')?.click());
      for(const [key,fn] of [['pause',pauseTransfer],['retry',retryTransfer],['cancel',cancelTransfer]])container.querySelectorAll(`[data-${key}]`).forEach(b=>b.onclick=()=>fn(b.dataset[key]));
      container.querySelectorAll('[data-reselect]').forEach(input=>input.onchange=()=>{try{if(input.files[0])reselectTransfer(input.dataset.reselect,input.files[0]);}catch(e){toast(e.message,'error');}});
    };
    scope.onDispose(subscribeTransfers(draw));
    await restoreTransfers().catch(e=>toast(e.message,'error'));
    if(state.user.role==='owner'){
      container.querySelector('#background-work').hidden=false;
      const refresh=async()=>{const {jobs}=await api('/api/activity');if(scope.signal.aborted)return;const names={backup:'备份',restore:'恢复'};const status={running:'执行中',queued:'等待中',complete:'已完成',failed:'失败',interrupted:'已中断'};container.querySelector('#work-history').innerHTML=jobs.slice(0,30).map(j=>`<article class="feature-row"><div><b>${esc(names[j.kind]||j.kind)} · ${esc(status[j.status]||j.status)}</b><small>${esc(j.detail.message||'')} · ${fmtDate(j.updatedAt)}</small></div></article>`).join('')||'<p class="muted">暂无后台任务记录。</p>';};
      await refresh();void(async()=>{while(!scope.signal.aborted){try{await scope.delay(5000);await refresh();}catch{if(scope.signal.aborted)return;}}})();
    }
  };
}
