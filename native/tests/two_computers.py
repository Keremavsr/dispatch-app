"""Settings > Other computers, with two real Dispatch windows: one shares itself, the other works on it. python tests/two_computers.py
Each has its own settings, project and stand-in agents; a port of its own keeps it away from the Dispatch in use. It goes over the
network address of this computer, as another computer would. `sh tools/check.sh` runs it."""
import sys,os,time,json,shutil,socket,glob
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path.insert(0,os.path.join(root,'tools')); import drive
base=os.path.join(root,'.preview-home','two'); shutil.rmtree(base,ignore_errors=True); bad=0; shots=drive.out
def check(what,ok,more=''):
    global bad; bad+=not ok; print('ok  ' if ok else 'FAIL',what,'' if ok else more,flush=True)
def put(f,v): os.makedirs(os.path.dirname(f),exist_ok=True); open(f,'w',encoding='utf8').write(json.dumps(v,ensure_ascii=False))
def look(c,name):
    try: c.app.step('shot '+name)
    except Exception as e: print('no picture:',e,drive.u.IsIconic(c.app.hwnd() or 0),c.app.p.poll(),flush=True)
def free():
    s=socket.socket(); s.bind(('0.0.0.0',0)); p=s.getsockname()[1]; s.close(); return p
def lan():
    s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
    try: s.connect(('8.8.8.8',80)); return s.getsockname()[0]
    except OSError: return '127.0.0.1'
    finally: s.close()
class Computer:
    """One Dispatch with a home of its own."""
    def __init__(s,name): s.name=name; s.home=os.path.join(base,name); s.project=os.path.join(s.home,name+'-project'); s.extra=os.path.join(s.home,name+'-extra'); os.makedirs(s.home+'/tmp'); s.app=None
    def settings(s,i,port):
        id=f'{str(i)*8}-1111-4111-8111-111111111111'; boss={'name':'boss','description':'Leads','provider':'claude','model':'claude-haiku-5-5','body':'Lead.','extra':{}}
        put(f'{s.project}/.dispatch/operations/{id}.json',{'id':id,'name':s.name,'created':'2026-12-19T10:00:00.000Z','agents':[{'name':'boss','template':boss,'task':''}]})
        put(f'{s.project}/.dispatch/trust.json',{'trusted':True}); put(s.home+'/.dispatch/tabs.json',{'tabs':[s.project]+([s.extra] if i==1 else []),'active':s.project})
        if i==1: put(f'{s.extra}/.dispatch/operations/{id}.json',{'id':id,'name':'Extra','created':'2026-12-19T10:00:00.000Z','agents':[{'name':'boss','template':boss,'task':''}]}); put(f'{s.extra}/.dispatch/trust.json',{'trusted':True})
        for d in ('.dispatch','electron'): put(f'{s.home}/{d}/remote.json',{'port':port})
    def open(s):
        os.environ.update(DISPATCH_NATIVE_HOME=s.home,TEMP=s.home+'\\tmp',TMP=s.home+'\\tmp',DISPATCH_TEST_TABS='1'); os.environ.pop('DISPATCH_NATIVE_REHEARSAL',None)
        drive.out=os.path.join(shots,'two-'+s.name); os.makedirs(drive.out,exist_ok=True); s.app=drive.App()
    def close(s): s.app and s.app.close(); s.app=None
    def there(s,sel,want=True,limit=25):
        end=time.time()+limit
        while time.time()<end:
            if (s.app.bounds(sel) is not None)==want: return True
            time.sleep(.2)
        return False
    def ready(s): ok=s.there('label:"Message boss…"'); time.sleep(2.5); return ok
    def to_sharing(s): s.app.step('click id:settings'); time.sleep(1); s.app.step('scroll 700 600 0 -520'); time.sleep(1)
    def config(s):
        for f in (s.home+'/.dispatch/remote.json',s.home+'/electron/remote.json'):
            try: v=json.load(open(f,encoding='utf8'))
            except (OSError,ValueError): continue
            if len(v)>1: return v
        return {}
    def said(s,text,where=None): return any(text in open(f,encoding='utf8',errors='replace').read() for f in glob.glob((where or s.project)+'/.dispatch/**/*.jsonl',recursive=True))
    def say(s,text): s.app.step('click label:"Message boss…"'); s.app.step('type '+text); s.app.step('key enter')
port=free(); far,near=Computer('far'),Computer('near'); far.settings(1,port); near.settings(2,free())
def typed(name):
    """A terminal opened there takes what is typed here, letter by letter."""
    f=name+'.txt'; near.app.step('click id:TERMINALS'); time.sleep(1); near.app.step('click id:new-shell'); near.there('id:term-new'); time.sleep(5) # the new terminal has the keyboard
    for part in ("'abc",'def',"'>",f): near.app.step('type '+part) # no spaces: the driver drops them at the ends
    near.app.step('key enter'); end=time.time()+10
    while time.time()<end and not os.path.exists(f'{far.project}/{f}'): time.sleep(.2)
    check('what is typed in a terminal arrives there, in its order',os.path.exists(f'{far.project}/{f}') and not os.path.exists(f'{near.project}/{f}'))
def answers(when,text):
    near.say(text); check(f'{when}: the agent there answers',near.there(f'label:"Received: {text}"'))
    check(f'{when}: it ran on the other computer, not on this one',far.said(text) and not near.said(text),(far.said(text),near.said(text)))
try:
    far.open(); check('the computer that shares opens',far.ready()); far.to_sharing(); far.app.step('click id:rm-share')
    check('it shows its link',far.there('id:rm-copy')); token=far.config().get('token',''); link=f'dispatch://{lan()}:{port}/{token}?name=far'
    near.open(); check('the other computer opens',near.ready()); near.to_sharing(); near.app.step('click label:"dispatch://…"'); near.app.step('type '+link); near.app.step('click id:rm-join')
    check('it connects with the link',near.there('id:remote-badge')); look(near,'connected'); near.app.step('click id:chat'); near.ready(); answers('connected','merhaba'); typed('yazdim')
    check('its projects are the tabs',near.there('label:"far-project"') and near.there('label:"far-extra"') and near.there('label:"near-project"',False)); look(near,'tabs')
    near.app.step('click label:"far-extra"'); near.ready(); near.say('ikinci'); check('the second project answers',near.there('label:"Received: ikinci"'))
    check('it ran in that project',far.said('ikinci',far.extra) and not far.said('ikinci'),(far.said('ikinci',far.extra),far.said('ikinci')))
    far.app.step('click id:chat'); time.sleep(1.5); look(far,'own')
    check('the other computer keeps its own in front',far.app.bounds('label:"Received: ikinci"') is None and far.app.bounds('label:"Received: merhaba"') is not None)
    near.app.step('click label:"far-project"'); check('and back',near.there('label:"Received: merhaba"') and near.there('label:"Received: ikinci"',False)); near.app.step('click label:"far-extra"'); check('once more',near.there('label:"Received: ikinci"'))
    import urllib.request as web # a Dispatch before 0.2.11 knows no tabs: it asks for the folder, then reads what is there
    old=lambda c,*v: json.load(web.urlopen(web.Request(f'http://{lan()}:{port}/invoke?token={token}&client=old',json.dumps({'channel':c,'args':v}).encode()),timeout=20)).get('value')
    same=lambda x,y: os.path.normcase(os.path.normpath(x))==os.path.normcase(os.path.normpath(y))
    was=old('info')['workspace']; old('workspace',far.extra); check('an older Dispatch gets to the other open project too',same(was,far.project) and same(old('info')['workspace'],far.extra)); check('and nothing moves on the screen there',far.there('label:"Received: merhaba"',limit=3))
    far.close(); check('a lost connection is said',near.there('id:rg-leave'))
    far.open(); check('the shared computer is back',far.ready()); check('it connects again by itself',near.there('id:rg-leave',False)); check('in the project it was in',near.there('label:"Received: ikinci"')); near.app.step('click label:"far-project"'); near.ready(); answers('after its restart','tekrar')
    near.close(); near.open(); check('after a restart here it connects by itself',near.there('id:remote-badge') and near.ready()); answers('after a restart here','yine')
    far.to_sharing(); far.app.step('click id:rm-share'); check('with sharing off the connection ends',near.there('id:rg-leave')); look(near,'lost')
    near.app.step('click id:rg-leave'); check('back on this computer',near.there('id:remote-badge',False) and not near.config().get('target')); check('with its own project',near.there('label:"near-project"') and near.there('label:"far-extra"',False)); near.ready(); near.say('burada')
    check('it works here again',near.there('label:"Received: burada"') and near.said('burada') and not far.said('burada'))
finally:
    for c in (near,far):
        if c.app: bad+=c.app.bad; c.close()
sys.exit(1 if bad else 0)
