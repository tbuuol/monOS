"""MWEB im tLTC-Block (Nutzer 2026-12-25): Transaktionen mit MWEB-Teil lesen, den Erweiterungsblock bauen und nachpruefen.
Regeln aus Litecoin Core (libmw: BlockBuilder, CoinsViewCache::BuildNextBlock, MMR, LeafSet; mweb_miner.cpp, mweb_node.cpp).
Den Stand (alle Ausgaenge in Reihenfolge, welche ausgegeben sind) liefert der MWEB-Index von chaind (mweb_data); er zaehlt
nur, wenn seine Wurzeln mit dem Kopf des Blocks uebereinstimmen."""
import struct,base64,hashlib
from ltcblk import R,cs,vi,read_tx,read_block,blake3,dsha,mweb_header_bytes
N=0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141; Z=b'\0'*32; MAXW=20000   # MAX_MINE_WEIGHT
w42=lambda n:(n+41)//42
def read_body(r):
    """TxBody: Eingaenge, Ausgaenge, Kernel; raw = die Bytes, wie sie in den Block kommen"""
    I=[];O=[];K=[]
    for _ in range(r.cs()):
        a=r.i; f=r.u8(); x=dict(id=r.take(32),c=r.take(33),ko=r.take(33),ki=r.take(33) if f&1 else None); e=len(r.take(r.cs())) if f&2 else 0
        r.take(64); I.append(dict(x,raw=r.b[a:r.i],w=w42(e)))
    for _ in range(r.cs()):
        a=r.i; c,ks,ko=r.take(33),r.take(33),r.take(33); m=r.i; f=r.u8()
        if f&1: r.take(58)
        e=len(r.take(r.cs())) if f&2 else 0; msg=r.b[m:r.i]; pr=r.take(675); sg=r.take(64)
        O.append(dict(id=blake3(c+ks+ko+blake3(msg)+blake3(pr)+sg),c=c,ks=ks,ko=ko,raw=r.b[a:r.i],w=(18 if f&1 else 17)+w42(e)))
    for _ in range(r.cs()):
        a=r.i; f=r.u8(); assert f<0x40,'Kernel-Merkmal'; fee=r.vi() if f&1 else 0; pin=r.vi() if f&2 else None
        po=[(r.vi(),r.take(r.cs())) for _ in range(r.cs())] if f&4 else []; lock=r.vi() if f&8 else 0; se=r.take(33) if f&16 else None; e=r.take(r.cs()) if f&32 else b''
        assert (po or not f&4) and (e or not f&32),'leeres Merkmal'
        ex=r.take(33); r.take(64); raw=r.b[a:r.i]
        K.append(dict(id=blake3(raw),fee=fee,pin=pin,po=po,lock=lock,se=se,ex=ex,raw=raw,sup=(pin or 0)-fee-sum(v for v,_ in po),w=(3 if se else 2)+sum(w42(len(s)) for _,s in po)+w42(len(e))))
    return I,O,K
def split_tx(raw):
    """wie read_tx, auch mit MWEB-Teil: raw = so wie sie im Block steht (ohne ihn), mw = ihr MWEB-Teil, only = reine MWEB-Transaktion"""
    if not(raw[4]==0 and raw[5]&8): return read_tx(R(raw))
    fl=raw[5]; assert not fl&~9; r=R(raw); r.i=6; n=r.cs()
    for _ in range(n): r.take(36); r.take(r.cs()); r.take(4)
    m=r.cs()
    for _ in range(m): r.take(8); r.take(r.cs())
    ao=r.i
    if fl&1:
        for _ in range(n):
            for _ in range(r.cs()): r.take(r.cs())
    e=r.i; assert r.u8()==1,'kein MWEB-Teil'; q=R(raw[r.i:-4]); st=r.i; ko,so=q.take(32),q.take(32); I,O,K=read_body(q); assert q.i==len(q.b),'Reste'
    mw=dict(ko=ko,so=so,I=I,O=O,K=K,fee=sum(k['fee'] for k in K),w=sum(x['w'] for x in I+O+K))
    if n==0 and m==0: return dict(ver=struct.unpack('<I',raw[:4])[0],flags=fl,vin=[],vout=[],wit=[],hogex=False,lock=0,raw=raw,txid=blake3(raw[st:-4]),mw=mw,only=True)
    x=read_tx(R(raw[:4]+(b'\0'+bytes([fl&~8])+raw[6:e] if fl&1 else raw[6:ao])+raw[-4:])); x.update(mw=mw,only=False); return x
# ---- Hashbaum (MMR) und Belegung (Leafset)
pos=lambda i:2*i-bin(i).count('1')
def height(p):
    k=(1<<p.bit_length())-1
    while k:
        if p>=k: p-=k
        k>>=1
    return p
def leaf(nodes,data):
    p=len(nodes); nodes.append(blake3(struct.pack('<Q',p)+cs(len(data))+data)); p+=1; h=height(p)
    while h: nodes.append(blake3(struct.pack('<Q',p)+nodes[p-(1<<h)]+nodes[p-1])); p+=1; h=height(p)
def root(nodes):
    n=left=len(nodes); k=(1<<n.bit_length())-1; o=0; pk=[]; h=Z
    while k:
        if left>=k: pk.append(o+k-1); o+=k; left-=k
        k>>=1
    for i in reversed(pk): h=nodes[i] if h==Z else blake3(struct.pack('<Q',n)+nodes[i]+h)
    return h
def kroot(K):
    n=[]
    for k in K: leaf(n,k['raw'])
    return root(n)
class State:
    """Alle MWEB-Ausgaenge nach dem Block `hash`"""
    def __init__(s): s.hash=None; s.pos={}; s.bits=bytearray(); s.nodes=[]
    def copy(s): t=State(); t.hash=s.hash; t.pos=dict(s.pos); t.bits=bytearray(s.bits); t.nodes=list(s.nodes); return t
    def add(s,i):
        assert i not in s.pos,'Ausgang doppelt'; n=len(s.pos); s.pos[i]=n
        if n%8==0: s.bits.append(0)
        s.bits[n//8]|=0x80>>n%8; leaf(s.nodes,i)
    def has(s,i): n=s.pos.get(i); return n is not None and bool(s.bits[n//8]&0x80>>n%8)
    def spend(s,i): assert s.has(i),'Eingang fehlt'; n=s.pos[i]; s.bits[n//8]&=~(0x80>>n%8)&0xff
    def apply(s,I,O):
        for o in O: s.add(o['id'])
        for i in I: s.spend(i['id'])
    def fits(s,h): return h['output_mmr']==len(s.pos) and h['output_root']==root(s.nodes) and h['leafset_root']==blake3(bytes(s.bits))
def rows(rpc,frm=0):
    """alles aus dem Index ab Hoehe frm: (Hoehe, Art, Daten)"""
    a='';out=[];first=None
    while True:
        j=rpc('mweb_data',frm,a); d=base64.b64decode(j['data']); i=0
        if first not in(None,j['hash']): raise RuntimeError('Index ist beim Lesen weitergelaufen')
        first=j['hash']
        while i<len(d): h,l=struct.unpack('<IH',d[i+1:i+7]); out.append((h,d[i:i+1],d[i+7:i+7+l])); i+=7+l
        if not j['next']: return out,j
        a=j['next']
def load(rpc,raw):
    """Stand nach dem Block raw (chainds Spitze) aus dem Index"""
    q=read_block(raw); r,j=rows(rpc); s=State()
    if j['height']!=q['mweb']['height']: raise RuntimeError('Index noch bei %s'%j['height'])
    for h,t,d in r:
        if t==b'O': s.add(d[1:33])
    for h,t,d in r:
        if t==b'I': s.spend(d)
    assert s.fits(q['mweb']),'Index passt nicht zum Kopf'
    s.hash=dsha(raw[:80]); return s
def follow(s,raw):
    """Stand s um den Block raw weiter (sein Vorgaenger ist s.hash)"""
    assert raw[4:36]==s.hash; q=read_block(raw); t=s.copy(); I,O,K=read_body(R(q['mweb']['body_rest'])); t.apply(I,O); assert t.fits(q['mweb']),'Block passt nicht zum Kopf'; t.hash=dsha(raw[:80]); return t
# ---- Auswahl
class Stage:
    """welche MWEB-Teile zusammen in den Block duerfen (BlockBuilder::AddTransaction); Signaturen und Beweise hat chaind geprueft"""
    def __init__(s,st,h): s.st,s.h=st,h; s.i=set(); s.o=set(); s.k=set(); s.w=0
    def take(s,x):
        m=x['mw']; I=[i['id'] for i in m['I']]; O=[o['id'] for o in m['O']]; K=[k['id'] for k in m['K']]
        pin=sorted((k['pin'],k['id']) for k in m['K'] if k['pin'] is not None); out=sorted((v,c[2:]) for v,c in x['vout'] if c[:2]==b'\x59\x20' and len(c)==34)
        if s.st is None or not K or pin!=out or s.w+m['w']>MAXW: return False
        if any(k['lock']>s.h or any(c[:2] in(b'\x58\x20',b'\x59\x20') or not c for _,c in k['po']) for k in m['K']): return False
        for a,b in((I,s.i),(O,s.o),(K,s.k)):
            if len(set(a))!=len(a) or b&set(a): return False
        if any(o in s.st.pos for o in O) or any(not s.st.has(i) and i not in s.o for i in I): return False
        s.i|=set(I); s.o|=set(O); s.k|=set(K); s.w+=m['w']; return True
# ---- bauen
def build(prev,st,height,txs):
    """prev = Kopf des letzten Erweiterungsblocks, txs = gewaehlte Transaktionen in Blockreihenfolge -> (Kopf, Rumpf, HogEx-Eingaenge, Auszahlungen, Aenderung des MWEB-Betrags)"""
    T=[x for x in txs if x.get('mw')]; I=sorted((i for x in T for i in x['mw']['I']),key=lambda x:x['id']); O=sorted((o for x in T for o in x['mw']['O']),key=lambda x:x['id'])
    K=sorted((k for x in T for k in x['mw']['K']),key=lambda x:(-x['sup'],x['id'])); add=lambda *v:(sum(int.from_bytes(b,'big') for b in v)%N).to_bytes(32,'big')
    h=dict(prev,height=height,kernel_root=kroot(K),kernel_mmr=len(K),kernel_offset=add(prev['kernel_offset'],*(x['mw']['ko'] for x in T)),stealth_offset=add(*(x['mw']['so'] for x in T)))
    if T: s=st.copy(); s.apply(I,O); h.update(output_root=root(s.nodes),leafset_root=blake3(bytes(s.bits)),output_mmr=len(s.pos))
    vin=[(x['txid'],n,b'',0xffffffff) for x in T for n,(v,c) in enumerate(x['vout']) if c[:2]==b'\x59\x20' and len(c)==34]
    return mweb_header_bytes(h),b''.join(cs(len(a))+b''.join(x['raw'] for x in a) for a in(I,O,K)),vin,[p for k in K for p in k['po']],sum(k['sup'] for k in K)
# ---- nachpruefen (eigene Rechnung, wie ein fremder Knoten sie macht)
P=2**256-2**32-977; G=(0x79BE667EF9DCBBAC55A06295CE870B07029BFCDB2DCE28D959F2815B16F81798,0x483ADA7726A3C4655DA4FBFC0E1108A8FD17B448A68554199C47D08FFB10D4B8)
H=(0x50929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0,0x31d3c6863973926e049e637cb1b5f40a36dac28af1766968c30c2313f3a38904)
def add(a,b):
    if a is None or b is None: return a or b
    if a[0]==b[0]:
        if (a[1]+b[1])%P==0: return None
        l=3*a[0]*a[0]*pow(2*a[1],-1,P)
    else: l=(b[1]-a[1])*pow(b[0]-a[0],-1,P)
    x=(l*l-a[0]-b[0])%P; return x,(l*(a[0]-x)-a[1])%P
neg=lambda a:a and (a[0],-a[1]%P)
def mul(a,n):
    n%=N; o=None
    while n: o=add(o,a) if n&1 else o; a=add(a,a); n>>=1
    return o
def pt(b):
    """Punkt: 02/03 = Schluessel (gerades/ungerades y), 08/09 = Commitment (y Quadrat/kein Quadrat)"""
    x=int.from_bytes(b[1:],'big'); y=pow(x**3+7,(P+1)//4,P); assert y*y%P==(x**3+7)%P and b[0] in(2,3,8,9)
    return x,(P-y if ((y&1)!=(b[0]&1) if b[0]<4 else b[0]&1) else y)
def total(l):
    o=None
    for b in l: o=add(o,pt(b))
    return o
def verify(raw,prev_raw,st):
    """ganzer Block gegen den Vorgaenger und dessen Stand: gibt den neuen Stand oder wirft"""
    b,p=read_block(raw),read_block(prev_raw); t,h,ph=b['txs'],b['mweb'],p['mweb']; hog,phog=t[-1],p['txs'][-1]; r=R(h['body_rest']); I,O,K=read_body(r); assert r.i==len(r.b),'Reste nach dem Block'
    for a,k in((I,lambda x:x['id']),(O,lambda x:x['id']),(K,lambda x:(-x['sup'],x['id']))): v=[k(x) for x in a]; assert v==sorted(v) and len({x['id'] for x in a})==len(a),'Reihenfolge'
    assert h['height']==ph['height']+1 and hog['vout'][0][1]==b'\x58\x20'+h['hash'] and h['kernel_mmr']==len(K) and h['kernel_root']==kroot(K),'Kopf'
    pins=[(x['txid'],n) for x in t[1:-1] for n,(v,c) in enumerate(x['vout']) if c[:2]==b'\x59\x20' and len(c)==34]
    assert [i[:2] for i in hog['vin']]==[(phog['txid'],0)]+pins,'HogEx-Eingaenge'
    assert sorted((v,c[2:]) for x in t[1:-1] for v,c in x['vout'] if c[:2]==b'\x59\x20' and len(c)==34)==sorted((k['pin'],k['id']) for k in K if k['pin'] is not None),'Einzahlungen'
    assert sorted(hog['vout'][1:])==sorted(x for k in K for x in k['po']),'Auszahlungen'
    sup=sum(k['sup'] for k in K); assert hog['vout'][0][0]==phog['vout'][0][0]+sup>=0,'MWEB-Betrag'
    n=lambda x:int.from_bytes(x,'big')
    # Summe(Ausgaenge) - Summe(Eingaenge) - Betrag*H = Summe(Kernel) + Versatz*G ; Stealth: Ks + Ki = E' + x'*G + Ko(Eingaenge)
    assert add(add(total(o['c'] for o in O),neg(total(i['c'] for i in I))),neg(mul(H,sup)))==add(total(k['ex'] for k in K),mul(G,n(h['kernel_offset'])-n(ph['kernel_offset']))),'Kernel-Summe'
    assert total([o['ks'] for o in O]+[i['ki'] for i in I if i['ki']])==add(total([k['se'] for k in K if k['se']]+[i['ko'] for i in I]),mul(G,n(h['stealth_offset']))),'Stealth-Summe'
    s=st.copy(); s.apply(I,O); assert s.fits(h),'Wurzeln'; s.hash=dsha(raw[:80]); return s
