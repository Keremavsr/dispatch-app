"""python tools/window.py <home> <zoom percent> <out.png>   opens the real window off screen (the driver fixes the scale, this does not) and takes its picture"""
import os,sys,subprocess,time,json,ctypes
from ctypes import wintypes as w
from PIL import Image
home,zoom,out=os.path.abspath(sys.argv[1]),int(sys.argv[2]),sys.argv[3]; u=ctypes.windll.user32; g=ctypes.windll.gdi32; u.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
p=os.path.join(home,'.dispatch','ui.json'); d=json.load(open(p,encoding='utf8')); d['zoom']=zoom/100; json.dump(d,open(p,'w',encoding='utf8'))
exe=os.environ.get('DISPATCH_EXE') or os.path.expanduser('~/.cache/dispatch-native-target/debug/dispatch-native.exe')
a=subprocess.Popen([exe],env={**os.environ,'DISPATCH_NATIVE_HOME':home,'DISPATCH_NATIVE_QUIET':'1'}); time.sleep(float(os.environ.get('WAIT','11')))
try:
    found=[]
    @ctypes.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
    def each(h,_):
        i=w.DWORD(); u.GetWindowThreadProcessId(h,ctypes.byref(i)); r=w.RECT(); u.GetWindowRect(h,ctypes.byref(r))
        if i.value==a.pid and u.IsWindowVisible(h) and r.right-r.left>400: found.append((h,r.left,r.top,r.right-r.left,r.bottom-r.top))
        return True
    u.EnumWindows(each,0); print(found); h,_,_,W,H=found[0]; u.GetDC.restype=w.HDC; g.CreateCompatibleDC.restype=w.HDC; g.CreateCompatibleBitmap.restype=w.HBITMAP
    dc=u.GetDC(0); m=g.CreateCompatibleDC(w.HDC(dc)); b=g.CreateCompatibleBitmap(w.HDC(dc),W,H); g.SelectObject(w.HDC(m),w.HBITMAP(b)); u.PrintWindow(w.HWND(h),w.HDC(m),2)
    class B(ctypes.Structure): _fields_=[('s',w.DWORD),('w',w.LONG),('h',w.LONG),('p',w.WORD),('c',w.WORD),('k',w.DWORD),('i',w.DWORD),('x',w.LONG),('y',w.LONG),('u',w.DWORD),('v',w.DWORD)]
    bi=B(40,W,-H,1,32,0,0,0,0,0,0); buf=ctypes.create_string_buffer(W*H*4); g.GetDIBits(w.HDC(m),w.HBITMAP(b),0,H,buf,ctypes.byref(bi),0); Image.frombuffer('RGB',(W,H),buf,'raw','BGRX',0,1).save(out); print(out,W,H,'dpi',u.GetDpiForWindow(w.HWND(h)))
finally: a.terminate()
