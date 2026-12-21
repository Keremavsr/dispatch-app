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
  const git=(...args)=>execFileSync('git',args,{cwd:dir,env,windowsHide:true,encoding:'utf8',timeout:12000});
  git('init','--quiet');
  git('add','new.txt');
  git('-c','user.name=Dispatch Fixture','-c','user.email=fixture@example.invalid','-c','commit.gpgSign=false','commit','-qm','fixture');
  const isolated=(action)=>run('tasks','--id','second','--workspace',action);
  const firstAttempt=isolated('start').match(/^Attempt 1: (.+)$/m)[1];
  const userFile=path.join(dir,'new.txt');
  fs.writeFileSync(userFile,'concurrent edit');
  fs.writeFileSync(path.join(firstAttempt,'new.txt'),'worker edit');
  assert.match(isolated('diff'),/worker edit/);
  const secondAttempt=isolated('reset').match(/^Attempt 2: (.+)$/m)[1];
  assert.equal(fs.readFileSync(userFile,'utf8'),'concurrent edit');
  assert.equal(fs.readFileSync(path.join(firstAttempt,'new.txt'),'utf8'),'worker edit');
  assert.equal(fs.readFileSync(path.join(secondAttempt,'new.txt'),'utf8'),'fixture');
  for(const attempt of [firstAttempt,secondAttempt]){
    assert.equal(path.dirname(attempt),path.dirname(dir));
    assert.match(path.basename(attempt),/^dispatch-task-[0-9]+$/);
    git('worktree','remove','--force',attempt);
  }
  fs.writeFileSync(path.join(dir,'response.json'),JSON.stringify({test:[{ok:true}],irrelevant:'omitted'}));
  const summary=run('summarize','--file','response.json','--fields','/test/0/ok');
  assert.match(summary,/true/);
  assert.doesNotMatch(summary,/omitted/);
  const fingerprint=summary.match(/fingerprint ([0-9a-f]+)/)[1];
  assert.match(run('summarize','--file','response.json','--fields','/test/0/ok','--since',fingerprint),/^unchanged/);
  fs.writeFileSync(path.join(dir,'before.txt'),'same\nold\n');
  fs.writeFileSync(path.join(dir,'after.txt'),'same\nnew\n');
  const delta=run('summarize','--before','before.txt','--file','after.txt','--exit-code','0');
  assert.match(delta,/\+ new/);assert.doesNotMatch(delta,/same/);
  assert.equal(run('summarize','--calc','0.1 + 0.2').trim(),'3/10');
  write('budget.json',{Operation:'fixture',Expires:new Date(Date.now()+60000),Reserve:1,DeadlineSeconds:60,MaxCents:0,
    Agents:{two:{Provider:'codex',Model:'gpt-6.2-sol',ProjectAllowed:true,Permission:true,Remaining:10,Required:1,Seconds:12,Cents:0}}});
  assert.match(run('recommend','--task','code','--eligible','two','--constraints','.dispatch/budget.json'),/two codex/);
  write('costs.json',{AsOf:new Date(),Tasks:{first:{StartedAt:first.startedAt,PaidUSDCents:0}}});
  assert.match(run('tasks','--usage','--costs','.dispatch/costs.json'),/first\tunknown\tunknown\t0/);
  next.status='done'; next.endedAt=new Date().toISOString();
  write('tasks.json',[first,next]);
  run('tasks','--id','second','--review','accepted');
  assert.match(run('tasks','--usage'),/accepted\t-\t1\tfirst/);
  assert.match(run('tasks','--id','first','--history'),/rework\tlogic/);
  console.log('OK: isolation, reset, summary, routing, file claim, progress deduplication, quiet inbox, retry, review and history');
} finally {
  // Only this run's newly created, isolated fixture directory.
  if(path.dirname(dir)===os.tmpdir() && path.basename(dir).startsWith('dispatch-cli-check-')) fs.rmSync(dir,{recursive:true,force:true});
}
