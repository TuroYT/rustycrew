"""Capitals and digits cut with the measures of the icon: stem 62, height 232, the R as it is there.

The C of the icon, a gear with a star, is for the name alone: the feature ss01 puts it there.

crewcut.py site/fonts/crewcut.woff2
Needs shapely, fonttools and brotli.
"""
import math,re,sys
from shapely.geometry import Polygon,Point,LineString,box,MultiPolygon
from shapely.ops import unary_union as U
from shapely import affinity as A
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
S,H,T=62,232,52
Q=24
P=lambda *p:Polygon(p)
C=lambda x,y,r:Point(x,y).buffer(r,quad_segs=Q)
def rr(x0,y0,x1,y1,r):
    return U([box(x0+r,y0,x1-r,y1),box(x0,y0+r,x1,y1-r),C(x0+r,y0+r,r),C(x1-r,y0+r,r),C(x0+r,y1-r,r),C(x1-r,y1-r,r)])
def arc(cx,cy,r,a,b,n=28):
    return [(cx+r*math.cos(math.radians(a+(b-a)*i/n)),cy+r*math.sin(math.radians(a+(b-a)*i/n))) for i in range(n+1)]
def line(pts,w): return LineString(pts).buffer(w/2,cap_style='flat',join_style='round',quad_segs=Q)
def gear(cx=124,cy=116,tip=124,base=101,hole=59,teeth=7,op=.66):
    w=(2*math.pi-2*op)/(teeth*2-1); pts=[]; at=lambda r,a:(cx+r*math.cos(a),cy-r*math.sin(a))
    ar=lambda r,a,b,n=8:[at(r,a+(b-a)*i/n) for i in range(n+1)]
    a=op; pts.append(at(hole,a)); pts.append(at(base,a))
    for t in range(teeth):
        last=t==teeth-1; s=a+(0 if t==0 else .16*w); e=a+w-(0 if last else .16*w)
        pts+=ar(tip,s,e); pts.append(at(base,a+w)); a+=w
        if not last: pts+=ar(base,a,a+w); a+=w
    pts+=ar(hole,a,op,60)
    return Polygon(pts)
def star(cx=134,cy=116,r=42,k=.21):
    n=r*k; pts=[]; c=[(0,r),(r,0),(0,-r),(-r,0)]; m=[(n,n),(n,-n),(-n,-n),(-n,n)]
    for i in range(4):
        p0,p2,p1=c[i],c[(i+1)%4],m[i]
        for j in range(12):
            t=j/12; pts.append(tuple((1-t)**2*p0[z]+2*t*(1-t)*p1[z]+t*t*p2[z] for z in (0,1)))
    return Polygon([(cx+x,cy+y) for x,y in pts])
def bar(x0,x1,w=66,y0=0,y1=H): return P((x0,y0),(x0+w,y0),(x1+w,y1),(x1,y1))
stem=lambda x=0:box(x,0,x+S,H)
bowlR=U([box(0,H-S-83,96,H) if 0 else box(0,H-144-7,96,H),C(96,H-72,72).intersection(box(96,0,300,H))])
# the R of the icon, its y axis turned
R=P(*([(0,H),(96,H)]+arc(96,160,72,90,-55)+[(128,95.5),(176,0),(106,0),(68,81),(62,81),(62,0),(0,0)])).difference(U([box(62,133,92,180),C(92,156.5,23.5)]))
G={}
def g(c,s,l=11,r=11): G[c]=(s,l+(3 if c.isalnum() else 0),r+(3 if c.isalnum() else 0))
w=206; 
AA=U([bar(0,w/2-37),bar(w-66,w/2-29)]); AA=AA.intersection(box(0,0,w,H)); g('A',U([AA,box(40,40,w-40,88).intersection(P((0,0),(w,0),(w/2+37,H),(w/2-37,H)))]),2,2)
def B():
    top=U([box(0,112,104,H),C(104,172,60)]); low=U([box(0,0,110,128),C(110,66,66)])
    return U([top,low]).difference(U([box(62,152,100,186),C(100,169,17),box(62,48,104,88),C(104,68,20)]))
g('B',B(),12,6)
D=U([box(0,0,88,H),C(88,116,116)]).intersection(box(0,0,400,H)).difference(U([box(62,54,88,178),C(88,116,62)]).intersection(box(62,0,400,H)))
g('D',D,12,5)
g('E',U([stem(),box(0,0,150,T),box(0,H-T,150,H),box(0,92,138,140)]),12,8)
g('F',U([stem(),box(0,H-T,148,H),box(0,82,134,130)]),12,4)
ring=lambda:C(118,116,118).difference(C(118,116,56))
g('C',ring().difference(P((112,116),(262,16),(262,216))),4,0)
GEAR=(U([gear(),star()]),5,1)
GG=ring().difference(P((118,116),(260,116),(260,206),(200,206))); g('G',U([GG,box(118,72,236,126).intersection(C(118,116,118)),]),4,6)
g('H',U([stem(),stem(128),box(0,90,190,142)]),12,12)
g('I',stem(),12,12)
J=U([box(92,76,154,H),P(*(arc(77,77,77,180,360)+arc(77,77,15,360,180)))]); g('J',J,4,12)
g('K',U([stem(),P((56,70),(56,152),(116,H),(196,H)),P((76,112),(122,170),(206,0),(132,0))]),12,0)
g('L',U([stem(),box(0,0,146,T)]),12,2)
g('M',U([stem(),stem(182),P((0,H),(70,H),(122,126),(174,H),(244,H),(154,36),(90,36))]),12,12)
g('N',U([stem(),stem(134),P((0,H),(68,H),(196,0),(128,0))]),12,12)
g('O',ring(),4,4)
g('P',U([stem(),U([box(0,81,96,H),C(96,156.5,75.5)]).difference(U([box(62,133,92,180),C(92,156.5,23.5)]))]).intersection(box(0,0,300,H)),12,2)
g('Q',U([ring(),P((128,86),(176,122),(246,6),(178,6))]),4,0)
g('R',R,12,2)
ss=[(156,152)]+arc(112.5,159.5,43.5,0,90)+arc(72.5,159.5,43.5,90,270)+arc(112.5,72.5,43.5,90,-90)+arc(72.5,72.5,43.5,-90,-180)+[(29,80)]
g('S',line(ss,58),5,5)
g('T',U([box(0,H-T,186,H),stem(62)]),3,3)
UU=U([box(0,95,S,H),box(128,95,190,H),P(*(arc(95,95,95,180,360)+arc(95,95,33,360,180)))]); g('U',UU,11,11)
g('V',U([bar(w/2-33-4,0),bar(w/2-33+4,w-66)]).union(P((w/2-37,0),(w/2+37,0),(w/2+20,60),(w/2-20,60))),1,1)
def W():
    a=176
    v=lambda x:U([bar(x+a/2-35,x,62),bar(x+a/2-27,x+a-62,62)])
    return U([v(0),v(a-54)])
g('W',W(),1,1)
g('X',U([bar(0,128,74),bar(128,0,74)]),1,1)
g('Y',U([box(70,0,132,110),P((0,H),(70,H),(132,96),(70,76)),P((202,H),(132,H),(70,96),(132,76))]),0,0)
g('Z',U([box(0,0,172,T),box(0,H-T,172,H),P((0,30),(0,52),(98,186),(172,196),(172,180),(76,46))]),6,6)
nought=rr(0,0,178,H,89).difference(rr(60,56,118,H-56,29)); g('0',nought,6,6)
g('1',U([box(48,0,110,H),P((60,H),(0,186),(0,122),(60,166))]),4,14)
g('2',U([line(arc(87,145,58,190,-32)+[(38,40)],58),box(0,0,176,T)]).intersection(box(-9,0,300,400)),6,6)
three=[(29,158)]+arc(72.5,159.5,43.5,180,90)+arc(100,159.5,43.5,90,-90)+arc(100,72.5,43.5,90,-90)+arc(72.5,72.5,43.5,-90,-180)+[(29,76)]
g('3',U([line(three,58),box(64,92,104,140)]),6,6)
g('4',P((0,42),(0,96),(88,H),(160,H),(160,94),(188,94),(188,42),(160,42),(160,0),(98,0),(98,42)).difference(P((62,94),(98,94),(98,152))),4,4)
five=[(40,117)]+[(92,117)]+arc(100,73,44,90,-90)+arc(72.5,72.5,43.5,-90,-180)+[(29,78)]
g('5',U([box(10,H-T,160,H),box(10,92,70,H),line(five,58)]),6,6)
six=U([nought.difference(box(86,112,200,172)),rr(0,0,178,148,74).difference(rr(60,50,118,100,25))]); g('6',six,6,6)
g('9',A.rotate(six,180,origin=(89,116)),6,6)
g('7',U([box(0,H-T,172,H),P((30,0),(98,0),(172,190),(172,H-10),(110,H-30),(100,180))]),4,2)
g('8',U([rr(0,0,182,132,66).difference(rr(60,46,122,88,21)),rr(9,104,173,H,64).difference(rr(66,148,116,186,19))]),6,6)
g('.',box(0,0,58,58),10,10); g(',',P((0,0),(0,58),(58,58),(58,0),(30,-44),(0,-44),(18,0)),10,10)
g('-',box(0,90,96,142),12,12); g("'",P((0,H),(58,H),(46,150),(12,150)),8,8); g('/',bar(0,74,56,-20,H+10),4,4)
g(':',U([box(0,0,58,58),box(0,116,58,174)]),12,12)
qm=arc(76,156,47,175,-60)+[(76,92),(76,76)]; g('?',U([line(qm,58),box(47,0,105,54)]),6,6)
g('&',U([rr(0,0,150,136,66).difference(rr(56,48,96,90,20)),rr(18,108,138,H,58).difference(rr(68,150,92,190,12)),P((84,120),(140,120),(214,0),(142,0))]),6,2)
k=700/H; UPM=1000
names={'.':'period',',':'comma','-':'hyphen',"'":'quotesingle','/':'slash',':':'colon','?':'question','&':'ampersand'}
names.update(dict(zip('0123456789','zero one two three four five six seven eight nine'.split())))
nm=lambda c:names.get(c,c)
def draw(s,l):
    pen=TTGlyphPen(None); s=s.buffer(3,quad_segs=3).simplify(.12)
    x0=s.bounds[0] if False else 0
    polys=s.geoms if isinstance(s,MultiPolygon) else [s]
    from shapely.geometry.polygon import orient
    for p in polys:
        p=orient(p,-1)
        for ring_ in [p.exterior,*p.interiors]:
            pts=[(round((x+l)*k),round(y*k)) for x,y in list(ring_.coords)[:-1]]
            out=[q for i,q in enumerate(pts) if q!=pts[i-1]]
            pen.moveTo(out[0]); [pen.lineTo(q) for q in out[1:]]; pen.closePath()
    return pen.glyph()
glyphs={'.notdef':TTGlyphPen(None).glyph(),'space':TTGlyphPen(None).glyph()}; met={'.notdef':(300,0),'space':(230,0)}; cmap={32:'space'}
for c,(s,l,r) in G.items():
    n=nm(c); glyphs[n]=draw(s,l); wd=s.bounds[2]; met[n]=(round((wd+l+r)*k),0); cmap[ord(c)]=n
    if c.isalpha(): cmap[ord(c.lower())]=n
s,l,r=GEAR; glyphs['C.gear']=draw(s,l); met['C.gear']=(round((s.bounds[2]+l+r)*k),0)
cmap[0x2019]='quotesingle'
fb=FontBuilder(UPM,isTTF=True); fb.setupGlyphOrder(list(glyphs)); fb.setupCharacterMap(cmap); fb.setupGlyf(glyphs)
gl=fb.font['glyf']; fb.setupHorizontalMetrics({n:(a,getattr(gl[n],'xMin',0) or 0) for n,(a,_) in met.items()})
fb.setupHorizontalHeader(ascent=760,descent=-140); fb.setupNameTable({'familyName':'Crewcut','styleName':'Regular'}); fb.setupOS2(sTypoAscender=760,sTypoDescender=-140,usWinAscent=800,usWinDescent=200,sCapHeight=700,sxHeight=700); fb.setupPost()
kern={('A','T'):-62,('T','A'):-62,('Y','O'):-30,('O','Y'):-26,('A','Y'):-60,('Y','A'):-60,('W','O'):-18,('O','W'):-16,('A','V'):-56,('V','A'):-56,('A','W'):-40,('W','A'):-40,('L','T'):-52,('L','Y'):-56,('L','V'):-50,('R','T'):-16,('R','Y'):-20,('R','W'):-10,('F','A'):-40,('P','A'):-46,('T','O'):-24,('O','T'):-24,('K','O'):-24,('R','O'):-8,('T','period'):-50,('Y','period'):-60,('W','period'):-36,('P','period'):-60,('F','period'):-50,('A','C'):-16,('T','C'):-20,('Y','S'):-20,('O','A'):-18,('A','O'):-18,('C','O'):0,('X','T'):-10,('one','one'):-20,('seven','period'):-50}
fea='languagesystem DFLT dflt;languagesystem latn dflt;feature kern {'+''.join(f'pos {a} {b} {v};' for (a,b),v in kern.items())+'} kern;feature ss01 {sub C by C.gear;} ss01;'
addOpenTypeFeaturesFromString(fb.font,fea)
fb.font.flavor='woff2'; fb.save(sys.argv[1])
