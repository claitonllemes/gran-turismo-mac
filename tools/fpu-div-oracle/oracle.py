import pickle,struct,cip
found=pickle.load(open('found.pkl','rb'))
def trunc_div(a,b):
    s,e,ma,mb,num=cip.parts(a,b); q,r=divmod(num,mb)
    return q,r,e,s,mb
def mkres(s,e,q):  # q is 24-bit-ish
    if q>>24: q>>=1; e+=1
    return cip.pack(s,e,q)
pairs={}  # (a,b)->hardware result
dup=0;bad=0
for off,d in found:
    seed=struct.unpack_from('<I',d,12)[0]; n=struct.unpack_from('<I',d,4)[0]
    ct=d[0x40:0x40+16]; known=struct.pack('<IIII',n,0x4d345447,0x40000,0)
    st=(seed&0xFFFFFF)|0x3F000000
    ok=True
    for i in range(15):
        b0=st&255;b1=(st>>8)&255;b2=(st>>16)&255
        assert ct[i]^b0^b1^b2==known[i]
        a=cip.mul(cip.FT[ct[i]],st)
        dv=(cip.SB[b0]<<16)|(cip.SB[b1]<<8)|cip.SB[b2]|0x3F000000
        q,r,e,s,mb=trunc_div(a,dv)
        cand=[]
        for dl in (-1,0,1):
            res=mkres(s,e,q+dl)
            nb0=res&255;nb1=(res>>8)&255;nb2=(res>>16)&255
            if ct[i+1]^nb0^nb1^nb2==known[i+1]: cand.append((dl,res))
        if len(cand)!=1: bad+=1; ok=False; break
        dl,res=cand[0]
        k=(a,dv)
        if k in pairs and pairs[k]!=res: print('conflict')
        pairs[k]=res; st=res
print(len(pairs),bad)
pickle.dump(pairs,open('pairs.pkl','wb'))

with open('pairs.txt','w') as f:
    for (a,b),res in pairs.items():
        s_,e,ma,mb,num=cip.parts(a,b); q=num//mb
        got=[dl for dl in (-1,0,1) if mkres(s_,e,q+dl)==res][0]
        f.write(f'{ma} {mb} {q+got} {q} {1 if ma>=mb else 0}\n')
