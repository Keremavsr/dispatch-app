"""What was reported broken once and must stay whole, each in an app of its own. python tests/reported.py [names]
Off screen, with two made-up projects and stand-in agents; `sh tools/check.sh` runs all of them."""
import sys,os,time,json,shutil,subprocess
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path.insert(0,os.path.join(root,'tools'))
names=['drafts','links','long-text','switch','behind','scroll-up','frames','remember','question','video','tools','model','new-chat','first-look','moving','late-step','leave-new-chat']
if len(sys.argv)!=2:
    todo=sys.argv[1:] or names; bad=0; runs={}
    while todo or runs:
        while todo and len(runs)<3: n=todo.pop(0); runs[n]=subprocess.Popen([sys.executable,__file__,n],creationflags=subprocess.CREATE_NO_WINDOW,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,encoding='utf8',errors='replace',env={**os.environ,'PYTHONIOENCODING':'utf8'})
        time.sleep(.3)
        for n,p in list(runs.items()):
            if p.poll() is None: continue
            t=p.stdout.read(); bad|=p.returncode!=0; print('ok   ' if p.returncode==0 else 'FAIL ',n,flush=True); del runs[n]
            if p.returncode: print('\n'.join('      '+l for l in t.splitlines() if not l.startswith('> ') or 'FAILED' in l))
    sys.exit(bool(bad))
name=sys.argv[1]; H=os.path.join(root,'.preview-home','reported-'+name); shutil.rmtree(H,onexc=lambda f,p,e:(os.path.exists(p) and (os.chmod(p,0o700),f(p)))); os.makedirs(H+'/tmp'); A,B=os.path.join(H,'elma'),os.path.join(H,'armut')
def put(f,v): os.makedirs(os.path.dirname(f),exist_ok=True); open(f,'w',encoding='utf8').write(v if isinstance(v,str) else json.dumps(v,ensure_ascii=False))
boss={'name':'boss','description':'Leads','provider':'claude','model':'claude-haiku-5-5','body':'Lead.','extra':{}}
for i,(d,n) in enumerate(((A,'Elma'),(B,'Armut'))):
    if name!='model' or d==A: put(f'{d}/.dispatch/operations/{str(i+1)*8}-1111-4111-8111-111111111111.json',{'id':f'{str(i+1)*8}-1111-4111-8111-111111111111','name':n,'created':'2026-12-19T10:00:00.000Z','agents':[{'name':'boss','template':boss,'provider':'claude','model':'claude-haiku-5-5'}],'segments':[{'start':0,'end':None}]})
    if name=='scroll-up' and d==A: put(f'{d}/.dispatch/log.jsonl',''.join(json.dumps({'id':f'm{k}','from':'boss' if k%2 else 'you','to':'you' if k%2 else 'boss','text':f'Message {k}. '+'Some words to fill the line. '*(3+k%4),'kind':'send','time':'2026-12-19T12:00:00.000Z'})+'\n' for k in range(24)))
    put(f'{d}/.dispatch/trust.json',{'trusted':True}); put(f'{d}/.dispatch/memory-candidates.json',{'items':[{'id':f'{n}{k}','t':'2026-12-19T12:00:00Z','by':'boss','tool':'create_entities','scope':'project','status':'pending','note':f'{n} {k}','args':{'entities':[{'name':n,'entityType':'decision','summary':'x','observations':[f'{n} {k}']}]}} for k in (1,2)]} if name=='remember' else {'items':[]})
put(H+'/.dispatch/tabs.json',{'tabs':[A,B],'active':A})
os.environ.update(DISPATCH_NATIVE_HOME=H,TEMP=H+'\\tmp',TMP=H+'\\tmp',DISPATCH_TEST_TABS='1'); os.environ.pop('DISPATCH_NATIVE_REHEARSAL',None)
def play(*lines):
    put(H+'/lines.jsonl','\n'.join(json.dumps({'after':a,'channel':c,'value':v},ensure_ascii=False) for a,c,v in lines)); os.environ['DISPATCH_NATIVE_REHEARSAL']=H+'/lines.jsonl'
step=lambda i:{'kind':'tool','id':f's{i}','tool':'Bash','act':'run','target':f'cargo check {i}','detail':{'text':'x'}} if i%3 else {'kind':'text','id':f't{i}','text':f'Step {i}: reading the code and checking the lines.'}
work=[(200,'activity',{'turn':True,'steps':[step(i) for i in range(12)]}),(50,'status-line',{'word':'Thundering','tokens':'↓ 7 tokens'})]
if name in('scroll-up','frames'): play(*work,*[(400,'activity',{'steps':[step(i)]}) for i in range(12,60)])
if name in('switch','new-chat','moving'): play(*work)
if name=='late-step': play(*work,(1500,'activity',{'turn':False}),(2500,'activity',{'steps':[step(13)]}))
if name=='first-look': os.environ['DISPATCH_TEST_HOOK']='1'; put(B+'/.dispatch/log.jsonl',''.join(json.dumps({'id':f'm{k}','from':'boss' if k%2 else 'you','to':'you' if k%2 else 'boss','text':f'Armut sozu {k}.','kind':'send','time':'2026-12-19T12:00:00.000Z'})+'\n' for k in range(8)))
if name=='long-text':
    import wave,struct,math
    w=wave.open(H+'/ses.wav','w'); w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(b''.join(struct.pack('<h',int((9000*math.sin(i*.09)*abs(math.sin(i*.0006)) if 8000<i<40000 else 0)+20*math.sin(i*1.7))) for i in range(48000))); w.close(); os.environ.update(DISPATCH_TEST_HOOK='1',DISPATCH_NATIVE_MIC_FILE=H+'\\ses.wav')
clip=f'{A}/.dispatch/outputs/boss/klip.mp4'.replace('\\','/')
if name=='video': os.makedirs(os.path.dirname(clip)); shutil.copy(os.path.join(root,'tests','klip.mp4'),clip); play((200,'message',{'text':f'Here it is:\n\n![Klip]({clip})'}))
if name=='tools':
    T=H+'/.dispatch/tools-src'; git=lambda *x:subprocess.run(['git',*x],check=True,capture_output=True,text=True,creationflags=subprocess.CREATE_NO_WINDOW).stdout.strip()
    os.makedirs(T+'/plain'); git('clone','-q','--depth','3','https://github.com/fatihacan1/dispatch-warden.git',T+'/warden'); newest=git('-C',T+'/warden','rev-parse','HEAD'); git('-C',T+'/warden','reset','-q','--hard','HEAD~1')
    tool=lambda i,n,c,auto:{'id':i,'name':n,'command':c,'cwd':os.path.join(H,'.dispatch','tools-src',i),'note':'n','autostart':auto,'agents':False}
    put(H+'/.dispatch/custom-tools.json',[tool('warden','My Warden','npm run warden',False),tool('plain','Plain','echo started> ran.txt',True)]); os.environ['DISPATCH_TEST_TOOLS']='1'
if name=='model': put(A+'/.dispatch/agents/boss.md','---\nname: boss\ndescription: x\nprovider: claude\nmodel: claude-haiku-5-5\nrole: boss\n---\n\nLead.\n')
if name=='model': put(H+'/.claude/cache/model-catalog/test-cc.json',{'fetchedAt':9e12,'catalog':{'config':{'models':[{'id':'claude-'+m,'section':'main' if i<4 else 'overflow'} for i,m in enumerate(('opus-5-6','sonnet-5-6','fable-5-2','haiku-5-5','opus-5-5','sonnet-5-5','fable-5-1','sonnet-5','opus-5'))]}}})
import drive
from PIL import ImageChops
a=drive.App(); st=a.step; BOX='label:"Message boss…"'
def check(what,ok,more=''): a.bad+=not ok; print('ok  ' if ok else 'FAIL',what,more,flush=True)
def pic(x,y,w,h): return drive.grab(a.hwnd()).crop(tuple(round(v*a.k) for v in (x,y,x+w,y+h)))
def colours(im): return im.get_flattened_data() if hasattr(im,'get_flattened_data') else im.getdata()
def blue(im): return sum(1 for r,g,b in colours(im) if b>150 and b-r>60)
def tab(n): st(f'click label:"{n}"'); time.sleep(.5)
def say(t): st('click '+BOX); st('type '+t)
def far(p,q): return sum(ImageChops.difference(p,q).convert('L').point(lambda v:255 if v>40 else 0).histogram()[255:])
def line(): st('away'); time.sleep(.4); return pic(132,756,700,24)
def model():
    # The line under the pointer is the one that is chosen, also when the click comes while the list opens.
    f=f'{A}/.dispatch/operations/11111111-1111-4111-8111-111111111111.json'; now=lambda:json.load(open(f,encoding='utf8'))['agents'][0]['model']
    for i in range(12):
        want='claude-'+('opus-5-6','sonnet-5-6','opus-5-5')[i%3]; st('click id:agent-model'); st(f'click label:"{want}"'); [time.sleep(.2) for _ in range(25) if now()!=want]; check(f'{want} is what the agent gets',now()==want,now())
    # A model chosen on the start screen stays chosen when another project with other boss templates comes to the front.
    st('click label:"Home"'); st('see id:start'); time.sleep(.5); st('click id:Model'); time.sleep(.6); st('click label:"claude-opus-5-6"'); time.sleep(.4); st('click id:tab-1'); time.sleep(2.5)
    if a.bounds('id:start') is None: st('click label:"Home"')
    st('see id:start'); st('click id:start'); time.sleep(3); p=B+'/.dispatch/operations'; got=[json.load(open(f'{p}/{x}',encoding='utf8'))['agents'][0]['model'] for x in os.listdir(p) if x.endswith('.json')]; check('the start screen starts what was chosen',got==['claude-opus-5-6'],got)
def drafts():
    none=line(); say('elma icin yarim mesaj'); mine=line(); check('the words are in the box',far(none,mine)>200); tab('armut'); check('the other project has an empty box',far(none,line())<60); say('armut'); tab('elma'); check('back here the words are still there',far(mine,line())<60); tab('armut'); check('and there its own',far(mine,line())>200)
def links():
    say('bak burada'); plain=blue(pic(132,756,700,24)); st('type  https://example.com/sayfa tamam'); n=blue(pic(132,756,700,24)); check('a link is blue, other words are not',n>300 and plain<150,(plain,n))
def long_text():
    st('click '+BOX)
    for i in range(36): st(f'type {i} uzun bir metin, satirlari doldurmak icin yazildi; bir satir daha, bir satir daha. ')
    time.sleep(.5); m=a.bounds('id:mic'); x,y=400,m[1]-90; st('away'); area=lambda:pic(132,m[1]-150,800,120); end=area(); st(f'scroll {x} {y} 0 900'); st('away'); time.sleep(.6); top=area(); check('the box scrolls up',far(top,end)>200)
    st('click id:mic'); time.sleep(6); st('away'); now=area(); check('spoken words do not move what is read',far(top,now)<60,far(top,now)); st(f'scroll {x} {y} 0 -3000'); st('away'); time.sleep(.6); check('and they are at the end',far(area(),end)>100)
def switch():
    say('basla'); st('key enter'); st('see label:"Steps"'); time.sleep(1); tab('armut'); check('the other project is not working',a.bounds('label:"Steps"') is None); tab('elma'); check('the steps are there at once',a.bounds('label:"Steps"') is not None)
def new_chat():
    # After "New chat" the window kept the old conversation's name: the next look at another project then took this one for a stranger and dropped what the agent was doing.
    st('click id:new-chat'); st('see id:confirm-yes'); st('click id:confirm-yes'); time.sleep(3); say('basla'); st('key enter'); st('see label:"Steps"'); time.sleep(1); tab('armut'); time.sleep(1); tab('elma')
    check('the steps are there at once, also in a new chat',a.bounds('label:"Steps"') is not None); time.sleep(3); check('and they stay',a.bounds('label:"Steps"') is not None); check('with the message',a.bounds('label:"basla"') is not None)
def first_look():
    # A project that was not in front since the start: what was said there and what its agent does are there the moment it is shown, not read anew.
    time.sleep(4); open(H+'/hook.txt','a',encoding='utf8').write(json.dumps(['tab',{'path':B,'channel':'activity','value':{'name':'boss','turn':True,'steps':[step(i) for i in range(6)]}}])+'\n'); time.sleep(.6)
    st('click label:"armut"'); check('what was said is there at once',a.bounds('label:"Armut sozu 7."') is not None); time.sleep(.5); check('and what the agent does',a.bounds('label:"Steps"') is not None); time.sleep(3); check('and it stays',a.bounds('label:"Steps"') is not None); check('with the words',a.bounds('label:"Armut sozu 7."') is not None)
def moving():
    # What moves while an agent works lies in a thin layer: the app under it is not drawn again for it, and nothing of it shines through what lies over the chat.
    say('basla'); st('key enter'); st('see label:"Steps"'); st('away'); time.sleep(3)
    rows=lambda:[l.split() for l in open(a.frames).read().split('\n')[:-1]]; n=len(rows()); time.sleep(5); r=rows()[n:]; drawn=sum(x[2]=='1' for x in r)/max(1,len(r)); check('it moves',len(r)>50,len(r)); check('without drawing the app each time',drawn<.4,f'{drawn:.0%} of {len(r)}')
    b=a.bounds('label:"Steps"'); light=lambda:pic(180,b[1]-4,420,b[3]+8); one=light(); moved=0
    for _ in range(8): time.sleep(.15); moved=max(moved,far(one,light()))
    check('the light runs over the words',moved>0,moved); st('click '+BOX); st('type @'); time.sleep(1); m=a.bounds('id:mic'); lies=lambda:pic(130,b[1]-20,900,b[3]+40); one=lies(); worst=0
    for _ in range(10): time.sleep(.15); worst=max(worst,far(one,lies()))
    check('not over the list for "@"',worst==0,worst); st('key escape')
def late_step():
    # Steps that come after the end of a turn was told mean that the agent goes on.
    say('basla'); st('key enter'); st('see id:stop'); st('gone id:stop'); st('see id:stop')
def leave_new_chat():
    # A new chat is made while the user already looks at another project: that one keeps its conversation, and the new chat is empty.
    say('elmada biter'); st('key enter'); st('see label:"Received: elmada biter"'); tab('armut'); say('armutta kalir'); st('key enter'); st('see label:"Received: armutta kalir"'); tab('elma')
    st('click id:new-chat'); st('see id:confirm-yes'); st('click id:confirm-yes'); st('click label:"armut"'); time.sleep(4); check('the other project keeps its words',a.bounds('label:"Received: armutta kalir"') is not None); tab('elma'); time.sleep(1); check('the new chat is empty',a.bounds('label:"Received: elmada biter"') is None)
    say('yeni soz'); st('key enter'); st('see label:"Received: yeni soz"'); tab('armut'); tab('elma'); check('and keeps what is said in it',a.bounds('label:"Received: yeni soz"') is not None)
def behind():
    say('selam'); st('key enter'); st('click label:"armut"'); time.sleep(3); check('the answer stays out of the other chat',a.bounds('label:"Received: selam"') is None); tab('elma'); check('it is there on return',a.bounds('label:"Received: selam"') is not None)
def scroll_up():
    say('basla'); st('key enter'); time.sleep(2); area=lambda:pic(180,115,700,260); end=area(); st('scroll 540 400 0 500'); st('away'); time.sleep(1); p=area(); check('it scrolls up',far(p,end)>200); worst=0
    for _ in range(16): time.sleep(.5); worst=max(worst,far(p,area()))
    check('new steps do not pull it down',worst<60,worst)
def frames():
    say('basla'); st('key enter'); st('away'); time.sleep(2); n=lambda:len(open(a.frames).read().split('\n')); f=n(); time.sleep(5); r=(n()-f)/5; check('a working agent does not redraw the window faster than it must',5<r<80,f'{r:.0f} a second')
def answers(d): return [x['status'] for x in json.load(open(d+'/.dispatch/memory-candidates.json',encoding='utf8'))['items']]
def remember():
    no=lambda:(st('move 1398 784'),st('see id:mb-no'),time.sleep(.6),st('click id:mb-no'),time.sleep(1.5))
    no(); check('Not now is taken',answers(A)==['rejected','pending'],answers(A)); st('away'); tab('armut'); time.sleep(1); no(); check('the other project answers its own',(answers(A),answers(B))==(['rejected','pending'],['rejected','pending']),(answers(A),answers(B)))
    f=B+'/.dispatch/memory-candidates.json'; st('away'); st('move 1398 784'); time.sleep(.6); put(f,open(f,encoding='utf8').read().replace('"pending"','"saved"'))
    if a.bounds('id:mb-no'): a.cmd('click id:mb-no')
    st('away'); st('gone id:mb-no'); time.sleep(.5); st('move 1398 784'); time.sleep(.8); check('one that was answered elsewhere does not get stuck',a.bounds('id:mb-no') is None)
def question():
    say('ask permission'); st('key enter'); st('see label:"Answer in terminal"'); st('away'); time.sleep(1.5); b=a.bounds('label:"Answer in terminal"'); area=lambda:pic(184,b[1]-120,700,b[3]+125); p=area(); worst=0
    for _ in range(16): time.sleep(.25); worst=max(worst,far(p,area()))
    check('it stands still while a clock runs above it',worst==0,worst); check('the command has colours',blue(p)>60,blue(p)); st('click label:"Yes"'); st('gone label:"Answer in terminal"')
def video():
    say('goster'); st('key enter'); st('see label:"Play Klip"'); time.sleep(2); b=a.bounds('label:"Play Klip"'); n=sum(1 for r,g,b_ in colours(pic(*b)) if r>180 and g<90) if b else 0; check('it shows a picture of the film',n>20000,n); st('click label:"Play Klip"'); st('see label:"Open with default app"')
def tools():
    for _ in range(60):
        if git('-C',T+'/warden','rev-parse','HEAD')==newest and 'note' in open(H+'/.dispatch/custom-tools.json',encoding='utf8').read() and not os.path.exists(T+'/warden/.git/dispatch-unfinished'): break
        time.sleep(.5)
    time.sleep(1); w=json.load(open(H+'/.dispatch/custom-tools.json',encoding='utf8'))[0]
    check('a tool from the Market gets its newest version at the start',git('-C',T+'/warden','rev-parse','HEAD')==newest); check('and keeps its name and stays off',(w['name'],w['autostart'],w['page'])==('My Warden',False,'http://127.0.0.1:3250'),w)
    check('one without news starts as always',os.path.exists(T+'/plain/ran.txt')); st('click label:"Extensions"'); st('click label:"Market"'); st('see id:tool-updates'); time.sleep(2); st('shot tools-market'); st('click id:tool-updates'); time.sleep(1)
    check('the switch turns it off',json.load(open(H+'/.dispatch/ui.json',encoding='utf8')).get('toolUpdates') is False)
try:
    st('see '+BOX); time.sleep(2.5); st('shot rep-'+name); globals()[name.replace('-','_')]()
    st('shot rep-'+name)
finally: a.close()
sys.exit(1 if a.bad else 0)
