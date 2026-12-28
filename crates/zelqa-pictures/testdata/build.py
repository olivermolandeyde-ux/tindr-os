#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Makes the pictures here and what is in them. Run on the host with Pillow: build.py <folder>"""
from PIL import Image, ImageDraw
import sys, os, struct, random
out=sys.argv[1]
W,H=45,31
im=Image.new('RGBA',(W,H),(0,0,0,0)); d=ImageDraw.Draw(im)
for y in range(H):
    for x in range(W): im.putpixel((x,y),((x*5)%256,(y*8)%256,((x*y)//3)%256,255))
d.ellipse((8,4,30,26),fill=(220,30,60,255)); d.rectangle((25,12,44,20),fill=(20,120,240,128)); d.rectangle((0,24,9,30),fill=(0,0,0,0))
rgb=im.convert('RGB'); pal=rgb.quantize(200); few=rgb.quantize(9); two=rgb.convert('1')
want={}
def save(name,i,ref=None,**k):
    p=os.path.join(out,name); i.save(p,**k)
    back=(ref or Image.open(p)).convert('RGBA'); want[name]=back
save('farger.gif',pal); save('vevd.gif',pal,interlace=1); 
g=pal.copy(); save('gjennom.gif',g,transparency=pal.getpixel((40,2)))
save('a24.bmp',rgb); save('a8.bmp',pal); save('a4.bmp',few); save('a1.bmp',two); save('a32.bmp',im)
for c in ('raw','tiff_lzw','tiff_adobe_deflate','packbits'):
    save(c.replace('tiff_','').replace('adobe_','')+'.tif',rgb,compression=c)
save('gjennom.tif',im,compression='tiff_lzw'); save('liste.tif',pal,compression='tiff_lzw'); save('to.tif',two); save('gra.tif',rgb.convert('L'),compression='packbits')
save('trykk.tif',rgb.convert('CMYK'))
save('tapsfri.webp',im,lossless=True,exact=True,quality=100,method=6); save('tapsfri0.webp',rgb,lossless=True,method=0,quality=0); save('liste.webp',few.convert('RGB'),lossless=True); save('to.webp',two.convert('RGB'),lossless=True)
big=Image.new('RGB',(200,150)); random.seed(4)
for y in range(150):
    for x in range(200): big.putpixel((x,y),((x+y*2)%256,(x*3^y)%256,(x*x//40+random.randrange(3))%256))
save('stor.webp',big,lossless=True,method=6,quality=100)
# Those that leave something out are compared pixel for pixel, so the answers are pictures.
def lossy(name,i,**k):
    p=os.path.join(out,name); i.save(p,**k)
    with open(p[:-5]+'.px','wb') as f: f.write(bytes(v for q in Image.open(p).convert('RGBA').getdata() for v in q))
photo=big.copy(); d=ImageDraw.Draw(photo); d.ellipse((30,20,150,120),fill=(240,200,40)); d.text((60,60),'ZELQA',fill=(0,0,0))
lossy('tap.webp',photo,quality=75); lossy('tap-lite.webp',photo.crop((0,0,77,51)),quality=5,method=6); lossy('tap-fin.webp',photo,quality=98,method=4); lossy('tap-gjennom.webp',im,quality=60)
f2=rgb.transpose(Image.FLIP_LEFT_RIGHT); p=os.path.join(out,'levende.webp'); rgb.save(p,save_all=True,append_images=[f2],lossless=True,duration=100); want['levende.webp']=rgb.convert('RGBA')
p=os.path.join(out,'levende.gif'); pal.save(p,save_all=True,append_images=[f2.quantize(50)],duration=100); want['levende.gif']=pal.convert('RGBA')
# w h then a sum of all pixels, multiplied by how opaque they are
with open(os.path.join(out,'fasit.txt'),'w') as f:
    for n,i in want.items():
        s=0xcbf29ce484222325
        for r,g,b,a in i.getdata():
            m=lambda v:(v*a+127)//255
            for v in (a,m(r),m(g),m(b)): s=((s^v)*0x100000001b3)&0xffffffffffffffff
        f.write(f'{n} {i.width} {i.height} {s:016x}\n')
