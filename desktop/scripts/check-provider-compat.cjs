// Inspect public CLI help only. Never invoke a prompt, login or print help text.
const fs=require("node:fs"), crypto=require("node:crypto"), {spawnSync}=require("node:child_process");
const specs=[
 ["codex",/resume/,/--sandbox|--ask-for-approval/],
 ["claude",/--resume/,/--permission-mode|--allowedTools/],
 ["agy",/--conversation/,/--dangerously-skip-permissions|--approval-mode|--yolo/],
 ["opencode",/--session/,/--permission|--dangerously-skip-permissions|--auto\b/],
 ["qodercli",/--resume/,/--permission-mode|--yolo|--dangerously-skip-permissions/],
 ["gemini",/--resume/,/--approval-mode|--yolo/],
 ["copilot",/--resume/,/--allow-tool|--allow-all-tools/]
];
const prior=process.argv[2]?JSON.parse(fs.readFileSync(process.argv[2],"utf8").replace(/^\uFEFF/,"")):[];
function run(cmd,args){
 const r=spawnSync(cmd,args,{windowsHide:true,timeout:12000,encoding:"utf8",stdio:["ignore","pipe","pipe"]});
 return r.status===0?r.stdout+"\n"+r.stderr:"";
}
const win=process.platform==="win32";
const rows=specs.map(([provider,res,perm])=>{
 const path=run(win?"where.exe":"which",[provider]).split(/\r?\n/).find(p=>win?/\.(cmd|exe)$/i.test(p):p.length>0);
 const call=(...args)=>!path?"":win&&/\.cmd$/i.test(path)?run("cmd.exe",["/d","/c",provider+".cmd",...args]):run(path,args);
 const version=call("--version").match(/\b\d+\.\d+(?:\.\d+)?(?:-[A-Za-z0-9.-]+)?/)?.[0]||"unavailable";
 const help=call("--help")+(provider==="opencode"?call("run","--help"):"");
 const row={provider,version,pathHash:path?crypto.createHash("sha256").update(path).digest("hex").slice(0,16):null,resume:res.test(help),permission:perm.test(help)};
 const old=prior.find(p=>p.provider===provider);
 const changed=!!old&&Object.keys(row).some(k=>row[k]!==old[k]);
 return {...row,changed,needsReview:!old||changed||!row.resume||!row.permission||version==="unavailable"};
});
console.log(JSON.stringify(rows,null,2));
