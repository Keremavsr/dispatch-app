"""How much the browser parts of the test app hold, once a second: python tools/webmem.py <seconds>"""
import psutil, sys, time
for i in range(int(sys.argv[1])):
    n=m=0; c=0.
    for p in psutil.process_iter(['name']):
        if p.info['name']!='msedgewebview2.exe': continue
        try:
            a=' '.join(p.cmdline())
            if 'preview-home' in a and '--type=renderer' in a or 'preview-home' in a and 'gpu-process' in a: n+=1; m+=p.memory_info().private/1e6; c+=sum(p.cpu_times()[:2])
        except Exception: pass
    print(i,'renderer+gpu',n,f'{m:.0f} MB cpu {c:.1f}s',flush=True); time.sleep(1)
