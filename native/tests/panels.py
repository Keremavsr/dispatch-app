"""The small windows over other apps: the dictation pill, the tray menu and Bellyflop's strip. python tests/panels.py
Off screen, with a recorded voice and a made-up voice engine: nothing is heard and nothing is pressed for real."""
import sys,os,time,json,shutil,ctypes,math,struct,wave
from ctypes import wintypes as wt
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); sys.path.insert(0,os.path.join(root,'tools')); H=os.path.join(root,'.preview-home','panels'); shutil.rmtree(H,ignore_errors=True); os.makedirs(H+'/tmp'); snd=os.path.join(H,'ses.wav')
w=wave.open(snd,'w'); w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000); w.writeframes(b''.join(struct.pack('<h',int((9000*math.sin(i*.09)*abs(math.sin(i*.0006)) if 8000<i<40000 else 0)+20*math.sin(i*1.7))) for i in range(48000))); w.close()
os.environ.update(DISPATCH_NATIVE_HOME=H,TEMP=H+'\\tmp',TMP=H+'\\tmp',DISPATCH_TEST_HOOK='1',DISPATCH_NATIVE_MIC_FILE=snd)
import drive
u=ctypes.windll.user32; bad=0
def windows(pid,big):
    out=[]
    @ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
    def each(h,_):
        p=wt.DWORD(); u.GetWindowThreadProcessId(h,ctypes.byref(p)); r=wt.RECT(); u.GetWindowRect(h,ctypes.byref(r))
        if p.value==pid and u.IsWindowVisible(h) and h!=big and r.right-r.left>50: out.append((h,r.right-r.left,r.bottom-r.top))
        return True
    u.EnumWindows(each,0); return out
def play(*a): open(H+'/hook.txt','a',encoding='utf8').write(json.dumps(a)+'\n')
def heard(): return [json.loads(l) for l in open(H+'/heard.txt',encoding='utf8').read().splitlines()]
def check(name,ok,more=''):
    global bad; print('ok  ' if ok else 'FAIL',name,more,flush=True); bad|=not ok
def until(f,t=12):
    e=time.time()+t
    while time.time()<e:
        v=f()
        if v: return v
        time.sleep(.1)
    return f()
a=drive.App(); big=a.hwnd(); small=lambda:windows(a.p.pid,big)
def shot(n):
    l=small()
    if l: drive.grab(l[0][0]).save(os.path.join(root,'shots',n+'.png'))
try:
    until(lambda:os.path.exists(H+'/hook.txt'),30); time.sleep(6)
    play('voice-key'); l=until(small); check('the pill opens',bool(l),l); st=u.GetWindowLongW(l[0][0],-20) if l else 0; check('it never takes the keyboard',bool(st&0x08000000)); check('it stays on top',bool(st&8)); time.sleep(1.6); shot('p-hear')
    live=until(lambda:[x for x in heard() if x[0]=='overlay:live']); check('words arrive while speaking',bool(live),live[:1])
    end=until(lambda:[x for x in heard() if x[0]=='overlay:done'],15); check('quiet ends it and the text is handed over',bool(end) and 'Merhaba' in end[0][1],end); check('the pill goes',bool(until(lambda:not small(),5)))
    play('tell',{'op':'panel','name':'tray-menu.html','channel':'tray:state','value':{'folder':'Dispatch, site','running':2,'attention':1,'recent':[{'name':'oyun','path':'D:\\oyun'},{'name':'Geliştirme','path':'D:\\g'}]}}); check('the tray menu opens',bool(until(small))); time.sleep(.8); shot('p-tray')
    play('tell',{'op':'panel','name':'tray-menu.html','channel':'hide','value':None}); check('it closes',bool(until(lambda:not small(),5)))
    P=lambda c,v=None:play('tell',{'op':'panel','name':'bellyflop-live','channel':c,'value':v})
    P('show'); check('the strip opens',bool(until(small))); time.sleep(.5); P('bellyflop-live',{'listen':True,'mic':'always','key':'0xA3','speak':False}); time.sleep(1.5); shot('p-strip1')
    s=until(lambda:[x for x in heard() if x[0]=='bellyflop-live:said'],15); check('a sentence goes out after a short quiet',bool(s),s); P('bellyflop-live',{'job':'Not defterini aç ve bugünün tarihini yaz'}); time.sleep(.7); shot('p-strip2')
    P('bellyflop-live',{'done':'Not defteri açıldı ve tarih yazıldı.'}); time.sleep(.7); shot('p-strip3'); P('hide'); check('the strip goes',bool(until(lambda:not small(),5)))
finally: a.close()
print('All good' if not bad else 'Something is wrong'); sys.exit(bool(bad))
