"""An update from end to end, on a computer of its own: a stand-in for GitHub, an installed Dispatch many versions behind, a download
that breaks off, the Update button, an installer that something is in the way of once, and Dispatch open again. python tests/update.py
Everything lies in .preview-home/update; the installed Dispatch, its settings and its updates are not touched."""
import os,sys,json,time,shutil,subprocess,threading,hashlib,base64,ctypes
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); H=os.path.join(root,'.preview-home','update'); shutil.rmtree(H,ignore_errors=True); app=H+r'\app\Dispatch.exe'; home=H+r'\home'; NEW='9.9.9'; name=f'Dispatch-Setup-{NEW}.exe'
sys.path.insert(0,os.path.join(root,'tools')); import drive
for d in (r'\app\resources\bin',r'\app\resources\assets',r'\home\.dispatch',r'\data',r'\tmp',r'\roaming'): os.makedirs(H+d)
def put(f,v): os.makedirs(os.path.dirname(f),exist_ok=True); open(f,'w',encoding='utf8').write(v if isinstance(v,str) else json.dumps(v))
shutil.copy(drive.exe,app); shutil.copy(os.path.join(root,'..','desktop','resources','bin','dispatch.exe'),H+r'\app\resources\bin'); shutil.copytree(os.path.join(root,'assets','builtin-agents'),H+r'\app\resources\assets\builtin-agents')
for f in ('local-icons.json','market-tools.json'): shutil.copy(os.path.join(root,'assets',f),H+r'\app\resources\assets')
P=H+r'\elma'; boss={'name':'boss','description':'Leads','provider':'claude','model':'claude-haiku-5-5','body':'Lead.','extra':{}}
put(P+'/.dispatch/operations/11111111-1111-4111-8111-111111111111.json',{'id':'11111111-1111-4111-8111-111111111111','name':'Elma','created':'2026-12-19T10:00:00.000Z','agents':[{'name':'boss','template':boss,'provider':'claude','model':'claude-haiku-5-5'}],'segments':[{'start':0,'end':None}]})
put(P+'/.dispatch/trust.json',{'trusted':True}); put(home+'/.dispatch/tabs.json',{'tabs':[P],'active':P}); put(home+'/.dispatch/bellyflop.json',{'goggles':'off'})
# The installer: it fails the first time, then puts "the new version" where the old one is, which only works once that one is closed.
put(H+'/setup.rs','''use std::{env,fs,io::Write}; fn main(){ let dir=env::var("TEST_UPDATE").unwrap(); let log=format!("{dir}/setup.log"); let app=format!("{dir}/app/Dispatch.exe"); let n=fs::read_to_string(&log).unwrap_or_default().lines().count();
let free=fs::OpenOptions::new().write(true).open(&app).is_ok(); writeln!(fs::OpenOptions::new().create(true).append(true).open(&log).unwrap(),"{} {}",env::args().skip(1).collect::<Vec<_>>().join(" "),if free {"free"} else {"locked"}).unwrap();
if n==0 { std::process::exit(3) } let old=fs::read(&app).unwrap(); fs::write(&app,old).unwrap(); fs::write(format!("{dir}/installed"),"x").unwrap(); }''')
subprocess.run(['rustc','-O','-o',H+'/setup.exe',H+'/setup.rs'],check=True,creationflags=subprocess.CREATE_NO_WINDOW); data=open(H+'/setup.exe','rb').read(); asked=[]
class GitHub(BaseHTTPRequestHandler):
    def log_message(s,*a): pass
    def do_GET(s):
        path=s.path.split('?')[0]
        if path.endswith('latest.yml'):
            b=f'version: {NEW}\nfiles:\n  - url: {name}\n    sha512: {base64.b64encode(hashlib.sha512(data).digest()).decode()}\n    size: {len(data)}\npath: {name}\nreleaseNotes: |-\n  - **Newest.** What changed.\n'.encode(); s.send_response(200); s.send_header('Content-Length',str(len(b))); s.end_headers(); return s.wfile.write(b)
        at=int((s.headers.get('Range') or 'bytes=0-')[6:-1]); asked.append((path,at)); s.send_response(206 if at else 200); s.send_header('Content-Length',str(len(data)-at))
        if at: s.send_header('Content-Range',f'bytes {at}-{len(data)-1}/{len(data)}')
        s.end_headers(); s.wfile.write(data[at:] if at else data[:len(data)//2]); s.wfile.flush(); s.close_connection=True
web=ThreadingHTTPServer(('127.0.0.1',0),GitHub); threading.Thread(target=web.serve_forever,daemon=True).start()
for k in ('DISPATCH_NATIVE_HOME','DISPATCH_HOME','DISPATCH_AGENT','DISPATCH_TEST_HOME','DISPATCH_NATIVE_REHEARSAL'): os.environ.pop(k,None)
os.environ.update(USERPROFILE=home,APPDATA=H+r'\roaming',DISPATCH_CORE_DATA=H+r'\data',TEMP=H+r'\tmp',TMP=H+r'\tmp',TEST_UPDATE=H,DISPATCH_UPDATE_FEED=f'http://127.0.0.1:{web.server_port}/releases/latest/download/')
bad=0
def check(what,ok,more=''): global bad; bad+=not ok; print('ok  ' if ok else 'FAIL',what,more,flush=True); return ok
def until(f,most):
    end=time.time()+most
    while time.time()<end:
        r=f()
        if r: return r
        time.sleep(.1)
drive.exe=app; copy=H+r'\roaming\Dispatch\update\Dispatch-Update.exe'; a=drive.App(); first=home+r'\.dispatch\first-frame-ms'; there=a.bounds
try:
    B=f'label:"Update to {NEW}"'; check('the update is offered',bool(until(lambda:there(B),45))); check('one download, and the rest of it after it broke off',asked==[(f'/releases/download/v{NEW}/{name}',0),(f'/releases/download/v{NEW}/{name}',len(data)//2)],asked)
    a.step('click '+B); a.step('see id:notes-yes'); until(lambda:os.path.exists(copy),15); time.sleep(8); a.step('shot update-offer'); os.path.exists(first) and os.remove(first); t=time.time(); a.cmd('click id:notes-yes'); gone=until(lambda:a.p.poll() is not None,30); took=time.time()-t; check('Dispatch closes',bool(gone),f'{took:.1f} s')
    check('the new version is put in its place',bool(until(lambda:os.path.exists(H+'/installed'),30))); check('and Dispatch is open again',bool(until(lambda:os.path.exists(first),30)),f'{time.time()-t:.1f} s after the click')
    l=open(H+'/setup.log').read().splitlines(); check('the installer ran twice, with Dispatch closed',l==['--updated /S free']*2,l); print(open(H+r'\roaming\Dispatch\update\update.log').read() if os.path.exists(H+r'\roaming\Dispatch\update\update.log') else 'no log')
finally:
    # Only the Dispatch of this test: the one the user works in has another path.
    subprocess.run(['powershell','-NoProfile','-Command',f"Get-Process Dispatch,Dispatch-Update* -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -like '{H}\\*' }} | Stop-Process -Force"],creationflags=subprocess.CREATE_NO_WINDOW)
sys.exit(bool(bad or a.bad))
