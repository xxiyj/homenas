export function buildBackups({ state, api, post, scope, icon, esc, fmtSize, fmtDate, toast, folderLocationDialog }) {
  return async container => {
    if (state.user.role !== 'owner') { container.innerHTML = '<p class="inline-error">备份设置由所有者在 NAS 本机管理。</p>'; return; }
    const [data, activity] = await Promise.all([api('/api/backups'), api('/api/activity')]);
    const plan = data.plan;
    container.innerHTML = `<div class="settings-section-head backup-page-head"><div><h2>本机备份</h2><p>按间隔检查所选 NAS 目录变化，将带校验的版本备份保存到指定磁盘和文件夹。</p></div><button class="button button-primary" id="backup-run" ${(!data.busy && plan.target) ? '' : 'disabled'}>${icon('refresh', 17)} 立即备份</button></div><section class="feature-panel backup-jobs-panel"><div class="section-heading"><h2>备份状态</h2><span id="backup-state" role="status"></span></div><div id="backup-jobs" aria-live="polite"></div></section><form class="feature-panel backup-plan-panel" id="backup-plan"><div class="backup-plan-grid"><section><h2>备份内容</h2><p class="muted">HomeNAS 运行期间会按设定间隔检查目录变化。</p><fieldset class="backup-roots"><legend>NAS 共享目录</legend>${state.roots.map(r => `<label class="check-row"><input type="checkbox" name="roots" value="${r.id}" ${plan.rootIds?.includes(r.id) ? 'checked' : ''}>${esc(r.name)}</label>`).join('')}<small class="muted">可同时选择多个共享目录；备份保留独立版本，可用于恢复。</small></fieldset><fieldset class="backup-roots"><legend>跳过目录名称</legend>${[['.git','Git 元数据'],['node_modules','Node.js 依赖'],['.venv','Python 虚拟环境']].map(([name,label]) => `<label class="check-row"><input type="checkbox" name="excludedDirs" value="${name}" ${(plan.excludedDirs || ['.git','node_modules','.venv']).includes(name) ? 'checked' : ''}>${label}（${name}）</label>`).join('')}</fieldset><fieldset class="backup-roots"><legend>跳过指定文件夹</legend><div id="excluded-path-list"></div><button class="button button-secondary" id="excluded-path-add" type="button">${icon('folder',16)} 添加本机文件夹</button><small class="muted">这些目录及其内容不会进入备份，NAS 原文件不会删除。</small></fieldset></section><section><h2>备份位置</h2><p class="muted">选择 NAS 主机上已存在的磁盘和文件夹。HomeNAS 会在其中创建 HomeNAS-Backups 目录保存备份版本。</p><label>磁盘和文件夹<div class="field-row"><input name="target" readonly value="${esc(plan.target || '')}" placeholder="请选择备份所在文件夹"><button class="button button-secondary" type="button" id="backup-target-picker">${icon('folder',16)} 选择位置</button></div></label><label>检查间隔<select name="interval">${[1,5,10,15,30,60,180,360,1440].map(n => `<option value="${n}" ${Number(plan.intervalMinutes || 60) === n ? 'selected' : ''}>${n < 60 ? `每 ${n} 分钟` : n === 1440 ? '每天' : `每 ${n / 60} 小时`}</option>`).join('')}</select></label><label class="check-row backup-enable"><input type="checkbox" name="enabled" ${plan.enabled ? 'checked' : ''}>启用自动备份</label><p class="muted">本机源文件删除或修改不会覆盖既有备份版本。建议选择独立磁盘或外接硬盘。</p></section></div><div class="field-row backup-plan-actions"><button class="button button-primary" type="submit" ${data.busy ? 'disabled' : ''}>保存备份设置</button><span id="backup-feedback" role="status"></span></div></form>`;

    const form = container.querySelector('#backup-plan');
    const feedback = container.querySelector('#backup-feedback');
    const run = container.querySelector('#backup-run');
    const excludedPaths = [...(plan.excludedPaths || [])];
    const renderExcludedPaths = () => {
      const list = container.querySelector('#excluded-path-list');
      list.innerHTML = excludedPaths.map((path, index) => `<div class="backup-excluded-path"><span title="${esc(path)}">${esc(path)}</span><button class="icon-button" type="button" data-remove-path="${index}" title="移除此排除目录" aria-label="移除此排除目录">${icon('close',15)}</button></div>`).join('') || '<small class="muted">尚未添加具体文件夹。</small>';
      list.querySelectorAll('[data-remove-path]').forEach(button => button.onclick = async () => {
        const index = Number(button.dataset.removePath), removed = excludedPaths.splice(index, 1)[0];
        await saveExclusions(removed, false);
      });
    };
    async function saveExclusions(changedPath, adding, changedInput) {
      const checks = [...form.querySelectorAll('[name=excludedDirs]')];
      checks.forEach(input => { input.disabled = true; });
      container.querySelector('#excluded-path-add').disabled = true;
      try {
        await api('/api/backups/exclusions', { method: 'PUT', body: JSON.stringify({ excludedDirs: checks.filter(input => input.checked).map(input => input.value), excludedPaths }) });
        plan.excludedPaths = [...excludedPaths];
        plan.excludedDirs = checks.filter(input => input.checked).map(input => input.value);
        feedback.textContent = data.busy ? '排除规则已保存；当前任务结束后生效。' : '排除规则已保存。';
      } catch (error) {
        if (changedPath) {
          if (adding) excludedPaths.splice(excludedPaths.indexOf(changedPath), 1);
          else excludedPaths.push(changedPath);
          renderExcludedPaths();
        }
        if (changedInput) changedInput.checked = !changedInput.checked;
        toast(error.message, 'error'); feedback.textContent = error.message;
      } finally {
        checks.forEach(input => { input.disabled = false; });
        container.querySelector('#excluded-path-add').disabled = false;
      }
    }
    renderExcludedPaths();
    container.querySelector('#excluded-path-add').onclick = async () => {
      const selected = await folderLocationDialog();
      if (!selected || excludedPaths.includes(selected)) return;
      excludedPaths.push(selected); renderExcludedPaths(); await saveExclusions(selected, true);
    };
    form.querySelectorAll('[name=excludedDirs]').forEach(input => input.addEventListener('change', () => void saveExclusions(undefined, false, input)));
    container.querySelector('#backup-target-picker').onclick = async () => {
      const selected = await folderLocationDialog(form.elements.target.value);
      if (selected) form.elements.target.value = selected;
    };
    form.onsubmit = async event => {
      event.preventDefault(); const button = event.submitter; button.disabled = true;
      try {
        await api('/api/backups/plan', { method: 'PUT', body: JSON.stringify({ target: form.elements.target.value, rootIds: [...form.querySelectorAll('[name=roots]:checked')].map(input => Number(input.value)), enabled: form.elements.enabled.checked, intervalMinutes: Number(form.elements.interval.value), excludedDirs: [...form.querySelectorAll('[name=excludedDirs]:checked')].map(input => input.value), excludedPaths }) });
        feedback.textContent = '备份设置已保存；自动检查会按间隔执行。'; toast('本机备份设置已保存'); await refresh();
      } catch (error) { feedback.textContent = error.message; toast(error.message, 'error'); }
      finally { if (!scope.signal.aborted) button.disabled = false; }
    };
    run.onclick = async () => { run.disabled = true; try { await post('/api/backups/run', {}); toast('备份任务已开始'); await refresh(); } catch (error) { toast(error.message, 'error'); run.disabled = false; } };

    function renderJobs(jobs, lastSuccess = data.lastSuccess) {
      const labels = { queued: '等待中', running: '备份中', complete: '已完成', failed: '失败', interrupted: '已中断' };
      const current = jobs.find(job => job.kind === 'backup');
      container.querySelector('#backup-jobs').innerHTML = current ? (() => {
        const job = current, total = Number(job.detail.totalBytes || 0), done = Number(job.detail.bytes || 0);
        const progress = job.status === 'running' && total ? `<progress class="backup-progress" max="${total}" value="${Math.min(done,total)}"></progress><small class="backup-progress-meta">${Math.floor(done * 100 / total)}% · ${fmtSize(done)} / ${fmtSize(total)}</small>` : job.status === 'running' ? '<progress class="backup-progress"></progress>' : '';
        return `<article class="feature-row backup-job-row"><div><b>${labels[job.status] || esc(job.status)}</b>${progress}<small>${esc(job.detail.currentFolder || job.detail.currentFile || job.detail.message || '')}${job.detail.target ? ` · ${esc(job.detail.target)}` : ''}</small>${job.status === 'failed' && job.detail.errorDetail ? `<details class="backup-error-detail"><summary>详细信息</summary><pre>${esc(job.detail.errorDetail)}</pre></details>` : ''}<small>${job.detail.files || 0} / ${job.detail.totalFiles || 0} 个文件 · ${fmtSize(job.detail.bytes || 0)} · ${fmtDate(job.updatedAt)}</small></div></article>`;
      })() : '<p class="muted">等待下次备份检查。</p>';
      container.querySelector('#backup-state').textContent = current?.status === 'running' || current?.status === 'queued' ? '正在备份' : current?.status === 'failed' ? '最近备份失败' : lastSuccess ? `最近成功：${fmtDate(lastSuccess)}` : '等待首次备份';
    }
    renderJobs(activity.jobs);
    async function refresh() {
      const [current, latest] = await Promise.all([api('/api/backups'), api('/api/activity')]);
      if (scope.signal.aborted) return;
      run.disabled = current.busy || !current.plan.target;
      renderJobs(latest.jobs, current.lastSuccess);
    }
    void (async () => { while (!scope.signal.aborted) { try { await scope.delay(3000); await refresh(); } catch (error) { if (scope.signal.aborted) return; container.querySelector('#backup-state').textContent = error.message; } } })();
  };
}
