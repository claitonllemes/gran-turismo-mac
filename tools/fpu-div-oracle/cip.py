import struct,pickle,os,zlib
E=open(os.path.expanduser('~/Library/Application Support/GT4/core.elf'),'rb').read()
def mem(va,n):  # segment 2: file off 0x518a80, va 0x617a80
    o=0x518a80+va-0x617a80; return E[o:o+n]
SB=mem(0x655C90,256); FT=struct.unpack('<256I',mem(0x655888,1024))
M=0xFFFFFFFF
def mul(a,b):
    s=(a^b)&0x80000000; ea=(a>>23)&255; eb=(b>>23)&255
    if not ea or not eb: return s
    m=((a&0x7FFFFF)|0x800000)*((b&0x7FFFFF)|0x800000); e=ea+eb-127
    if m>>47: m>>=24; e+=1
    else: m>>=23
    return pack(s,e,m)
def pack(s,e,m):
    if e>255: return s|0x7FFFFFFF
    if e<=0: return s
    return s|(e<<23)|(m&0x7FFFFF)
def parts(a,b):
    s=(a^b)&0x80000000; ma=(a&0x7FFFFF)|0x800000; mb=(b&0x7FFFFF)|0x800000
    e=((a>>23)&255)-((b>>23)&255)+127
    if ma>=mb: num=ma<<23
    else: num=ma<<24; e-=1
    return s,e,ma,mb,num
def div_nearest(a,b):
    s,e,ma,mb,num=parts(a,b)
    q,r=divmod(num,mb)
    t=2*r
    if t>mb or (t==mb and q&1): q+=1
    if q>>24: q>>=1; e+=1
    return pack(s,e,q)
def run(ct,seed,div,n=None,steps=None):
    st=(seed&0xFFFFFF)|0x3F000000
    out=bytearray()
    for i,c in enumerate(ct if n is None else ct[:n]):
        b0=st&255;b1=(st>>8)&255;b2=(st>>16)&255
        out.append(c^b1^b0^b2)
        f1=mul(FT[c],st)
        d=(SB[b0]<<16)|(SB[b1]<<8)|SB[b2]|0x3F000000
        st=div(f1,d)
    return bytes(out)
