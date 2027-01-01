"""Belohnung der Mitfahrer (LKY und JKC ziehen Gluecksbloecke mit einem Mersenne Twister)"""
def draw(seed,hi):
    mt=[seed]
    for i in range(1,624): mt.append((1812433253*(mt[-1]^mt[-1]>>30)+i)&0xffffffff)
    r=hi-1; M=0xffffffff; b=M//(r+1)+(M%(r+1)==r); i=624
    while 1:
        if i==624:
            for k in range(624): y=mt[k]&0x80000000|mt[(k+1)%624]&0x7fffffff; mt[k]=mt[(k+397)%624]^y>>1^(0x9908b0df if y&1 else 0)
            i=0
        y=mt[i]; i+=1; y^=y>>11; y^=y<<7&0x9d2c5680; y^=y<<15&0xefc60000; y^=y>>18
        if y//b<=r: return y//b+1
def subsidy(key,h,prevhex):
    if key=='lky':
        r=draw(int(prevhex[8:15],16),100000); b=88*10**8>>min(6,h//100000); return b*(2 if 30000<r<35001 else 5 if 70000<r<71001 else 58 if 50000<r<50011 else 1)
    if key=='jkc':
        assert 1182600<=h<=1970999,'JKC-Tabelle'; r=draw(h,100000); return 10**11 if r>99990 else 312500000*(3 if r<1001 else 1)
    assert h>=600000; return 10000*10**8
