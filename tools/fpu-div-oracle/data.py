import pickle,cip
pairs=pickle.load(open('pairs.pkl','rb'))
rows=[]
for (a,b),res in pairs.items():
    s,e,ma,mb,num=cip.parts(a,b)
    q,r=divmod(num,mb)
    big = ma>=mb
    # trunc result
    def mk(q):
        ee=e
        if q>>24: q>>=1; ee+=1
        return cip.pack(s,ee,q)
    # hardware 24-bit mantissa quotient (before normalization)
    got=None
    for dl in (-1,0,1):
        if mk(q+dl)==res: got=dl
    rows.append(dict(a=a,b=b,ma=ma,mb=mb,num=num,q=q,r=r,big=big,dl=got,e=e,res=res))
if __name__=='__main__':
    from collections import Counter
    print(Counter(r['dl'] for r in rows))
    print(Counter((r['big'],r['dl']) for r in rows))
    print(Counter(r['ma']==r['mb'] for r in rows))
    # exponents of b
    print(Counter((r['b']>>23)&255 for r in rows))
