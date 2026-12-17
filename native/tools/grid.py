# python tools/grid.py out.png scale a.png b.png ... : pictures two by two
import sys, os
from PIL import Image
d=os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),'shots'); out,k,names=sys.argv[1],float(sys.argv[2]),sys.argv[3:]
ims=[]
for n in names:
    m=Image.open(n if os.path.isabs(n) or '/' in n else os.path.join(d,n+'.png')).convert('RGB'); ims.append(m.crop((8,0,1448,900)) if m.size[0]==1456 else m)
w,h=ims[0].size; o=Image.new('RGB',(w*2+10,(h+10)*((len(ims)+1)//2)),'#444')
for i,m in enumerate(ims): o.paste(m,((i%2)*(w+10),(i//2)*(h+10)))
o.resize((int(o.width*k),int(o.height*k))).save(os.path.join(d,out))
