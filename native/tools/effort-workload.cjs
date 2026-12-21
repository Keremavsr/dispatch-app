// Opt-in real subscription comparison, no user data. Run in an empty temp folder.
const {spawn}=require('node:child_process'),fs=require('node:fs'),path=require('node:path');
const dir=process.cwd(), choices=JSON.parse(fs.readFileSync('choices.json')), cases=require('./effort-workload.json');
if(!process.env.CODEX_BIN||process.env.OPENAI_API_KEY||process.env.OPENAI_BASE_URL||process.env.DISPATCH_REAL_BENCH!=='1')throw Error('Use a signed-in Codex CLI without API overrides and explicitly enable the real benchmark');
if(choices.length!==cases.length||choices.some(s=>!['gpt-6.1-terra','gpt-6.2-sol','gpt-6.3-astra'].includes(s.model)||!['low','medium','high','xhigh'].includes(s.effort)))throw Error('Unexpected model or effort');
const reverse=process.env.REVERSE_ORDER==='1';
const wd=fs.mkdtempSync(path.join(dir,'empty-'));
const run=(i,auto)=>new Promise((resolve,reject)=>{
 const [id,task,expected]=cases[i],sel=choices[i];
 if(sel.case!==id)throw Error('Fixture mismatch');
 const m=auto?sel.model:'gpt-6.3-astra', effort=auto?sel.effort:'default';
 const args=['exec','--ignore-user-config','--skip-git-repo-check','--ephemeral','--sandbox','read-only','--json','-m',m,...(auto?['-c','model_reasoning_effort="'+effort+'"']:[]),'Answer directly. Do not use any tools. No explanation. '+task];
 const started=Date.now(),p=spawn(process.env.CODEX_BIN,args,{cwd:wd,windowsHide:true,stdio:['ignore','pipe','pipe']});let out='';
 p.stdout.on('data',b=>out+=b.toString());p.stderr.resume();p.on('error',reject);
 const timer=setTimeout(()=>p.kill(),90000);
 p.on('close',code=>{
 clearTimeout(timer);
 const ev=out.split('\n').flatMap(l=>{try{return [JSON.parse(l)]}catch{return []}});
 const answer=ev.filter(e=>e.item?.type==='agent_message').at(-1)?.item?.text?.trim().replace(/\r/g,'');
 const u=ev.find(e=>e.type==='turn.completed')?.usage;
 if(code||!u||!answer||ev.some(e=>e.item?.type==='command_execution')){reject(Error(id+' '+m+' failed: '+code+' '+ev.map(e=>e.type).join(',')));return}
 const row={id,arm:auto?'auto':'fixed',model:m,effort,ok:answer===expected,ms:Date.now()-started,input:u.input_tokens,cache:u.cached_input_tokens,output:u.output_tokens};
 if(![row.input,row.cache,row.output].every(Number.isFinite))return reject(Error('Unknown usage fields: '+Object.keys(u).join(',')));
 fs.appendFileSync('results.jsonl',JSON.stringify(row)+'\n');console.log(id,row.arm,row.ok,row.ms,row.input,row.cache,row.output);
 resolve();
 });
});
(async()=>{for(const i of (reverse?[...cases.keys()].reverse():[...cases.keys()]))for(const a of [(i%2===1)!==reverse,(i%2===0)!==reverse]){if(fs.existsSync('results.jsonl')&&fs.readFileSync('results.jsonl','utf8').trim().split('\n').map(JSON.parse).some(x=>x.id===cases[i][0]&&x.arm===(a?'auto':'fixed')))continue; await run(i,a)}})().catch(e=>{console.error(e.message);process.exitCode=1});
