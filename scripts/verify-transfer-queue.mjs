import assert from 'node:assert/strict';
// Scheduler and recovery state machine with a deterministic chunk server.
const sessions=new Map(), receipts=new Map(), requests=[];
let next=0,loseCommit=false;
const tick=()=>new Promise(resolve=>setImmediate(resolve));
globalThis.fetch=async(url,options={})=>{
  const parts=url.split('/'),id=parts[3],method=options.method||'GET';let value,status=200;
  if(url==='/api/uploads'&&method==='POST'){
    const meta={...JSON.parse(options.body),id:String(++next),offset:0,chunkSize:4};sessions.set(meta.id,meta);value=meta;
  }else if(url==='/api/uploads'){value={items:[...sessions.values()]};}
  else if(method==='DELETE'){sessions.delete(id);value={ok:true};}
  else if(parts[4]==='commit'){
    const meta=sessions.get(id);
    if(receipts.has(id))value=receipts.get(id);
    else if(meta?.offset===meta?.size){value={ok:true,name:meta.path.split('/').at(-1)};receipts.set(id,value);sessions.delete(id);if(loseCommit){loseCommit=false;throw Error('response lost');}}
    else{status=409;value={error:'incomplete'};}
  }else if(sessions.has(id)){value={...sessions.get(id)};}
  else{status=404;value={error:'missing'};}
  return{ok:status===200,status,json:async()=>value};
};
globalThis.XMLHttpRequest=class{
  constructor(){this.upload={};requests.push(this);}
  open(method,url){this.url=url;}
  setRequestHeader(){}
  send(data){this.data=data;this.sent=true;}
  abort(){this.done=true;this.onabort();}
  finish(status=200){this.done=true;this.status=status;this.responseText='{"error":"permission denied"}';if(status===200&&!this.url.includes('verify=true')){const id=this.url.split('/')[3].split('?')[0];sessions.get(id).offset+=this.data.size;}this.onload();}
};
const q=await import('../public/core/transfers.js');
const file=(name,size=10)=>new File([new Uint8Array(size)],name,{lastModified:123456789});
const by=id=>q.listTransfers().find(t=>t.id===id);
const drain=async()=>{for(let n=0;n<100;n++){await tick();const active=requests.filter(r=>!r.done);if(!active.length&&!q.listTransfers().some(t=>t.running||t.status==='queued'))return;for(const r of active)r.finish();}throw Error('queue did not drain');};
const ids=Array.from({length:7},(_,i)=>q.uploadFile({file:file(`${i}.txt`),rootId:1,folder:'中文'}));
await tick();assert.equal(requests.filter(r=>!r.done).length,3);assert.equal(by(ids[3]).status,'queued');
requests[0].upload.onprogress({lengthComputable:true,loaded:3});assert.equal(by(ids[0]).loaded,3);
q.pauseTransfer(ids[0]);await tick();assert.equal(by(ids[0]).status,'paused');assert.equal(by(ids[3]).status,'uploading');
requests[1].finish(403);await tick();assert.equal(by(ids[1]).status,'failed');assert.equal(by(ids[1]).error,'permission denied');
q.retryTransfer(ids[1]);await q.cancelTransfer(ids[5]);assert.equal(by(ids[5]).status,'cancelled');
q.retryTransfer(ids[0]);await drain();assert.equal(by(ids[0]).status,'complete');assert.equal(by(ids[0]).file,null);assert.equal(by(ids[6]).status,'complete');
q.clearFinishedTransfers();assert.equal(q.listTransfers().length,0);
// A lost commit response must reuse its receipt, without re-uploading bytes.
loseCommit=true;const lost=q.uploadFile({file:file('receipt.txt',4),rootId:1,folder:''});await tick();requests.filter(r=>!r.done).forEach(r=>r.finish());await tick();assert.equal(by(lost).status,'failed');
const before=requests.length;q.retryTransfer(lost);await tick();assert.equal(by(lost).status,'complete');assert.equal(requests.length,before);
// Refresh discards File handles, discovers the persisted offset, then verifies
// the original prefix before resuming. Logout cannot restart queued work.
q.resetTransfers();const original=file('resume.txt',10);const resume=q.uploadFile({file:original,rootId:1,folder:'手机'});await tick();requests.filter(r=>!r.done).forEach(r=>r.finish());await tick();q.pauseTransfer(resume);await tick();const session=by(resume).session;assert.equal(sessions.get(session).offset,4);
q.resetTransfers();await q.restoreTransfers();const recovered=q.listTransfers().find(t=>t.session===session);assert.equal(recovered.status,'awaiting_file');assert.throws(()=>q.reselectTransfer(recovered.id,file('other.txt')),/不一致/);
q.reselectTransfer(recovered.id,original);await tick();assert.ok(requests.filter(r=>!r.done).every(r=>r.url.includes('verify=true')));await drain();assert.equal(by(recovered.id).status,'complete');
q.resetTransfers();await tick();assert.deepEqual(q.listTransfers(),[]);
console.log('PASS: chunk concurrency/FIFO, pause/retry/cancel, progress, lost-commit receipt, refresh discovery and prefix verification, logout');
