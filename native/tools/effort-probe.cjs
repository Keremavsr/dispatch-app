// Offline CLI wire smoke test. Supply absolute CLAUDE_BIN and CODEX_BIN paths.
// Only prints the model and effort sent to a disposable loopback endpoint.
const http=require('node:http'),fs=require('node:fs'),path=require('node:path'),os=require('node:os'),{spawn}=require('node:child_process');
const root=fs.mkdtempSync(path.join(os.tmpdir(),'dispatch-effort-'));
const env={PATH:process.env.PATH,SystemRoot:process.env.SystemRoot,TEMP:root,TMP:root, HOME:root,USERPROFILE:root,LOCALAPPDATA:root,APPDATA:root,CODEX_HOME:root,CLAUDE_CONFIG_DIR:root,CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC:'1',DISABLE_TELEMETRY:'1',DISABLE_AUTOUPDATER:'1',NO_PROXY:'localhost,127.0.0.1',HTTP_PROXY:'http://127.0.0.1:1',HTTPS_PROXY:'http://127.0.0.1:1'};
async function run(model,level){
const claude=model.startsWith('claude');
const server=http.createServer();let observed;
server.on('request',(req,res)=>{let data=[];req.on('data',b=>data.push(b));req.on('end',()=>{
let obj;try{obj=JSON.parse(Buffer.concat(data).toString())}catch{}
if(obj&&/\/(messages|responses)(\?|$)/.test(req.url)&&obj.model===model){observed=[obj.model,obj.output_config?.effort??obj.reasoning?.effort??'unset']}
res.writeHead(400,{'content-type':'application/json'});res.end(JSON.stringify({type:'error',error:{type:'invalid_request_error',message:'End of offline fixture'}}));
})});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));let base='http://127.0.0.1:'+server.address().port;
const args=claude?['--bare','-p','--no-session-persistence','--tools','','--model',model,'--effort',level,'Return OK']:['exec','--ignore-user-config','--skip-git-repo-check','--ephemeral','-m',model,'-c','model_reasoning_effort="'+level+'"','-c','model_provider="fixture"','-c','model_providers.fixture.name="fixture"','-c','model_providers.fixture.wire_api="responses"','-c','model_providers.fixture.base_url="'+base+'/v1"','Return OK'];
const child=spawn(claude?process.env.CLAUDE_BIN:process.env.CODEX_BIN,args,{cwd:root,windowsHide:true,env:{...env,ANTHROPIC_BASE_URL:base,ANTHROPIC_API_KEY:'offline-fixture',OPENAI_BASE_URL:base+'/v1'},stdio:['ignore','ignore','pipe']});
child.stderr.resume();
const timer=setTimeout(()=>child.kill(),14000);await new Promise(resolve=>child.on('close',resolve));clearTimeout(timer);
server.close();server.closeAllConnections();
let ok=observed?.[1]===level;console.log(model,level,observed?.[1]??'no request',ok?'PASS':'FAIL');
if(!ok){process.exitCode=1;}
}
(async()=>{for(const m of ['claude-fable-5-2','gpt-6.3-astra'])for(const l of (m.startsWith('claude')?['low','medium','high','xhigh','max']:['low','medium','high','xhigh','max',...(process.env.PROBE_ULTRA==='1'?['ultra']:[])]))await run(m,l)})().finally(()=>fs.rmSync(root,{recursive:true,force:true,maxRetries:3}));
