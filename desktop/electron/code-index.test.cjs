const { test } = require('node:test');
const assert = require('node:assert/strict');
const { Worker } = require('node:worker_threads');
const { execFileSync } = require('node:child_process');
const fs = require('node:fs'); const os = require('node:os'); const path = require('node:path');
const sleep = ms => new Promise(r=>setTimeout(r,ms));
test('workspace symbols track edits, deletes and offline changes', { timeout: 30000 }, async () => {
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-index-test-')); const cache=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-cache-test-')); const info=path.join(cache,'connection.json'); let worker;
 async function start(){worker=new Worker(path.join(__dirname,'code-index-worker.cjs'),{workerData:{root,dir:cache,info,token:'test-token'}});await new Promise((resolve,reject)=>{worker.on('message',m=>{if(m.type==='ready')resolve();if(m.type==='error')reject(Error(m.message));});worker.on('error',reject);});}
 async function query(q){const {port,token}=JSON.parse(fs.readFileSync(info));const r=await fetch(`http://127.0.0.1:${port}/search?q=${q}`,{headers:{authorization:`Bearer ${token}`}});return (await r.json()).results;}
 async function until(fn){for(let i=0;i<100;i++){if(await fn())return;await sleep(100);}throw Error('index did not converge');}
 try {
  fs.writeFileSync(path.join(root,'.gitignore'),'ignored.ts\n'); fs.writeFileSync(path.join(root,'ignored.ts'),'function Hidden() {}');fs.writeFileSync(path.join(root,'app.ts'),'export function Original() {}');
  await start();await until(async()=> (await query('Original')).length===1);assert.equal((await query('Hidden')).length,0);
  const exe=path.join(__dirname,'..','resources','bin',process.platform==='win32'?'dispatch.exe':'dispatch');
  const output=execFileSync(exe,['index','search','Original'],{env:{...process.env,DISPATCH_INDEX_INFO:info},encoding:'utf8'});assert.equal(JSON.parse(output).results[0].name,'Original');
  fs.writeFileSync(path.join(root,'.gitignore'),'');await until(async()=> (await query('Hidden')).length===1);
  fs.writeFileSync(path.join(root,'.gitignore'),'ignored.ts\n');await until(async()=> (await query('Hidden')).length===0);
  fs.writeFileSync(path.join(root,'app.ts'),'export function Updated() {}');await until(async()=> (await query('Updated')).length===1);assert.equal((await query('Original')).length,0);
  fs.unlinkSync(path.join(root,'app.ts'));await until(async()=> (await query('Updated')).length===0);
  worker.postMessage('close');await new Promise(r=>worker.once('exit',r));fs.writeFileSync(path.join(root,'offline.py'),'def Offline():\n  pass\n');await start();await until(async()=> (await query('Offline')).length===1);
 } finally { if(worker){worker.postMessage('close');await new Promise(r=>worker.once('exit',r));}fs.rmSync(root,{recursive:true,force:true});fs.rmSync(cache,{recursive:true,force:true}); }
});

test('skip policy and unchanged files on restart', { timeout: 60000 }, async () => {
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-skip-test-')); const cache=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-cache-test-')); const info=path.join(cache,'connection.json'); let worker;
 const w=(rel,text)=>{const f=path.join(root,rel);fs.mkdirSync(path.dirname(f),{recursive:true});fs.writeFileSync(f,text);};
 async function start(){worker=new Worker(path.join(__dirname,'code-index-worker.cjs'),{workerData:{root,dir:cache,info,token:'t'}});await new Promise((resolve,reject)=>{worker.on('message',m=>{if(m.type==='indexed')resolve();if(m.type==='error')reject(Error(m.message));});worker.on('error',reject);});}
 async function stop(){worker.postMessage('close');await new Promise(r=>worker.once('exit',r));worker=null;}
 async function query(q){const {port,token}=JSON.parse(fs.readFileSync(info));const r=await fetch(`http://127.0.0.1:${port}/search?q=${q}`,{headers:{authorization:`Bearer ${token}`}});return (await r.json()).results;}
 async function until(fn){for(let i=0;i<150;i++){if(await fn())return;await sleep(100);}throw Error('index did not converge');}
 try {
  w('release/real.ts','export function RealRelease() {}');            // ambiguous name, no marker, no gitignore: indexed
  w('gone/.gitignore','release/\n'); w('gone/release/x.ts','export function GitignoredRelease() {}');
  w('rs/Cargo.toml','[package]'); w('rs/target/gen.rs','struct CargoTarget {}'); w('rs/src/lib.rs','struct CargoSrc {}');
  w('web/package.json','{}'); w('web/dist/bundle.js','function webDist() {}');
  w('app/src/a.ts','export function Alpha() {}');
  w('.venv/lib/v.py','def venv_dot(): pass'); w('pyenv/pyvenv.cfg',''); w('venv/v.py','def plain_venv(): pass');
  await start();
  await until(async()=>(await query('Alpha')).length===1&&(await query('RealRelease')).length===1&&(await query('CargoSrc')).length===1);
  await sleep(500);
  assert.equal((await query('GitignoredRelease')).length,0);
  assert.equal((await query('CargoTarget')).length,0);
  assert.equal((await query('webDist')).length,0);
  assert.equal((await query('venv_dot')).length,0);
  assert.equal((await query('plain_venv')).length,1); // venv without pyvenv.cfg is a normal folder
  await stop();
  // Second start: unchanged files must not be read again. Stub fs.promises.readFile via a preload-free check: corrupt the stored hash;
  // a re-read would rewrite it, a stat-only pass leaves it.
  const { DatabaseSync } = require('node:sqlite'); const sql=new DatabaseSync(path.join(cache,'symbols.sqlite'));
  sql.prepare("UPDATE files SET hash='sentinel'").run(); sql.close();
  await start(); await sleep(800);
  const check=new DatabaseSync(path.join(cache,'symbols.sqlite')); const hashes=check.prepare('SELECT DISTINCT hash FROM files').all().map(r=>r.hash); check.close();
  assert.deepEqual(hashes,['sentinel']);
  assert.equal((await query('Alpha')).length,1);
  await stop();
  // A changed file is re-read on the next start.
  w('app/src/a.ts','export function Alpha() {}\nexport function Beta() {}');
  await start(); await until(async()=>(await query('Beta')).length===1);
 } finally { if(worker){await stop();}fs.rmSync(root,{recursive:true,force:true});fs.rmSync(cache,{recursive:true,force:true}); }
});

test('legacy files table without stat columns is migrated', { timeout: 30000 }, async () => {
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-mig-test-')); const cache=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-cache-test-')); const info=path.join(cache,'c.json');
 const { DatabaseSync } = require('node:sqlite'); const sql=new DatabaseSync(path.join(cache,'symbols.sqlite')); sql.exec('CREATE TABLE files(path TEXT PRIMARY KEY, hash TEXT NOT NULL)'); sql.close();
 fs.writeFileSync(path.join(root,'m.ts'),'export function Migrated() {}');
 const worker=new Worker(path.join(__dirname,'code-index-worker.cjs'),{workerData:{root,dir:cache,info,token:'t'}});
 try {
  await new Promise((resolve,reject)=>{worker.on('message',m=>{if(m.type==='indexed')resolve();if(m.type==='error')reject(Error(m.message));});worker.on('error',reject);});
  const {port,token}=JSON.parse(fs.readFileSync(info));
  const r=await fetch(`http://127.0.0.1:${port}/search?q=Migrated`,{headers:{authorization:`Bearer ${token}`}}); assert.equal((await r.json()).results.length,1);
 } finally { worker.postMessage('close');await new Promise(r=>worker.once('exit',r));fs.rmSync(root,{recursive:true,force:true});fs.rmSync(cache,{recursive:true,force:true}); }
});

test('folder rename re-indexes symbols and marker file triggers rescan', { timeout: 30000 }, async () => {
 const root=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-rename-test-')); const cache=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-cache-test-')); const info=path.join(cache,'connection.json');
 const w=(rel,text)=>{const f=path.join(root,rel);fs.mkdirSync(path.dirname(f),{recursive:true});fs.writeFileSync(f,text);};
 w('oldDir/mod.ts','export function MovedSymbol() {}');
 w('pkg/dist/out.js','function DistBeforeMarker() {}');
 const worker=new Worker(path.join(__dirname,'code-index-worker.cjs'),{workerData:{root,dir:cache,info,token:'t'}});
 async function query(q){const {port,token}=JSON.parse(fs.readFileSync(info));const r=await fetch(`http://127.0.0.1:${port}/search?q=${q}`,{headers:{authorization:`Bearer ${token}`}});return (await r.json()).results;}
 async function until(fn){for(let i=0;i<150;i++){if(await fn())return;await sleep(100);}throw Error('index did not converge');}
 try {
  await new Promise((resolve,reject)=>{worker.on('message',m=>{if(m.type==='indexed')resolve();if(m.type==='error')reject(Error(m.message));});worker.on('error',reject);});
  assert.equal((await query('MovedSymbol'))[0]?.path,'oldDir/mod.ts');
  assert.equal((await query('DistBeforeMarker')).length,1);

  fs.renameSync(path.join(root,'oldDir'),path.join(root,'newDir'));
  await until(async()=>{const res=await query('MovedSymbol');return res.length===1 && res[0].path==='newDir/mod.ts';});

  w('pkg/package.json','{}');
  await until(async()=>(await query('DistBeforeMarker')).length===0);
 } finally { worker.postMessage('close');await new Promise(r=>worker.once('exit',r));fs.rmSync(root,{recursive:true,force:true});fs.rmSync(cache,{recursive:true,force:true}); }
});
