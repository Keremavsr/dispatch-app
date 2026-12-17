"""Presses every safe button page by page and reports the ones after which something large flashed (came, went, or played again).
python tools/press.py [page ...]   Never presses what installs, starts, deletes, signs in or leaves the app."""
import sys, time, os, re
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import drive, sweep
from PIL import ImageChops
NO=re.compile(r'install|blender|comfy|start|launch|run\b|connect|delete|remove|botfather|minimi|maximi|^close|refresh|sign|log|update|choose|folder|project|visit|download|stop|restart|resume|reset|new chat|clear|dismiss|save|open in|browse…|turn o|enable|disable|import|export|copy|speak|attach|reload|track my|add to|test|free gpu|check',re.I)
if __name__=='__main__':
    a=drive.App(); n=bad=0
    try:
        time.sleep(6); h=a.hwnd()
        for p in sys.argv[1:] or list(sweep.PAGES):
            a.cmd('click id:'+p); time.sleep(1.5); base=sweep.everything(a); rail={'app'}; todo=[(k,v) for k,v in base.items() if not NO.search(v[0]) and v[0] not in sweep.PAGES.values()]; print(f'== {p}: {len(todo)} of {len(base)}',flush=True)
            for k,(name,_) in todo:
                now=sweep.everything(a)
                if k not in now: a.cmd('key escape'); a.cmd('click id:'+('chat' if p!='chat' else 'home')); time.sleep(.3); a.cmd('click id:'+p); time.sleep(1.); now=sweep.everything(a)
                if k not in now: continue
                x,y,w,hh=now[k][1]
                if w<1: continue
                a.cmd(f'move {x+w/2} {y+hh/2}'); time.sleep(.3); first=drive.grab(h); r=a.cmd(f'click {x+w/2} {y+hh/2}'); shots=[]; t=time.time()
                if not r.get('ok'): continue
                while time.time()-t<.7: shots.append(drive.grab(h))
                n+=1; last=shots[-1]; area=lambda z:sum(1 for _ in ()) ; worst=(0,None,0); steady=drive.box(first,last)
                for i,im in enumerate(shots[:-1]):
                    z=ImageChops.darker(ImageChops.difference(im,first),ImageChops.difference(im,last)).convert('L').point(lambda v:255 if v>60 else 0); c=z.histogram()[255]
                    if c>worst[0]: worst=(c,z.getbbox(),i)
                if worst[0]>9000: bad+=1; f=os.path.join(drive.out,f'press-{p}-{n}.png'); shots[worst[2]].save(f); print(f'  {name!r}: {worst[0]} px flashed in {worst[1]} at picture {worst[2]}; lasting change {steady}  {os.path.basename(f)}',flush=True)
                a.cmd('key escape'); time.sleep(.15)
        print(f'{n} pressed, {bad} to look at'); a.step('frames')
    finally: a.close()
