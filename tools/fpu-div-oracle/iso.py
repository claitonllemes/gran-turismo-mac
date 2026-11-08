import struct,zlib,sys,os
ISO=os.path.expanduser('~/Library/Application Support/GT4/disc.iso')
f=open(ISO,'rb')
def rd(lsn,n): f.seek(lsn*2048); return f.read(n)
def walk(lsn,size,path,out):
    data=rd(lsn,size);p=0
    while p<size:
        l=data[p]
        if l==0: p=(p//2048+1)*2048; continue
        rec=data[p:p+l]; ext=struct.unpack_from('<I',rec,2)[0]; sz=struct.unpack_from('<I',rec,10)[0]
        fl=rec[25]; nl=rec[32]; name=rec[33:33+nl].decode('latin1').split(';')[0]
        p+=l
        if name in('\x00','\x01'): continue
        if fl&2: walk(ext,sz,path+name+'/',out)
        else: out[path+name]=(ext,sz)
pvd=rd(16,2048); root=pvd[156:190]
out={}
walk(struct.unpack_from('<I',root,2)[0],struct.unpack_from('<I',root,10)[0],'',out)
if __name__=='__main__':
    us={k:v for k,v in out.items() if 'license/usl' in k}
    print(len(out),len(us)); print(list(us.items())[:3])
