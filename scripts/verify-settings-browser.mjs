import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';
import { withBrowser } from './headless-browser.mjs';
const roots = [{id:1,name:'家庭照片',canWrite:true,canDelete:true},{id:2,name:'家庭文档',canWrite:true,canDelete:true}];
let users, grants, writes, failNext=false, pickedFolders=[], batchWrites=0, failedNewGrant=false;
const probe = `<script type="module">
const check=(ok,msg)=>{if(!ok)throw Error(msg)};
let phase=0; const until=async(fn)=>{const step=++phase;for(let i=0;i<300;i++){if(fn())return;await new Promise(r=>setTimeout(r,20))}throw Error('等待界面超时 step='+step+' picker='+document.querySelector('.folder-picker-dialog')?.outerHTML)};
const errors=[]; window.addEventListener('error',e=>errors.push(e.message));
try {
await until(()=>document.querySelector('[data-view="settings"]'));
document.querySelector('[data-view="settings"]').click();
await until(()=>document.querySelector('[data-setting="family"]'));
document.querySelector('[data-setting="family"]').click();
await until(()=>document.querySelector('#add-user'));
const originalPage=document.querySelector('#page-content');
document.querySelector('#add-user').click();
const dialog=document.querySelector('#dialog'), form=dialog.querySelector('form');
form.elements.username.value='family'; form.elements.password.value='family-password-123';
const rows=[...form.querySelectorAll('[data-root-id]')];
for(const row of rows){const box=row.querySelector('[data-folder-allowed]');box.click();check(row.querySelector('[data-folder-write]').getAttribute('aria-pressed')==='false'&&row.querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='false','默认应为只读')}
rows[1].querySelector('[data-folder-write]').click();
rows[1].querySelector('[data-folder-delete]').click();
form.requestSubmit(); form.requestSubmit();
await until(()=>!dialog.open&&document.querySelector('[data-edit-access]'));
check(document.querySelector('#page-content')===originalPage,'创建后重建或跳转页面');
check(document.querySelector('[data-setting="family"]').classList.contains('selected'),'家庭成员未保持选中');
document.querySelector('[data-edit-access]').click();
const edit=dialog.querySelector('form'), editRows=edit.querySelectorAll('[data-root-id]');
check(editRows[0].querySelector('[data-folder-allowed]').checked&&editRows[0].querySelector('[data-folder-write]').getAttribute('aria-pressed')==='false','只读未回显');
check(editRows[1].querySelector('[data-folder-write]').getAttribute('aria-pressed')==='true'&&editRows[1].querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='true','写入删除未回显');
editRows[1].querySelector('[data-folder-allowed]').click();
check(editRows[1].querySelector('[data-folder-write]').disabled&&editRows[1].querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='false','取消选择未清除权限');
edit.requestSubmit();
await until(()=>!dialog.open&&document.querySelectorAll('.access-chip').length===2);
document.querySelector('[data-setting="storage"]').click();
await until(()=>document.querySelector('#storage-member'));
check(!document.querySelector('.storage-folder-choice'),'应先选择家庭成员');
const choose=document.querySelector('#storage-member');choose.value='2';choose.dispatchEvent(new Event('change'));
await until(()=>document.querySelectorAll('.storage-folder-row[data-root-id]').length===2);
let storageRows=[...document.querySelectorAll('.storage-folder-row[data-root-id]')];
const saved=async(row)=>until(()=>!row.hasAttribute('aria-busy'));
check(storageRows[0].querySelector('[data-folder-allowed]').checked&&!storageRows[1].querySelector('[data-folder-allowed]').checked,'成员权限回显错误');
choose.value='3';choose.dispatchEvent(new Event('change'));
await until(()=>document.querySelector('#storage-member')?.value==='3'&&document.querySelectorAll('.storage-folder-choice').length===2);
check(document.querySelectorAll('.storage-folder-choice input:checked').length===0,'切换成员后沿用其他成员的权限');
const switchBack=document.querySelector('#storage-member');switchBack.value='2';switchBack.dispatchEvent(new Event('change'));
await until(()=>document.querySelector('#storage-member')?.value==='2'&&document.querySelector('.storage-folder-choice input')?.checked);
storageRows=[...document.querySelectorAll('.storage-folder-row[data-root-id]')];
storageRows[1].querySelector('[data-folder-allowed]').click();await saved(storageRows[1]);
check(storageRows.every(row=>row.querySelector('[data-folder-allowed]').checked),'多选文件夹未保留');
storageRows[1].querySelector('[data-folder-write]').click();await saved(storageRows[1]);
check(storageRows[1].querySelector('[data-folder-write]').getAttribute('aria-pressed')==='true','写入标签未开启');
storageRows[1].querySelector('[data-folder-delete]').click();await saved(storageRows[1]);
check(storageRows[1].querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='false','保存失败未恢复原权限');
storageRows[1].querySelector('[data-folder-read]').click();await saved(storageRows[1]);
check(!storageRows[1].querySelector('[data-folder-allowed]').checked&&storageRows[1].querySelector('[data-folder-write]').disabled,'关闭读取未清除写入删除');
document.querySelector('#choose-member-folders').click();
check(dialog.open,'选择文件夹入口未打开');
dialog.querySelector('[data-select-all]').click();
check(dialog.querySelectorAll('[data-folder-allowed]:checked').length===2,'全选无效');
dialog.querySelector('[data-clear-folders]').click();
check(dialog.querySelectorAll('[data-folder-allowed]:checked').length===0,'清空无效');
dialog.querySelector('[data-select-all]').click();
dialog.querySelector('form').requestSubmit();
await until(()=>!dialog.open&&document.querySelectorAll('.storage-folder-choice input:checked').length===2);
check(document.querySelector('#page-content')===originalPage,'存储页面保存后重建');
check(document.querySelector('[data-setting="storage"]').classList.contains('selected'),'保存后跳转离开存储目录');
check(document.documentElement.scrollWidth<=innerWidth,'存储权限列表横向溢出');
document.querySelector('#add-root').click();
await until(()=>document.querySelectorAll('[data-pick-path]').length===2);
const picker=document.querySelector('.folder-picker-dialog');
picker.querySelector('[data-pick-path]').click();
picker.querySelector('[data-folder-index]').click();
await until(()=>picker.querySelector('[data-pick-path="/DiskA/sub"]'));
picker.querySelector('[data-pick-path="/DiskA/sub"]').click();
check(picker.querySelectorAll('.folder-selection-chip').length===2,'跨目录多选未保留');
picker.querySelector('[data-select]').click();
await until(()=>!document.querySelector('.folder-picker-dialog')&&document.querySelector('#add-root')&&!document.querySelector('#add-root').disabled);
check(document.querySelector('#page-content')===originalPage,'添加文件夹后跳转');
document.querySelector('[data-setting="family"]').click();
await until(()=>document.querySelector('#add-user'));
document.querySelector('#add-user').click();
const duplicate=dialog.querySelector('form');duplicate.elements.username.value='family';duplicate.elements.password.value='family-password-123';duplicate.requestSubmit();
await until(()=>!dialog.querySelector('.member-form-error').hidden);
check(dialog.open&&duplicate.elements.username.value==='family','失败后未保留表单');
dialog.close();
const pickMemberFolders=async()=>{
 dialog.querySelector('[data-choose-member-locations]').click();
 await until(()=>document.querySelectorAll('[data-pick-path]').length===2);
 const picker=document.querySelector('.folder-picker-dialog');
 picker.querySelector('[data-pick-path="/DiskB"]').click();
 picker.querySelector('[data-folder-index="1"]').click();
 await until(()=>picker.querySelector('[data-pick-path="/DiskB/sub"]'));
 picker.querySelector('[data-pick-path="/DiskB/sub"]').click();
 picker.querySelector('[data-select]').click();
 await until(()=>!document.querySelector('.folder-picker-dialog')&&dialog.querySelectorAll('[data-root-path]').length===2);
};
document.querySelector('[data-edit-access="2"]').click();
await pickMemberFolders();
check(dialog.querySelectorAll('[data-root-path] [data-folder-read][aria-pressed="true"]').length===2,'新文件夹未默认只读');
dialog.querySelector('[data-cancel]').click();
document.querySelector('[data-edit-access="2"]').click();
check(!dialog.querySelector('[data-root-path]'),'取消后仍保留未保存文件夹');
await pickMemberFolders();
const pending=[...dialog.querySelectorAll('[data-root-path]')];
pending[0].querySelector('[data-folder-write]').click();
pending[1].querySelector('[data-folder-delete]').click();
await pickMemberFolders();
check(dialog.querySelectorAll('[data-root-path]').length===2,'重复选择产生重复文件夹');
check(pending[0].querySelector('[data-folder-write]').getAttribute('aria-pressed')==='true','重复选择清除了权限');
check(document.documentElement.scrollWidth<=innerWidth,'新文件夹行横向溢出');
check(dialog.querySelectorAll('[data-folder-allowed]:checked').length===4,'加入新目录覆盖了已有选择');
dialog.querySelector('form').requestSubmit();
await until(()=>!dialog.querySelector('.member-form-error').hidden);
check(dialog.querySelector('.member-form-error').textContent.includes('成员权限未保存'),'未提示部分保存失败');
check(!dialog.querySelector('[data-root-path]')&&pending[1].querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='true','失败后未保留新目录及权限');
dialog.querySelector('form').requestSubmit();
await until(()=>!dialog.open&&document.querySelector('[data-edit-access="2"]'));
document.querySelector('[data-edit-access="2"]').click();
const savedB=dialog.querySelector('[data-root-id="5"]'), savedSub=dialog.querySelector('[data-root-id="6"]');
check(savedB?.querySelector('[data-folder-write]').getAttribute('aria-pressed')==='true'&&savedB.querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='false','新文件夹独立写入权限回显错误');
check(savedSub?.querySelector('[data-folder-write]').getAttribute('aria-pressed')==='false'&&savedSub.querySelector('[data-folder-delete]').getAttribute('aria-pressed')==='true','子文件夹独立删除权限回显错误');
check(document.querySelector('#page-content')===originalPage,'编辑或错误后跳转');
const rect=dialog.getBoundingClientRect();check(rect.left>=0&&rect.right<=innerWidth&&rect.top>=0&&rect.bottom<=innerHeight+1,'弹窗超出视口');
const aiStatus=document.createElement('div');aiStatus.className='settings-note photo-ai-status-note';aiStatus.textContent='处理中 1，等待 0';
const longPath=document.createElement('div');longPath.className='ai-status-detail';longPath.textContent='正在分析：nas/2024/05/28/'+('very-long-photo-path/'.repeat(25))+'IMG_20240528.jpg';aiStatus.append(longPath);document.querySelector('#settings-content').append(aiStatus);
const statusRect=aiStatus.getBoundingClientRect(),settingsRect=document.querySelector('#settings-content').getBoundingClientRect();
check(statusRect.right<=settingsRect.right+1,'照片 AI 长路径撑宽了设置面板');
check(longPath.scrollWidth<=longPath.clientWidth+1,'照片 AI 长路径没有在面板内换行');
check(document.documentElement.scrollWidth<=innerWidth,'页面横向溢出');
check(errors.length===0,errors.join(';'));
document.body.dataset.result=JSON.stringify({ok:true,width:innerWidth,noNavigation:true,defaultRead:true,multipleFolders:true,edit:true,duplicateRetainsForm:true,storageTags:true,saveRollback:true,selectAll:true,crossDirectoryPicker:true,newSubfolders:true,cancelAndRetry:true,photoAiPathWrap:true});
}catch(e){document.body.dataset.result=JSON.stringify({ok:false,error:e.message,errors,body:document.querySelector('#app')?.textContent.slice(0,800)})}
</script>`;
const server=http.createServer(async(req,res)=>{
 const url=new URL(req.url,'http://localhost');
 const json=(value,status=200)=>{res.writeHead(status,{'Content-Type':'application/json'});res.end(JSON.stringify(value))};
 if(url.pathname==='/api/users'&&req.method==='POST'){
  let body='';for await(const c of req)body+=c;const data=JSON.parse(body);writes++;
  if(users.length>1)return json({error:'账号已存在'},409);
  users.push({id:2,username:data.username,role:'member'});grants=data.grants.map(g=>({user_id:2,root_id:g.rootId,can_write:+g.canWrite,can_delete:+g.canDelete}));return json({user:users[1]},201);
 }
 if(url.pathname==='/api/users/2/access'&&req.method==='PUT'){
  let body='';for await(const c of req)body+=c;const data=JSON.parse(body);
  if(data.grants?.some(g=>g.rootId>=5)&&!failedNewGrant){failedNewGrant=true;return json({error:'模拟成员保存失败'},500)}
  if(data.canWrite===true&&data.canDelete===true&&!data.grants&&!failNext){failNext=true;return json({error:'模拟保存失败'},500)}
  if(data.grants)grants=data.grants.map(g=>({user_id:2,root_id:g.rootId,can_write:+g.canWrite,can_delete:+g.canDelete}));
  else {grants=grants.filter(g=>g.root_id!==data.rootId);if(data.allowed)grants.push({user_id:2,root_id:data.rootId,can_write:+data.canWrite,can_delete:+data.canDelete})}
  res.writeHead(204);return res.end();
 }
 if(url.pathname==='/api/host/folders'){const dir=url.searchParams.get('path');return json(dir?{path:dir,parent:'',folders:[{name:'子目录',path:dir+'/sub'}]}:{path:'',parent:null,folders:[{name:'磁盘 A',path:'/DiskA'},{name:'磁盘 B',path:'/DiskB'}]})}
 if(url.pathname==='/api/roots/batch'&&req.method==='POST'){
  let body='';for await(const c of req)body+=c;pickedFolders=JSON.parse(body).folders;batchWrites++;const added=pickedFolders.map((f,i)=>({id:roots.length+i+1,name:f.rootPath.split('/').at(-1),path:f.rootPath,canWrite:true,canDelete:true}));roots.push(...added);return json({roots:added},201);
 }
 if(url.pathname.startsWith('/api/'))return json(url.pathname==='/api/setup/status'?{needsSetup:false}:url.pathname==='/api/auth/me'?{user:users[0]}:url.pathname==='/api/system'?{roots,photoCount:0}:url.pathname==='/api/users'?{users:users.length>1?[...users,{id:3,username:'另一成员',role:'member'}]:users,roots,grants}:{});
 const name=url.pathname==='/'?'index.html':url.pathname.slice(1);
 if(!/^[a-zA-Z0-9_/-]+\.(html|js|css)$/.test(name)||name.includes('..')){res.writeHead(404);return res.end()}
 const content=await fs.readFile(path.join('public',name),'utf8');res.setHeader('Content-Type',name.endsWith('.js')?'text/javascript':name.endsWith('.css')?'text/css':'text/html');res.end(name==='index.html'?content.replace('</body>',probe+'</body>'):content);
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
try{for(const size of ['1366,900','390,844']){
 roots.splice(2);users=[{id:1,username:'owner',role:'owner'}];grants=[];writes=0;failNext=false;pickedFolders=[];batchWrites=0;failedNewGrant=false;
 await withBrowser('http://127.0.0.1:'+server.address().port,...size.split(',').map(Number),async call=>{
  let value;
  for(let i=0;i<200;i++){
   const data=await call('Runtime.evaluate',{expression:'document.body?.dataset.result',returnByValue:true});
   value=data.result?.result?.value;if(value)break;await new Promise(r=>setTimeout(r,100));
  }
  if(!value)throw Error('浏览器未返回结果');
  const result=JSON.parse(value);console.log(JSON.stringify({...result,writes,pickedFolders,batchWrites}));if(!result.ok||writes!==2||batchWrites!==2||pickedFolders.map(f=>f.rootPath).join(',')!=='/DiskB,/DiskB/sub')process.exitCode=1;
  if(result.ok&&size==='1366,900'){
   await call('Runtime.evaluate',{expression:"document.querySelector('#toast-region').replaceChildren();document.querySelector('#dialog').scrollTop=0;"});
   await new Promise(r=>setTimeout(r,200));
   const screenshot=await call('Page.captureScreenshot',{format:'png'});
   await fs.writeFile('.data/member-subfolders-preview.png',Buffer.from(screenshot.result.data,'base64'));
  }
 });
}}finally{server.close()}


