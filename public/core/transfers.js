const transfers = [];
const listeners = new Set();
let generation = 0, restoring = false;
const publish = () => { for (const listener of listeners) listener([...transfers]); };
async function request(url, method = 'GET', body) {
  const response = await fetch(url, { method, credentials: 'same-origin', headers: {'Content-Type':'application/json'}, body:body === undefined ? undefined : JSON.stringify(body) });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw Error(data.error || `HTTP ${response.status}`);
  return data;
}
export const listTransfers = () => [...transfers];
export function subscribeTransfers(listener) { listeners.add(listener); listener([...transfers]); return () => listeners.delete(listener); }
export async function restoreTransfers() {
  if (restoring) return;
  restoring = true; const version = generation;
  try {
    const { items } = await request('/api/uploads');
    if (version !== generation) return;
    for (const meta of items) if (!transfers.some(t => t.session === meta.id)) {
      const parts = meta.path.split('/'); const name = parts.pop();
      transfers.push({id:meta.id,session:meta.id,rootId:meta.rootId,folder:parts.join('/'),path:meta.path,name,size:meta.size,modified:meta.modified,loaded:meta.offset,speed:0,status:'awaiting_file',needsVerification:true,error:'重新选择原文件，校验已传部分后继续'});
    }
    publish();
  } finally { if (version === generation) restoring = false; }
}
export function uploadFile({file,rootId,folder,relativePath}) {
  const path = [folder,relativePath || file.webkitRelativePath || file.name].filter(Boolean).join('/');
  const id=globalThis.crypto?.randomUUID?.() || `upload-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  const item={id,name:file.name,path,size:file.size,modified:file.lastModified,loaded:0,speed:0,status:'queued',error:'',file,rootId,folder};
  transfers.unshift(item); publish(); pump(); return item.id;
}
function pump() {
  while (transfers.filter(t=>t.running).length < 3) {
    const next=transfers.findLast(t=>t.status==='queued' && !t.running); if (!next) return;
    next.running=true; next.status='uploading'; void send(next);
  }
}
function chunk(item, offset, data, verify=false) {
  return new Promise((resolve,reject)=>{
    const xhr=new XMLHttpRequest(); item.xhr=xhr;
    const started=performance.now();
    xhr.open('PUT',`/api/uploads/${item.session}?offset=${offset}${verify?'&verify=true':''}`); xhr.withCredentials=true;
    xhr.setRequestHeader('Content-Type','application/octet-stream'); xhr.timeout=90000;
    xhr.upload.onprogress=e=>{ if (!verify && e.lengthComputable) { item.loaded=Math.min(item.size,offset+e.loaded);item.speed=e.loaded/Math.max(.1,(performance.now()-started)/1000);publish(); } };
    xhr.onload=()=>{ if(xhr.status>=200&&xhr.status<300) resolve();else {let d;try{d=JSON.parse(xhr.responseText);}catch{}reject(Error(d?.error||`HTTP ${xhr.status}`));} };
    xhr.onerror=xhr.ontimeout=()=>reject(Error('网络连接中断，请重试'));
    xhr.onabort=()=>reject(Error('上传已暂停'));xhr.send(data);
  });
}
async function send(item) {
  const version=generation;
  const active=()=>version===generation && item.status==='uploading';
  try {
    item.error='';publish();
    if (!item.session) {
      const meta=await request('/api/uploads','POST',{rootId:item.rootId,path:item.path,size:item.size,modified:item.modified}); item.session=meta.id;
      if(item.status==='cancelled') { await request(`/api/uploads/${item.session}`,'DELETE');return; }
    }
    if (!active()) return;
    // A committed upload may have lost its response. Ask for the receipt before
    // looking up the now-removed session, so retry cannot publish a second copy.
    if(item.commitPending){
      item.saving=true;publish();
      const result=await request(`/api/uploads/${item.session}/commit`,'POST',{});
      if(version!==generation)return;
      item.status='complete';item.loaded=item.size;item.error=result.name!==item.name?`已另存为 ${result.name}`:'';item.file=null;return;
    }
    const meta=await request(`/api/uploads/${item.session}`); if(!active()) return;
    let offset=meta.offset;item.loaded=offset;
    if (item.needsVerification && offset>0) {
      item.error='正在校验已上传部分';publish();
      for(let n=0;n<offset;n+=meta.chunkSize) { if(!active())return;await chunk(item,n,item.file.slice(n,Math.min(offset,n+meta.chunkSize)),true); }
    }
    if(!active())return;item.needsVerification=false;item.error='';
    while(offset<item.size) {
      if(!active())return;
      const end=Math.min(item.size,offset+meta.chunkSize);await chunk(item,offset,item.file.slice(offset,end));offset=end;item.loaded=offset;publish();
    }
    if(!active())return;
    item.saving=true;item.commitPending=true;publish();
    const result=await request(`/api/uploads/${item.session}/commit`,'POST',{});
    if(version!==generation)return;
    item.status='complete';item.loaded=item.size;item.error=result.name!==item.name?`已另存为 ${result.name}`:'';item.file=null;
  } catch(error) { if(active()) {item.status='failed';item.error=error.message;} }
  finally {item.xhr=null;item.running=false;item.saving=false;if(version===generation){publish();pump();}}
}
export function pauseTransfer(id) {const t=transfers.find(t=>t.id===id);if(t && !t.saving && ['queued','uploading'].includes(t.status)){t.status='paused';t.xhr?.abort();publish();pump();}}
export function retryTransfer(id) {const t=transfers.find(t=>t.id===id);if(t?.file && ['failed','paused'].includes(t.status)){t.status='queued';publish();pump();}}
export function reselectTransfer(id,file) {
  const t=transfers.find(t=>t.id===id);if(!t || t.running)return;
  if(file.name!==t.name||file.size!==t.size||(t.modified && file.lastModified!==t.modified))throw Error('文件名、大小或修改时间不一致，请选择原文件');
  t.file=file;t.needsVerification=true;t.status='queued';publish();pump();
}
export async function cancelTransfer(id) {
  const t=transfers.find(t=>t.id===id);if(!t||t.saving)return;
  t.status='cancelled';t.xhr?.abort();t.file=null;publish();
  try{if(t.session)await request(`/api/uploads/${t.session}`,'DELETE');}
  catch(e){t.status='awaiting_file';t.error=`清理失败：${e.message}`;publish();}
  pump();
}
export function resetTransfers() {generation++;restoring=false;for(const t of transfers.splice(0)){t.status='paused';t.file=null;t.xhr?.abort();}publish();}
export function clearFinishedTransfers(){for(let i=transfers.length-1;i>=0;i--)if(['complete','cancelled'].includes(transfers[i].status))transfers.splice(i,1);publish();}
