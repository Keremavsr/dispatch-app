"""Puts the pointer on everything that can be pressed, page by page, and reports what moved, resized, vanished or flashed.
python tools/sweep.py [page ...]      pages: home chat overview providers extensions agents servers brain settings"""
import sys, time, json, os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import drive
from PIL import ImageChops
PAGES={'home':'Home','chat':'Chat','overview':'Overview','providers':'Providers','extensions':'Extensions','agents':'Agents','servers':'Servers','brain':'Brain','settings':'Settings'}
def everything(a):
    r=a.cmd('find role:button'); m=r.get('matches') or r.get('elements') or []; d={}
    for e in m: d['/'.join(map(str,e.get('path',[])))]=(str(e.get('label') or e.get('name')),tuple(round(e['bounds'][k],1) for k in ('x','y','width','height')))
    return d
if __name__=='__main__':
    a=drive.App()
    try:
        time.sleep(6); h=a.hwnd(); total=bad=0
        for p in sys.argv[1:] or list(PAGES):
            r=a.cmd('click id:'+p); time.sleep(1.6); a.cmd('move 2 2'); time.sleep(.5); base=everything(a); still=drive.grab(h); time.sleep(.4); alive=drive.box(still,drive.grab(h)); print(f'== {p}: {len(base)} things',r.get('error') or '','moves by itself at '+str(alive) if alive else '',flush=True)
            if p==(sys.argv[1:] or ['home'])[0] and not base: print(json.dumps(a.cmd('find role:button'))[:600])
            w=still.size[0]
            for k,(name,(x,y,ww,hh)) in base.items():
                if ww<1 or hh<1: continue
                a.cmd('move 2 2'); time.sleep(.22); before=drive.grab(h); r=a.cmd(f'move {x+ww/2} {y+hh/2}'); shots=[]; t=time.time()
                while time.time()-t<.36: shots.append(drive.grab(h))
                total+=1; now=everything(a); moved=[(now[j][0],b,now[j][1]) for j,(n,b) in base.items() if j in now and j!=k and max(abs(b[i]-now[j][1][i]) for i in range(4))>.6 and not (-3.1<now[j][1][1]-b[1]<0 and abs(now[j][1][3]-b[3])<.6 and abs(now[j][1][0]-b[0])<.6)]; gone=[n for j,(n,_) in base.items() if j not in now]
                flash=0
                for im in shots[:-1]:
                    z=ImageChops.darker(ImageChops.difference(im,before),ImageChops.difference(im,shots[-1])).convert('L').point(lambda v:255 if v>70 else 0); flash=max(flash,z.histogram()[255])
                if moved or gone or flash>3000: bad+=1; print(f'  {name!r}: '+(f'moved {moved[:3]} ({len(moved)}) ' if moved else '')+(f'gone {gone[:3]} ' if gone else '')+(f'flash {flash}px' if flash>3000 else ''),flush=True)
        print(f'{total} hovered, {bad} with something to look at'); a.step('frames')
    finally: a.close()
