"""Starts a real boss in a new folder, answers the trust question and prints what the agent's terminal gets."""
import os,sys,json,time,subprocess,urllib.request,re
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); H=root+r'\.preview-home\gercek'; sys.path.insert(0,root+'/tools')
p=H+f'\\git{int(time.time())%100000}'; os.makedirs(p); subprocess.run(['git','init','-q'],cwd=p); open(H+'/last-project','w').write(p); json.dump({'tabs':[p],'active':p},open(H+'/.dispatch/tabs.json','w'))
os.environ.update(DISPATCH_NATIVE_REAL='1',DISPATCH_NATIVE_HOME=H,TEMP=H+r'\tmp',TMP=H+r'\tmp'); import drive
a=drive.App(); a.hwnd(); time.sleep(11); r=json.load(open(H+r'\.dispatch\remote.json'))
def inv(c,*x): return json.loads(urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{r['port']}/invoke?token={r['token']}&client=probe",json.dumps({'channel':c,'args':x}).encode()),timeout=10).read()).get('value')
for l in ['click label:"Home"','wait 2','click label:"Model"','wait 1','click label:"claude-haiku-5-5"','wait 1','click label:"Start operation"','wait 8']: a.step(l)
t0=time.time(); seen=len(inv('output','boss')); print('before',repr(inv('output','boss')[-300:])); a.step('click label:"Trust this folder"'); 
for i in range(36):
    o=inv('output','boss')
    if len(o)!=seen: print(f'{time.time()-t0:.1f}s +{len(o)-seen}',repr(re.sub(r'\x1b\[[0-9;?]*[a-zA-Z]','',o[seen:]))[:300]); seen=len(o)
    time.sleep(.5)
a.step('shot t1'); a.p.kill()
