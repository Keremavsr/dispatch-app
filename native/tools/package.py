"""Starts the packaged app (release-native/win-unpacked) on a copy of the settings, takes a picture and closes it the way Windows does.
python tools/package.py [seconds]"""
import subprocess, sys, os, time, ctypes
sys.argv=[sys.argv[0]]+sys.argv[1:]; here=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,here)
import drive
root=os.path.dirname(here); H=os.path.join(root,'.preview-home','paket'); os.makedirs(os.path.join(H,'tmp'),exist_ok=True); os.makedirs(os.path.join(H,'data'),exist_ok=True); exe=os.path.join(root,'..','desktop','release-native','win-unpacked','Dispatch.exe')
env={**os.environ,'USERPROFILE':H,'DISPATCH_CORE_DATA':os.path.join(H,'data'),'TEMP':os.path.join(H,'tmp'),'TMP':os.path.join(H,'tmp')}
for k in ('DISPATCH_NATIVE_HOME','DISPATCH_HOME','DISPATCH_AGENT','ELECTRON_RUN_AS_NODE'): env.pop(k,None)
env.update(DISPATCH_NATIVE_QUIET='1',AGY_CLI_DISABLE_AUTO_UPDATE='true'); p=subprocess.Popen([os.path.abspath(exe),*sys.argv[2:]],env=env); time.sleep(float((sys.argv+['8'])[1]))
w=None
for _ in range(60):
    w=drive.window_of(p.pid)
    if w: break
    time.sleep(.1)
def cores(): return subprocess.run(['tasklist','/FI','IMAGENAME eq DispatchCore.exe'],capture_output=True,text=True).stdout.count('DispatchCore')
drive.grab(w).save(os.path.join(root,'shots','paket.png')); u=ctypes.windll.user32; u.GetClassLongPtrW.restype=ctypes.c_void_p; print('icon', bool(u.GetClassLongPtrW(ctypes.c_void_p(w),-14) or u.SendMessageW(ctypes.c_void_p(w),0x7f,1,0))); print('window',bool(w),'cores',cores()); p.terminate(); time.sleep(9); print('after the window died: cores',cores())
