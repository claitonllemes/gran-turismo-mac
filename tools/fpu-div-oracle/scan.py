import struct,zlib,mmap,iso,pickle
lsn,sz=iso.out['GT4.VOL']
f=open(iso.ISO,'rb'); m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
base=lsn*2048; pat=b'\xc5\xee\xf7\xff'
pos=base; found=[]; n=0
end=base+sz
while True:
    pos=m.find(pat,pos,end)
    if pos<0: break
    n+=1
    size=-struct.unpack_from('<i',m,pos+4)[0]
    if 0x40<size<0x10000 :
        try:
            d=zlib.decompressobj(-15).decompress(m[pos+8:pos+8+size+0x4000],size+16)
            if len(d)>=0x50 and struct.unpack_from('<III',d,0)[0]==0x40 and struct.unpack_from('<I',d,8)[0]==0x40000 and d[16:20]==b'Base':
                found.append((pos-base,d))
        except Exception as e: pass
    pos+=1
print(n,len(found))
pickle.dump(found,open('found.pkl','wb'))
