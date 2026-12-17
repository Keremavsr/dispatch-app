import sys,time,json,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import drive, sweep
a=drive.App()
try:
    time.sleep(6); a.cmd('click id:home'); time.sleep(1.2); a.step('shot h0'); r=sweep.everything(a); print(json.dumps(list(r.items())[:2])[:400])
    for lab in ['Team','Boss template','Provider','Model']:
        m=[b for n,b in r.values() if n==lab]
        if not m: print('no',lab); continue
        a.step('hold id:start id:open-folder id:usage-switch'); a.step('burst drop-'+lab.split()[0]+' 10'); b=m[0]
        a.step(f"click {b[0]+20} {b[1]+10}"); time.sleep(.3); a.step('shot d-'+lab.split()[0]); a.step('burst close-'+lab.split()[0]+' 8'); a.step('key escape')
    a.step('frames')
finally: a.close()
