// Run with node helper-route.cjs <path-to-bellyflop>. No model calls or desktop input.
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const assert = require('node:assert/strict');
const { once } = require('node:events');
const { spawn } = require('node:child_process');
const { createInterface } = require('node:readline');
const exe = path.resolve(process.argv[2]);
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-helper-'));
const config = path.join(root, 'settings.json');
let hits = 0;
const server = require('node:http').createServer(async (req,res) => {
  let body = '';
  for await (const chunk of req) body += chunk;
  if (req.url !== '/fixture/task' || JSON.parse(body).task !== 'fixture-only') {
    res.writeHead(400).end('{}');
    return;
  }
  ++hits;
  res.end(JSON.stringify({model:'fixture',text:'confirmed'}));
});
async function probe(driver, inner) {
  fs.writeFileSync(config, JSON.stringify({driver,vision:''}));
  const env = {...process.env,DISPATCH_BELLYFLOP_SETTINGS:config,DISPATCH_HOME:root};
  if (inner) env.BELLYFLOP_INNER='1';
  else delete env.BELLYFLOP_INNER;
  const p=spawn(exe,['mcp'],{env,windowsHide:true,stdio:['pipe','pipe','ignore']});
  const lines=createInterface({input:p.stdout})[Symbol.asyncIterator]();
  const timer=setTimeout(()=>p.kill(),10000);
  async function request(id,method,params) {
    p.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n');
    for (;;) {
      const {done,value}=await lines.next();
      if (done) throw Error('MCP closed early');
      const r=JSON.parse(value);
      if (r.id===id) return r.result;
    }
  }
  try {
    await request(1,'initialize',{protocolVersion:'2024-11-05',clientInfo:{name:'fixture',version:'1'},capabilities:{}});
    p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    const result=await request(2,'tools/call',{name:'task',arguments:{task:'fixture-only'}});
    if(driver==='helper' && !inner) {
      assert.match(result.content[0].text,/confirmed/);
      const refused=await request(3,'tools/call',{name:'focus',arguments:{window:'w999999'}});
      assert.match(refused.content[0].text,/helper agent/);
    } else assert.match(result.content[0].text,/yourself/);
  } finally {
    p.stdin.end();
    if(p.exitCode===null) await once(p,'exit');
    clearTimeout(timer);
  }
}
(async()=>{
  try {
    server.listen(0,'127.0.0.1');
    await once(server,'listening');
    fs.writeFileSync(path.join(root,'bellyflop-bridge.json'),JSON.stringify({url:'http://127.0.0.1:'+server.address().port+'/fixture'}));
    await probe('self',false);
    await probe('helper',false);
    await probe('helper',true);
    assert.equal(hits,1);
    console.log('PASS: direct mode, helper dispatch, refusal of direct steps, no recursive helper calls');
  } finally {
    server.close();
    for(const f of ['settings.json','bellyflop-bridge.json']) if(fs.existsSync(path.join(root,f)))fs.unlinkSync(path.join(root,f));
    if(!fs.readdirSync(root).length)fs.rmdirSync(root);
  }
})().catch(e=>{console.error(e.message);process.exitCode=1});
