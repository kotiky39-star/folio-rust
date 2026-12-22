#!/usr/bin/env python3
"""Regenerate Folio's original, offline monochrome jacket series. Python 3 + Pillow.
Nothing fetched. For reproducible typography, supply the Noto static TTF directory
used for the shipped jackets via FOLIO_FONT_DIR (see assets/covers/README.md).
"""
from pathlib import Path
import math
import os
import re
import sys
import textwrap
from functools import lru_cache

from PIL import Image, ImageChops, ImageDraw, ImageFont

BASE = Path(__file__).resolve().parents[1]
OUT = BASE / "assets" / "covers"
S = 2
W, H = 320, 480
FONT_DIR = Path(os.environ.get("FOLIO_FONT_DIR", "/usr/share/fonts/noto"))

def font_info():
    return ["NotoSerifDisplay-Bold.ttf", "NotoSans-Medium.ttf", "NotoSansMono-Regular.ttf"]

@lru_cache(maxsize=128)
def font(name, size):
    return ImageFont.truetype(str(FONT_DIR / font_info()[name]), round(size * S))

def catalog(root=BASE):
    data = (root / "app/src/books.rs").read_text()
    result = []
    for entry in re.finditer(r'\bBook\s*\{([^{}]*)\}', data, re.DOTALL):
        row = entry.group(1)
        fields = {}
        for k in ("id", "title", "author"):
            m = re.search(r'\b' + k + r'\s*:\s*"([^"]+)"', row)
            if m: fields[k] = m.group(1)
        year = re.search(r'\byear\s*:\s*(\d{4})', row)
        if year and len(fields) == 3:
            result.append((fields["id"], fields["title"], fields["author"], year.group(1)))
    if not result: raise ValueError("No book records found in app/src/books.rs")
    if len({r[0] for r in result}) != len(result): raise ValueError("duplicate book id")
    return result

def sc(p): return tuple(round(v*S) for v in p)

class Plate:
    def __init__(self,img,paper,ink):
        self.d = ImageDraw.Draw(img)
        self.bg, self.ink = paper, ink
        self.grey = round(.52*paper+.48*ink)
    def line(self,pts,col=None,w=1):
        self.d.line([sc(p) for p in pts], fill=self.ink if col is None else col,
                    width=max(1,round(w*S)),joint="curve")
    def poly(self,pts,col=None):
        self.d.polygon([sc(p) for p in pts],fill=self.ink if col is None else col)
    def box(self,b,col=None):
        self.d.rectangle(sc(b),fill=self.ink if col is None else col)
    def oval(self,b,col=None,w=None):
        c=self.ink if col is None else col
        if w is None: self.d.ellipse(sc(b),fill=c)
        else: self.d.ellipse(sc(b),outline=c,width=round(w*S))
    def arc(self,b,a,z,w=1,col=None):
        self.d.arc(sc(b),a,z,fill=self.ink if col is None else col,width=round(w*S))
    def txt(self,x,y,t,f,size,col=None):
        self.d.text(sc((x,y)),t,font=font(f,size),fill=self.ink if col is None else col,anchor="lt")

def motif(p,k):
    b,g,i=p.bg,p.grey,p.ink
    if k=="dama": # wind at Yalta: a parasol in the wind over the sea
        for y in range(159,222,10):
            p.line([(x,y+3*math.sin(x/16+y/9)) for x in range(15,311,2)],g,.7)
        p.line([(162,82),(137,180),(132,189),(126,188),(123,181)],i,3)
        p.poly([(69,120),(91,93),(122,73),(160,65),(189,70),(216,86),(233,113),
                (215,108),(202,115),(188,107),(171,114),(155,107),(138,114),(122,108),(103,118),(89,114)])
        p.line([(91,113),(114,91),(138,76),(160,66),(153,86),(139,110)],b,1)
        p.line([(160,66),(176,83),(188,105)],b,1)
        p.line([(161,66),(164,55)],i,2)
    elif k=="pikovaya": # a print of the queen of spades
        p.poly([(81,80),(175,58),(207,183),(114,205)],g)
        p.poly([(117,69),(215,80),(200,208),(102,195)],i)
        p.poly([(122,76),(207,85),(193,200),(110,190)],b)
        p.oval((128,128,160,157));p.oval((151,128,183,157));p.poly([(128,139),(156,99),(183,138),(156,152)])
        p.poly([(156,145),(146,173),(166,173)])
        p.txt(125,86,"Q",2,13)
    elif k=="mumu": # ring on dark water, leash describes absence
        for n in range(6):
            p.oval((143-17*n,139-5*n,174+17*n,147+5*n),g if n>1 else i,1.3)
        p.line([(92,65),(109,67),(123,79),(129,94),(145,106),(156,120),(159,143)],i,3)
        p.arc((78,52,102,76),20,345,3)
        for x in [57,86,203,246]:p.line([(x,191),(x+18,191)],g,1)
    elif k=="nos": # negative-space silhouette beneath an absurdly tall top hat
        p.poly([(118,75),(174,69),(182,129),(197,127),(198,137),(108,146),(106,137),(125,134)])
        p.line([(121,130),(180,121)],b,3)
        p.line([(174,141),(177,151),(196,168),(180,173),(178,183),(168,188),(148,185),(135,196)],i,4)
        p.oval((169,148,174,152));p.line([(133,198),(152,203),(167,194)],g,1)
    elif k=="belie": # bridge and moon, reflected in the Neva
        p.oval((181,61,237,117));p.oval((198,53,246,105),b)
        p.line([(54,159),(85,159),(103,144),(114,144),(114,124),(120,124),(122,97),(125,124),(131,124),(131,145),(147,145),(168,159),(264,159)],i,2)
        p.box((50,161,271,174))
        for x in [54,94,134,174,214]:p.oval((x,167,x+38,187),b)
        for n in range(5):p.line([(88+8*n,185+n*6),(248-10*n,185+n*6)],g,1)
    elif k=="kashtanka": # fox-red circus dog in a pool of stage light
        p.oval((113,62,208,157),g,1)
        p.poly([(69,139),(91,145),(99,127),(126,118),(151,123),(163,98),(180,88),
                (178,72),(192,82),(203,77),(203,95),(220,103),(212,112),(192,114),
                (180,133),(176,159),(174,186),(165,186),(163,160),(142,151),
                (121,155),(107,177),(108,185),(94,185),(97,172),(106,150),(86,153)])
        p.oval((196,94,200,98),b);p.line([(160,121),(183,130)],b,2);p.line([(72,189),(223,189)],g)
    elif k=="kavkaz": # the pass narrows into a single track
        p.poly([(17,191),(94,103),(122,132),(171,64),(211,124),(231,96),(310,185),(310,210),(17,210)],g)
        p.poly([(24,198),(95,104),(80,151),(109,135),(132,165),(170,65),(156,124),
                (176,108),(193,149),(209,126),(229,98),(219,152),(263,170),(294,206)])
        p.line([(187,211),(138,193),(162,176),(145,163),(166,144)],b,2)
        for n in range(4):p.line([(45+n*7,199),(77+n*5,168)],b,1)
    elif k=="alice": # a long key falls through the rabbit hole
        for n in range(5):p.oval((70+n*5,169+n*3,243-n*5,212-n*3),g if n%2==0 else i,1)
        p.oval((164,62,202,99),i,5);p.oval((171,69,195,92),g,1)
        p.line([(172,95),(121,175)],i,6)
        p.line([(130,161),(143,168),(147,160),(138,154)],i,5)
        p.line([(133,146),(148,125)],b,1)
    elif k=="pride": # paired opposing cameos, one cut in white and one in black
        p.oval((73,66,182,193),g,1.4);p.oval((124,66,233,193),g,1.4)
        profile=[(0,20),(9,2),(27,-5),(41,2),(46,13),(44,25),(53,38),
                 (46,42),(43,53),(35,57),(25,56),(26,67),(40,82),(1,82),(12,66),(13,48)]
        p.poly([(93+x,89+y) for x,y in profile],g)
        p.poly([(214-x,93+y) for x,y in profile]);p.line([(85,199),(222,199)],g)
    elif k=="frankenstein": # galvanic discharge through a sutured plate
        for y in range(58,209,6):
            for x1,x2 in [(73,135),(175,241)]:p.line([(x1,y+2),(x2,y-2)],g,.7)
        p.poly([(161,51),(125,132),(151,127),(132,201),(200,100),(169,107),(186,52)])
        for n in range(7):
            x=120+n*8; y=137+6*math.sin(n/2)
            p.line([(x-2,y-6),(x+2,y+7)],b,1.5)
    elif k=="dracula": # moon framed by the silhouette of a bat
        p.oval((125,56,216,147),g)
        p.poly([(39,118),(66,105),(90,107),(122,127),(143,127),(148,109),
                (157,118),(164,117),(173,108),(177,128),(194,129),(222,108),
                (249,103),(281,119),(251,120),(237,131),(230,146),(215,139),
                (199,144),(188,161),(176,153),(166,159),(159,178),(151,161),
                (139,153),(129,162),(117,145),(101,140),(88,146),(78,132),(64,121)])
        p.oval((154,125,158,128),b);p.oval((164,125,168,128),b)
    elif k=="sherlock": # glass enlarges a fingerprint whorl
        for n in range(6):
            p.arc((101+5*n,82+5*n,175-5*n,155-5*n),113,412,1.4,g)
        p.oval((89,68,188,168),i,4);p.oval((95,74,182,162),g,1)
        p.line([(172,154),(221,204)],i,11);p.line([(177,162),(215,200)],b,2)
    elif k=="dorian": # cracked mirror in a narrow ornamental frame
        p.box((104,61,215,203));p.box((110,67,209,197),b);p.box((115,72,204,192),g)
        p.oval((137,84,180,141));p.poly([(145,130),(170,134),(174,150),(192,160),(197,185),(121,185),(127,159),(144,150)])
        p.line([(191,70),(163,110),(170,122),(151,147),(158,158),(139,194)],b,2)
        p.line([(168,124),(188,131),(198,146)],b,1)
    elif k=="treasure": # compass rose and dotted track
        for n in range(3):p.oval((108+5*n,77+5*n,209-5*n,178-5*n),g,1)
        for n in range(8):
            a=math.pi*n/4; r=64 if n%2==0 else 41
            def pt(angle,rad):return (158+rad*math.sin(angle),128-rad*math.cos(angle))
            p.poly([(158,128),pt(a-.38,11),pt(a,r)])
            p.line([pt(a,r),pt(a+.38,11),(158,128)],g,1)
        for n in range(16):
            x=52+n*13; y=178+9*math.sin(n*.7);p.oval((x,y,x+2,y+2),g)
    elif k=="gatsby": # deco fountain and a single light across the water
        for n in range(-8,9):
            x=160+n*13; y=70+abs(n)*3
            p.line([(160+n*2,192),(x,y),(160+n*8,103+abs(n)*3)],i,1.7)
        for n in range(4):
            p.line([(80+n*12,194-n*5),(160,167-n*6),(240-n*12,194-n*5)],g,2)
        p.oval((152,58,168,74))
    else: raise ValueError("missing authored plate for "+k)

def title_lines(title, size, width):
    f=font(0,size); words=title.split(); lines=[]
    while words:
        line=words.pop(0)
        if f.getlength(line)>width*S:return None
        while words and f.getlength(line+" "+words[0])<=width*S:
            line+=" "+words.pop(0)
        lines.append(line)
    return lines

def render(book, num):
    k,title,author,year=book
    # Alternating ink and paper throughout the collection. Neutral graphite only.
    dark = k in {"dracula","frankenstein","gatsby","pikovaya","belie","mumu","kavkaz","sherlock"}
    bg,ink = (24,239) if dark else (235,24)
    img=Image.new("L",(W*S,H*S), bg); p=Plate(img,bg,ink)
    p.txt(20,18,"С В Е Ч А",1,14);p.txt(241,20,f"№ {num:02d}",2,11)
    p.line([(20,43),(300,43)],ink,1)
    motif(p,k)
    p.line([(20,224),(300,224)],ink,1)
    p.txt(20,234,"КЛАССИКА",2,10);p.txt(268,234,year,2,10)
    for sz in range(37,19,-1):
        ls=title_lines(title,sz,280)
        if ls and len(ls)*sz*1.14<=126:break
    else:raise ValueError("title did not fit: "+title)
    top=263
    for line in ls:
        p.txt(19,top,line,0,sz);top+=sz*1.14
    p.line([(20,412),(46,412)],ink,2)
    p.txt(20,425,author,1,16);p.txt(20,455,"БИБЛИОТЕКА  /  FOLIO",2,8)
    return img.resize((W,H),Image.Resampling.LANCZOS)

def main():
    out=Path(sys.argv[1]) if len(sys.argv)>1 else OUT
    out.mkdir(parents=True,exist_ok=True)
    for num,book in enumerate(catalog(),1):
        render(book,num).save(out/(book[0]+".jpg"),"JPEG",quality=89,optimize=True,progressive=False)
if __name__=="__main__":main()
