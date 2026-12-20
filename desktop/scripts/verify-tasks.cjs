// Exercise the packaged CLI against an isolated synthetic board. No agent or model is started.
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
const { execFileSync } = require('node:child_process');
const assert = require('node:assert/strict');
const exe = path.resolve(process.argv[2] || path.join(__dirname, '../release-check/win-unpacked/resources/bin/dispatch.exe'));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-cli-check-'));
const home = path.join(dir,'.dispatch');
const env = { ...process.env, DISPATCH_HOME:home, DISPATCH_AGENT:'boss', DISPATCH_OPERATION_ID:'fixture' };
const run = (...args) => execFileSync(exe,args,{cwd:dir,env,windowsHide:true,encoding:'utf8',timeout:12000});
const write = (name, v) => fs.writeFileSync(path.join(home,name),JSON.stringify(v));
try {
  fs.mkdirSync(path.join(home,'operations'),{recursive:true});
  const now=Date.now();
  const card=(id,agent,age)=>({id,agent,lead:'boss',startedAt:new Date(now-age).toISOString(),status:'working'});
  const first = {...card('first','one',60000),status:'done',endedAt:new Date(now-30000).toISOString()};
  const next = card('second','two',10000);
  write('tasks.json',[first,next]);
  write('operations/fixture.json',{agents:[{name:'two',template:{provider:'codex',model:'gpt-6.2-sol'}}]});
  assert.match(run('recommend','--task','code','--eligible','two'),/two codex/);
  run('tasks','--id','first','--review','rework','--reason','logic');
  run('tasks','--id','second','--retry-of','first');
  run('tasks','--id','second','--claim','new.txt');
  fs.writeFileSync(path.join(dir,'new.txt'),'fixture');
  assert.match(run('tasks','--id','second','--changes'),/created/);
  for(let n=0;n<2;n++) run('send','--progress','--from','two','--to','boss','checking');
  assert.match(run('tasks','--brief','--id','second'),/1 total/);
  assert.equal(fs.readdirSync(path.join(home,'inbox','boss')).length,0);
  next.status='done'; next.endedAt=new Date().toISOString();
  write('tasks.json',[first,next]);
  run('tasks','--id','second','--review','accepted');
  assert.match(run('tasks','--usage'),/accepted\t-\t1\tfirst/);
  assert.match(run('tasks','--id','first','--history'),/rework\tlogic/);
  console.log('OK: routing, file claim, progress deduplication, quiet inbox, retry, review and history');
} finally {
  // Only this run's newly created, isolated fixture directory.
  if(path.dirname(dir)===os.tmpdir() && path.basename(dir).startsWith('dispatch-cli-check-')) fs.rmSync(dir,{recursive:true,force:true});
}
