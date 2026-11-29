import { uploadFile } from '../core/transfers.js';
export function openPhotoImport({state,esc,toast,onDispose}) {
  const roots=state.roots.filter(r=>r.canWrite && r.photoSource);
  if(!roots.length){toast('请先在设置中配置可写的照片来源目录','error');return;}
  const modal=document.createElement('dialog');modal.className='form-dialog';
  modal.innerHTML=`<form><button class="dialog-close" type="button" aria-label="关闭">×</button><h2>从手机导入照片</h2><p class="dialog-message">选择手机或电脑上的照片，按文件修改日期归档到“手机导入 / 设备 / 年-月”。上传期间请保持页面打开；中断后可在首页上传任务中重新选择原文件续传。</p><label>保存到<select name="root">${roots.map(r=>`<option value="${r.id}">${esc(r.name)}</option>`).join('')}</select></label><label>设备名称<input name="device" required maxlength="40" value="我的手机" placeholder="例如：妈妈的手机"></label><label>选择照片<input name="photos" type="file" accept="image/*,.heic,.heif" multiple required></label><p class="muted">保留原图；同名文件另存，不覆盖。照片将在索引更新后出现。HEIC/HEIF 预览取决于主机解码能力。</p><div class="dialog-actions"><button class="button button-secondary" type="button" data-cancel>取消</button><button class="button button-primary" type="submit">加入上传任务</button></div></form>`;
  document.body.append(modal);onDispose(()=>modal.remove());
  modal.addEventListener('close',()=>modal.remove(),{once:true});
  modal.querySelector('.dialog-close').onclick=modal.querySelector('[data-cancel]').onclick=()=>modal.close();
  modal.querySelector('form').onsubmit=e=>{
    e.preventDefault();const form=e.currentTarget,device=form.elements.device.value.trim();
    if(!device || /[<>:"/\\|?*\x00-\x1f]/.test(device) || /[. ]$/.test(device)){toast('设备名称含无效字符','error');return;}
    const files=[...form.elements.photos.files].filter(f=>/\.(jpe?g|png|webp|gif|bmp|tiff?|heic|heif|avif)$/i.test(f.name));
    if(!files.length){toast('请选择照片文件','error');return;}
    for(const file of files){const date=new Date(file.lastModified || Date.now());const month=`${date.getFullYear()}-${String(date.getMonth()+1).padStart(2,'0')}`;uploadFile({file,rootId:Number(form.elements.root.value),folder:`手机导入/${device}/${month}`});}
    modal.close();toast(`${files.length} 张照片已加入首页上传任务`);
  };
  modal.showModal();
}
