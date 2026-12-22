"""Runs the test build off screen and plays a list of steps, one per line:
  shot name                 a still picture in shots/
  wait 1.5                  seconds
  click id:x | label:Name   move id:x (hover)   type text   key enter   scroll id:x 0 -300
  bounds id:x               where something is and how big
  reach id:x                scrolls the page until it is in the middle of the window, wherever the page has it now
  away                      the pointer leaves everything
  burst name 14             14 pictures in a row right after the next step, with what moved and what flashed
  hold id:a id:b            these must not move or resize until "free" (a jump is printed as SHIFT)
  see id:x | gone id:x      a check: it must appear within 12 s, or be gone within 5 s
  frames                    how long the frames since the last "frames" took
"""
import subprocess, sys, os, time, threading, queue, json, ctypes
from ctypes import wintypes as wt
from PIL import Image, ImageChops
root=os.path.dirname(os.path.dirname(os.path.abspath(__file__))); exe=os.environ.get('DISPATCH_EXE') or os.path.expanduser('~/.cache/dispatch-native-target/debug/dispatch-native.exe')
out=os.environ.get('DISPATCH_SHOTS') or os.path.join(root,'shots'); os.makedirs(out,exist_ok=True)
u,gdi=ctypes.windll.user32,ctypes.windll.gdi32; u.SetProcessDPIAware()
u.SetWindowPos.argtypes=[wt.HWND,wt.HWND]+[ctypes.c_int]*4+[wt.UINT]; u.GetForegroundWindow.restype=wt.HWND
for f in (u.GetWindowDC,gdi.CreateCompatibleDC,gdi.CreateCompatibleBitmap,gdi.SelectObject): f.restype=ctypes.c_void_p
gdi.CreateCompatibleDC.argtypes=[ctypes.c_void_p]; gdi.CreateCompatibleBitmap.argtypes=[ctypes.c_void_p,ctypes.c_int,ctypes.c_int]; gdi.SelectObject.argtypes=[ctypes.c_void_p,ctypes.c_void_p]; gdi.DeleteObject.argtypes=[ctypes.c_void_p]; gdi.DeleteDC.argtypes=[ctypes.c_void_p]; u.ReleaseDC.argtypes=[wt.HWND,ctypes.c_void_p]; u.PrintWindow.argtypes=[wt.HWND,ctypes.c_void_p,wt.UINT]; gdi.GetDIBits.argtypes=[ctypes.c_void_p,ctypes.c_void_p,wt.UINT,wt.UINT,ctypes.c_void_p,ctypes.c_void_p,wt.UINT]
class BIH(ctypes.Structure): _fields_=[('a',wt.DWORD),('w',wt.LONG),('h',wt.LONG),('p',wt.WORD),('b',wt.WORD),('c',wt.DWORD),('s',wt.DWORD),('x',wt.LONG),('y',wt.LONG),('u',wt.DWORD),('i',wt.DWORD)]
def window_of(pid):
    found=[]
    @ctypes.WINFUNCTYPE(wt.BOOL,wt.HWND,wt.LPARAM)
    def each(h,_):
        p=wt.DWORD(); u.GetWindowThreadProcessId(h,ctypes.byref(p)); r=wt.RECT(); u.GetWindowRect(h,ctypes.byref(r))
        if p.value==pid and u.IsWindowVisible(h) and (r.right-r.left>400 or u.IsIconic(h)): found.append(h)
        return True
    u.EnumWindows(each,0); return found[0] if found else None
def grab(h):
    r=wt.RECT(); u.GetWindowRect(h,ctypes.byref(r)); w,t=r.right-r.left,r.bottom-r.top
    dc=u.GetWindowDC(h); m=gdi.CreateCompatibleDC(dc); b=gdi.CreateCompatibleBitmap(dc,w,t); old=gdi.SelectObject(m,b); u.PrintWindow(h,m,2)
    i=BIH(ctypes.sizeof(BIH),w,-t,1,32,0,0,0,0,0,0); buf=ctypes.create_string_buffer(w*t*4); gdi.GetDIBits(m,b,0,t,buf,ctypes.byref(i),0)
    gdi.SelectObject(m,old); gdi.DeleteObject(b); gdi.DeleteDC(m); u.ReleaseDC(h,dc); im=Image.frombuffer('RGB',(w,t),buf.raw,'raw','BGRX',0,1)
    # Only the part the app draws in, so a place in the picture is the place to press.
    p=wt.POINT(0,0); u.ClientToScreen(h,ctypes.byref(p)); c=wt.RECT(); u.GetClientRect(h,ctypes.byref(c)); x,y=p.x-r.left,p.y-r.top; return im.crop((x,y,x+c.right,y+c.bottom))
def box(a,b,tol=10):
    d=ImageChops.difference(a,b).convert('L').point(lambda v:255 if v>tol else 0); return d.getbbox()
class App:
    def __init__(s):
        s.bad=0; s.frames=os.path.join(out,f'frames-{os.getpid()}.txt'); env={**os.environ,'GPUI_KIT_DRIVER':'stdin','DISPATCH_NATIVE_QUIET':'1','AGY_CLI_DISABLE_AUTO_UPDATE':'true','GPUI_KIT_DRIVER_SIZE':os.environ.get('SIZE','1440x900'),'DISPATCH_NATIVE_FRAMES':s.frames}
        s.err=os.path.join(out,f'stderr-{os.getpid()}.txt'); s.p=subprocess.Popen([exe],creationflags=subprocess.CREATE_NO_WINDOW,cwd=root,env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=open(s.err,'w'),text=True,encoding='utf8',bufsize=1); s.q=queue.Queue(); s.held={}; s.next=None; s.seen=0
        threading.Thread(target=lambda:[s.q.put(l) for l in s.p.stdout],daemon=True).start()
        threading.Thread(target=s.aside,daemon=True).start()
    def aside(s):
        """The window lies beside the screen. Pressed in the taskbar it comes in to be looked at; minimised, it goes back aside,
        because a minimised window draws nothing and the test would fail."""
        h=s.hwnd(); seen=False
        while h and s.p.poll() is None:
            if u.IsIconic(h): u.ShowWindow(h,4); u.SetWindowPos(h,wt.HWND(1),-6000,100,0,0,0x11); seen=False
            elif not seen and u.GetForegroundWindow()==h: seen=True; u.SetWindowPos(h,None,(u.GetSystemMetrics(0)-1456)//2,(u.GetSystemMetrics(1)-908)//2,0,0,0x5)
            time.sleep(.1)
    def cmd(s,line,t=15):
        s.p.stdin.write(line+'\n'); s.p.stdin.flush()
        try: return json.loads(s.q.get(timeout=t))
        except queue.Empty: return {'ok':False,'error':'no answer'}
        except ValueError: return {'ok':False}
    def hwnd(s):
        for _ in range(100):
            h=window_of(s.p.pid)
            if h: return h
            time.sleep(.05)
    def bounds(s,sel):
        r=s.cmd('find '+sel); m=r.get('matches') or r.get('elements') or []; b=(m[0] if m else r).get('bounds') if (m or 'bounds' in r) else None
        return b and tuple(round(b[k],1) for k in ('x','y','width','height'))
    def check(s,when):
        for k,b in s.held.items():
            n=s.bounds(k)
            if n!=b: print(f'  SHIFT {k} {b} -> {n} ({when})',flush=True); s.held[k]=n
    def step(s,l):
        if l.startswith('wait '): return time.sleep(float(l[5:]))
        if l.startswith('shot '): im=grab(s.hwnd()); im.save(os.path.join(out,l[5:]+'.png')); w=(s.bounds('id:Minimise') or (0,0,0,0)); s.k=u.GetDpiForWindow(s.hwnd())/96; return print(l,im.size,f'a place x,y is at {s.k:g} times x,y in this picture',flush=True)
        if l.startswith('bounds '): return print(l,s.bounds(l[7:]),flush=True)
        if l.startswith('reach '):
            for _ in range(60): # the page may still be opening on a busy computer
                if s.bounds(l[6:]): break
                time.sleep(.2)
            for _ in range(8):
                b=s.bounds(l[6:]); off=b and b[1]+b[3]/2-450
                if b is None or abs(off)<200: break
                s.cmd(f'scroll 700 600 0 {-off:.0f}'); time.sleep(.6)
                if s.bounds(l[6:])==b: break # the page ends here
            return print(l,s.bounds(l[6:]),flush=True)
        if l.startswith('hold '): s.held={k:s.bounds(k) for k in l[5:].split()}; return print(l,s.held,flush=True)
        if l=='free': s.held={}; return
        if l.startswith('burst '): _,n,c=l.split(); s.next=(n,int(c)); return
        if l=='frames':
            rows=[tuple(map(float,x.split()[:2])) for x in (open(s.frames).read().split('\n') if os.path.exists(s.frames) else []) if x][s.seen:]; s.seen+=len(rows)
            gaps=sorted(g for g,_ in rows if g<200); cost=sorted(c for _,c in rows); at=lambda v,p:v[min(len(v)-1,int(len(v)*p))] if v else 0
            return print(f'frames {len(rows)}: between frames middle {at(gaps,.5):.1f} worst tenth {at(gaps,.9):.1f} longest {at(gaps,1):.1f} ms; work per frame middle {at(cost,.5):.1f} longest {at(cost,1):.1f} ms',flush=True)
        if l.startswith(('see ','gone ')):
            want=l.startswith('see '); sel=l.split(' ',1)[1]; end=time.time()+(12 if want else 5)
            while time.time()<end and (s.bounds(sel) is not None)!=want: time.sleep(.15)
            ok=(s.bounds(sel) is not None)==want; s.bad+=not ok; return print('ok  ' if ok else 'FAIL',l,flush=True)
        if l=='away': l='move 2 2'
        shots=None
        if s.next:
            h=s.hwnd(); shots=[(0,grab(h))]; t0=time.time(); name,count=s.next; stop=[]
            def run():
                while len(shots)<=count: shots.append((time.time()-t0,grab(h)))
            th=threading.Thread(target=run); th.start()
        r=s.cmd(l); ok=r.get('ok'); s.bad+=not ok; print('>',l,'' if ok else 'FAILED '+str(r.get('error'))[:int(os.environ.get('LONG') or 220)],flush=True)
        if shots:
            th.join(); s.next=None; first,last=shots[0][1],shots[-1][1]; d=os.path.join(out,name); os.makedirs(d,exist_ok=True)
            for i,(t,im) in enumerate(shots): im.save(os.path.join(d,f'{i:02}.png'))
            print(f'  burst {name}: {count} pictures in {shots[-1][0]*1000:.0f} ms; all that changed {box(first,last)}; whole run {[f"{t*1000:.0f}ms {box(a,b)}" for (_,a),(t,b) in zip(shots,shots[1:]) if box(a,b)]}',flush=True)
            # A flash: somewhere in the middle looks unlike both the start and the end.
            for i,(t,im) in enumerate(shots[1:-1],1):
                z=ImageChops.darker(ImageChops.difference(im,first),ImageChops.difference(im,last)).convert('L').point(lambda v:255 if v>60 else 0); b=z.getbbox(); n=sum(z.histogram()[255:]) if b else 0
                if n>2500: print(f'  FLASH? picture {i} ({t*1000:.0f} ms) {n} pixels in {b}',flush=True)
        else: time.sleep(.3)
        if s.held: s.check(l)
    def close(s):
        try: mem=subprocess.run(['powershell.exe','-NoProfile','-c',f"(Get-Process -Id {s.p.pid}).PrivateMemorySize64/1MB"],creationflags=subprocess.CREATE_NO_WINDOW,capture_output=True,text=True).stdout.strip()[:6]
        except Exception: mem='?'
        dead=s.p.poll(); s.p.terminate(); time.sleep(1); e=open(s.err,errors='replace').read()[-900:]; print('private MB',mem,'' if dead is None else f'EXITED {dead}','\nstderr:',e)
        for f in (s.err,s.frames):
            try: os.remove(f)
            except OSError: pass
if __name__=='__main__':
    a=App()
    try:
        if len(sys.argv)>1 and 'e2e' in sys.argv[1]: a.step('see label:"Message boss…"'); time.sleep(2.5) # the loading screen is gone
        for l in [l.strip() for l in (open(sys.argv[1],encoding='utf-8-sig') if len(sys.argv)>1 else sys.stdin) if l.strip() and not l.startswith('#')]:
            if a.p.poll() is not None: a.bad+=1; break
            a.step(l)
    finally: a.close()
    sys.exit(1 if a.bad else 0)
