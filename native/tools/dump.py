"""Where a crash dump of Dispatch.exe stopped: python tools/dump.py file.dmp program.exe  (needs the program's .pdb next to it)"""
import sys,struct,ctypes as C
from ctypes import wintypes as W
d=open(sys.argv[1],'rb').read(); n,rva=struct.unpack_from('<II',d,8); st={}
for i in range(n): t,sz,r=struct.unpack_from('<III',d,rva+12*i); st[t]=(sz,r)
r=st[6][1]; tid=struct.unpack_from('<I',d,r)[0]; code=struct.unpack_from('<I',d,r+8)[0]; ctx=struct.unpack_from('<II',d,r+8+152); print('thread',tid,'code',hex(code))
rsp=struct.unpack_from('<Q',d,ctx[1]+0x98)[0]; rip=struct.unpack_from('<Q',d,ctx[1]+0xf8)[0]
mods=[]; r=st[4][1]; k=struct.unpack_from('<I',d,r)[0]
for i in range(k):
    b,s,_,_,nm=struct.unpack_from('<QIIII',d,r+4+108*i); L=struct.unpack_from('<I',d,nm)[0]; mods.append((b,s,d[nm+4:nm+4+L].decode('utf-16le')))
main=mods[0]; print(main[2])
r=st[3][1]; k=struct.unpack_from('<I',d,r)[0]; mem=None
for i in range(k):
    t=struct.unpack_from('<I',d,r+4+48*i)[0]; s0,sz,sr=struct.unpack_from('<QII',d,r+4+48*i+24)
    if t==tid: mem=(s0,d[sr:sr+sz])
h=C.windll.dbghelp; H=W.HANDLE(0x1234); h.SymSetOptions(0x2|0x10); h.SymInitializeW.argtypes=[W.HANDLE,W.LPCWSTR,W.BOOL]; import os; h.SymInitializeW(H,os.path.dirname(sys.argv[2]),False)
h.SymLoadModuleExW.restype=C.c_uint64; h.SymLoadModuleExW.argtypes=[W.HANDLE,W.HANDLE,W.LPCWSTR,W.LPCWSTR,C.c_uint64,W.DWORD,C.c_void_p,W.DWORD]
print('loaded',hex(h.SymLoadModuleExW(H,None,sys.argv[2],None,main[0],main[1],None,0)))
h.SymFromAddr.argtypes=[W.HANDLE,C.c_uint64,C.c_void_p,C.c_void_p]
def name(a):
    b=C.create_string_buffer(88+2000); struct.pack_into('<I',b,0,88); struct.pack_into('<I',b,80,1990); o=C.c_uint64()
    return b.raw[84:].split(b'\0')[0].decode('utf8','replace')+f'+{o.value:x}' if h.SymFromAddr(H,a,C.byref(o),b) else '?'
def where(a):
    for b,s,nm in mods:
        if b<=a<b+s: return nm.rsplit('\\',1)[-1],a-b
    return None
print('rip',where(rip),name(rip)); seen=0; off=rsp-mem[0]
for o in range(off,len(mem[1])-8,8):
    a=struct.unpack_from('<Q',mem[1],o)[0]; w=where(a)
    if w and w[0]=='Dispatch.exe':
        x=name(a)
        if x!='?' : print(hex(w[1]),x[:170]); seen+=1
    if seen>70: break
