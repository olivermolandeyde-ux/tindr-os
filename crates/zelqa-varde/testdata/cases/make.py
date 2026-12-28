# SPDX-License-Identifier: Apache-2.0
# Random tables, grids, floats and lines, to compare with another browser. See README.md.
import random,sys
kind=sys.argv[1];seed=int(sys.argv[2]);N=int(sys.argv[3]);R=random.Random(seed);r=R.choice
def px(*a): return f"{r(a)}px"
def maybe(p,s): return s if R.random()<p else ""
def ib(): return f"<b style='width:{r([10,20,35,60,90])}px;height:{r([5,12,20,33])}px;{maybe(.2,'vertical-align:'+r(['top','middle','bottom','super','sub','text-top','text-bottom','5px','-20%']))};{maybe(.15,'margin:'+r(['3px','0 -5px','4px 0 0 7px']))}'></b>"
def inl(n=3): return r([""," "]).join(ib() for _ in range(R.randint(0,n)))
def bord(): return f"border:{r([1,2,3,5,6])}px {r(['solid']*4+['hidden','none','double','dashed'])} {r(['red','blue'])};"
def table():
    st=maybe(.4,"border-collapse:collapse;")+maybe(.4,bord())+maybe(.4,f"width:{r(['100%','300px','50px','60%'])};")+maybe(.15,"table-layout:fixed;")+maybe(.2,f"height:{r([50,150])}px;")+maybe(.2,f"border-spacing:{r(['0','5px 9px','3px'])};")+maybe(.1,"padding:6px;")+maybe(.1,"margin:0 auto;")
    o=f"<table style='{st}'>"+maybe(.15,f"<caption style='{maybe(.5,'caption-side:bottom')}'>{inl()}</caption>")
    if R.random()<.2:o+="<colgroup>"+"".join(f"<col style='{maybe(.6,'width:'+r(['30px','20%','100px']))}'>" for _ in range(R.randint(1,3)))+"</colgroup>"
    for _ in range(R.randint(1,2)):
        o+=f"<{(g:=r(['tbody','tbody','thead','tfoot']))}>"
        for _ in range(R.randint(1,3)):
            o+=f"<tr style='{maybe(.2,'height:'+r(['20px','50px']))};{maybe(.1,bord())}'>"
            for _ in range(R.randint(1,4)):
                o+=f"<td {maybe(.15,'colspan='+str(r([2,3])))} {maybe(.15,'rowspan='+str(r([2,3,0])))} style='{maybe(.3,'width:'+r(['30px','25%','80px','50%']))};{maybe(.2,'height:'+r(['30px','50%','10px']))};{maybe(.3,'vertical-align:'+r(['top','bottom','baseline','middle']))};{maybe(.3,bord())}{maybe(.3,'padding:'+r(['0','8px','2px 10px']))}'>{r([inl(),'<div>'+inl()+'</div>'])}</td>"
            o+="</tr>"
        o+=f"</{g}>"
    return o+"</table>"
def grid():
    tr=lambda:r(['auto','1fr','2fr','50px','20%','minmax(30px,1fr)','minmax(auto,80px)','min-content','max-content','fit-content(60px)','minmax(0,1fr)'])
    cols=r([' '.join(tr() for _ in range(R.randint(1,4))),'repeat(auto-fill,minmax(70px,1fr))','repeat(auto-fit,minmax(90px,1fr))','repeat(3,1fr)','none'])
    st=f"display:grid;grid-template-columns:{cols};"+maybe(.3,f"grid-template-rows:{' '.join(tr() for _ in range(R.randint(1,3)))};")+maybe(.5,f"gap:{r(['5px','10px 3px'])};")+maybe(.2,f"height:{r([100,200])}px;")+maybe(.2,f"grid-auto-flow:{r(['dense','column'])};")+maybe(.2,f"justify-content:{r(['center','space-between','end'])};")+maybe(.2,f"align-items:{r(['center','end','start'])};")+maybe(.2,f"align-content:{r(['center','space-around','end'])};")+maybe(.2,f"justify-items:{r(['center','end','start'])};")+maybe(.2,"grid-auto-rows:40px;")
    o=f"<div style='{st}'>"
    for _ in range(R.randint(1,6)):
        o+=f"<div style='{maybe(.2,'grid-column:'+r(['span 2','1/3','2','1/-1','-1','2/span 2','span 3']))};{maybe(.2,'grid-row:'+r(['span 2','1/3','2','3']))};{maybe(.1,'margin:'+r(['4px','auto','0 auto']))};{maybe(.15,'width:'+r(['30px','50%']))};{maybe(.1,'min-width:0')};{maybe(.1,'padding:5px')};{maybe(.1,'order:'+r(['1','-1']))}'>{r([inl(),'<div>'+inl()+'</div>'])}</div>"
    return o+"</div>"
def flow(d=0):
    o=""
    for _ in range(R.randint(1,4)):
        k=R.random()
        st=maybe(.5,'margin:'+r(['10px','5px 0','-6px 0 8px','20px 0 -10px','0 auto','15px 7px 3px']))+";"+maybe(.15,'padding:'+r(['5px','0 0 1px','3px 0']))+";"+maybe(.1,"border:1px solid;")+maybe(.2,'width:'+r(['50%','120px','200px']))+";"+maybe(.12,'height:'+r(['20px','0','50px']))+";"+maybe(.06,'min-height:30px;')+maybe(.12,'clear:'+r(['both','left','right']))+";"+maybe(.08,'overflow:hidden;')+maybe(.04,'display:flow-root;')
        if k<.2:o+=f"<div style='float:{r(['left','right'])};width:{r([40,90,150,250])}px;height:{r([15,30,70])}px;{maybe(.3,'margin:'+r(['5px','10px 0','-5px 3px']))};{maybe(.1,'clear:both')}'></div>"
        elif k<.35:o+=inl(5)
        elif k<.45:o+=f"<div style='{st}'></div>"
        elif d<4:o+=f"<div style='{st}'>{flow(d+1)}</div>"
    return o
def lines():
    def sp(d):
        o=""
        for _ in range(R.randint(1,4)):
            k=R.random()
            if k<.5 or d>2:o+=r([""," "])+ib()+r([""," "])
            elif k<.6:o+=r(["<br>","<wbr>"])
            else:o+=f"<span style='{maybe(.3,'padding:'+r(['0 5px','4px']))};{maybe(.2,'border:2px solid')};{maybe(.2,'margin:'+r(['0 6px','0 0 0 -4px']))};{maybe(.15,'white-space:nowrap')};{maybe(.2,'vertical-align:'+r(['top','middle','super','6px','bottom']))};{maybe(.15,'font-size:'+r(['10px','30px']))};{maybe(.15,'line-height:'+r(['1','30px','2']))};{maybe(.1,'position:relative;top:3px')}'>{sp(d+1)}</span>"
        return o
    return f"<div style='{maybe(.4,'width:'+r(['100px','180px','60px']))};{maybe(.4,'text-align:'+r(['center','right','justify']))};{maybe(.1,'text-indent:20px')};{maybe(.1,'direction:rtl')};{maybe(.1,'white-space:nowrap')}'>{sp(0)}</div>"
f=dict(table=table,grid=grid,flow=flow,lines=lines)[kind]
HEAD="<!doctype html><meta charset=utf-8><style>@font-face{font-family:TT;src:url(/T.otf)}body{margin:0;font:16px/20px TT}b{display:inline-block;background:#ccc}.c{width:400px;display:flow-root;position:relative;margin-bottom:20px}</style><body>"
TAIL="<script>addEventListener('load',()=>setTimeout(()=>{for(const c of document.querySelectorAll('.c')){const o=c.getBoundingClientRect();const a=[...c.querySelectorAll('*')].filter(e=>!/^(COL|COLGROUP|BR|WBR|SPAN)$/.test(e.tagName)).map(e=>{const q=e.getBoundingClientRect();return e.tagName+':'+[q.x-o.x,q.y-o.y,q.width,q.height].map(v=>Math.round(v*10)/10).join(',')});console.log(c.id+' '+o.height+' '+a.join(' '))}console.log('OVER')},300))</script>"
if __name__=="__main__":
    print(HEAD)
    for n in range(N):print(f"<div class=c id=c{n}>{f()}</div>")
    print(TAIL)
