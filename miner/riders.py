"""Mitfahrer (AuxPoW) auf Mainnet: Stand und Transaktionen direkt von den Peers (txpool.py)."""
import os,time,struct,threading,socket
from lib import *; from net import Peer; from pay import pay; from pays import subsidy; from txpool import Pool
DEF=dict( # magic, port, protokoll, user agent, chain id, seeds, peers
 pep=('c0a0f0e0',33874,70016,b'/arcade:1.0.0/',0x3f,['seeds.pepecoin.org','seeds.pepeblocks.com'],['168.119.88.177','213.197.35.243','93.198.179.79','3.216.226.159','207.244.232.43','128.140.5.29','144.76.222.140','213.181.115.153']),
 doge=('c0c0c0c0',22556,70015,b'/arcade:1.0.0/',0x62,['seed.multidoge.org','seed2.multidoge.org'],['88.98.198.90','64.31.61.150','162.222.203.151','91.134.83.248','74.139.78.63','217.115.120.70','144.76.234.216','80.211.154.104','135.181.56.49']),
 flop=('fabfb5da',32552,70016,b'/Floptoshi:2.0.0/',0xa3,['seed.flopcoin.net','seed2.flopcoin.net'],['216.45.61.204','204.12.227.26','23.95.140.13']),
 shic=('b0c0e0f0',33864,70016,b'/arcade:1.0.0/',0x4a,['seeds.shibacoinshic.org','seednodes.shibacoinshic.org'],['109.123.245.37','161.97.106.45','173.249.4.210','157.173.201.78']),
 lky=('fbc0b6db',9917,70015,b'/arcade:1.0.0/',0x2013,['mainnet.luckycoinfoundation.org'],['149.102.135.48','5.161.255.153','207.180.249.242','91.99.78.148']),
 jkc=('fbc0b6db',9771,70015,b'/arcade:1.0.0(JunkcoinCore:4.0.3 compatible)/',0x2020,['mainnet.junk-coin.com','junk-seed.s3na.xyz','jkc-seed.junkiewally.xyz'],['204.12.227.26','3.212.41.153','3.66.245.44','8.218.231.1']))
AN=('pep','doge')   # waehlbar sind nur Ketten, die wir selbst haben oder leihen (Nutzer 2026-12-25); frueher auch flop, shic, lky, jkc
def cb_height(s):
    n=s[0]; return int.from_bytes(s[1:1+n],'little') if 1<=n<=4 else None
def check_aux(h,a,cid):
    """Arbeit und AuxPoW eines Kopfs der Kette cid"""
    tg=target(struct.unpack('<I',h[72:76])[0])
    if a is None: return int.from_bytes(pow_hash(h),'little')<=tg
    cb,b1,i1,b2,i2,par=a; s=cb['vin'][0][2]; p=s.find(fold(dsha(h),b2,i2)[::-1])
    if i1 or p<0 or fold(cb['txid'],b1,0)!=par[36:68] or s.count(MM)>1 or (MM in s and s.find(MM)+4!=p) or (MM not in s and p>20): return False
    size,nonce=struct.unpack('<II',s[p+32:p+40]); return size==1<<len(b2) and i2==slot(nonce,cid,size) and int.from_bytes(pow_hash(par),'little')<=tg
def slot(nonce,cid,size): return (((nonce*1103515245+12345+cid)&0xffffffff)*1103515245+12345&0xffffffff)%size
class Rider:
    KEEP=80
    def __init__(s,key,log):
        m,s.port,s.ver,s.ua,s.cid,seeds,fixed=DEF[key]; s.key,s.log=key,log; s.magic=bytes.fromhex(m); s.lk=threading.RLock(); s.N={}; s.tip=None; s.raw={}; s.h={}; s.ver4=None; s.own={}; s.asked={}; s.tpl=None; s.txt=0; s.pool=Pool(key=='jkc'); s.scr=pay(key); s.rej=0
        A=list(fixed)
        for d in seeds:
            try: A+=[x[4][0] for x in socket.getaddrinfo(d,s.port,socket.AF_INET,socket.SOCK_STREAM)]
            except OSError: pass
        s.peers=[Peer((a,s.port),s.magic,s.ver,0,s.on,lambda:s.height() or 0,s.ua,1) for a in list(dict.fromkeys(A))[:10]]
    def height(s): return s.h.get(s.tip)
    def get(s,p,k):
        n=time.time()
        if k in s.raw or n-s.asked.get(k,0)<10: return
        if len(s.asked)>500: s.asked.clear()
        s.asked[k]=n; p.send('getdata',b'\x01'+struct.pack('<I',(0x60000002 if s.key=='jkc' else 2))+k)
    def one(s,p,k): p.send('getheaders',struct.pack('<I',s.ver)+b'\0'+k)      # ohne Locator: genau dieser Kopf
    def on(s,p,c,d):
        if c in('verack','tx','notfound'): s.pool.on(p,c,d)
        elif c=='inv':
            r=R(d)
            for _ in range(r.cs()):
                t,k=r.u32(),r.take(32)
                if t&0xffff==2: s.get(p,k)
                elif t&0xffff==1: s.pool.inv(p,k)
        elif c=='headers':
            r=R(d)
            for _ in range(r.cs()):
                h,a=read_hdr(r); r.cs(); s.head(p,h,a)
        elif c=='block':
            r=R(d); h,a=read_hdr(r); k=dsha(h)
            if not s.head(p,h,a): return
            j=r.i; n=r.cs(); cb=read_tx(r); s.raw[k]=(h,a,d[:80]+d[j:] if s.key=='jkc' else None,n,cb); q=cb_height(cb['vin'][0][2])
            with s.lk:
                if h[4:36] in s.h and s.h[h[4:36]]+1!=q: s.log(s.key,'Hoehe passt nicht'); return
                s.h[k]=q
                if s.tip is None or q>s.h[s.tip]:
                    r.i=j; s.pool.block(q,[read_tx(r) for _ in range(r.cs())],s.tip in(None,h[4:36]),s.peers); s.tip=k
                for x in [x for x in s.raw if s.h.get(x,0)<q-70]: s.raw.pop(x)
                for x in [x for x in s.h if s.h[x]<q-200]: s.h.pop(x); s.N.pop(x,None)
            s.back(p,k)
        elif c=='getdata':
            r=R(d)
            for _ in range(r.cs()):
                t,k=r.u32(),r.take(32)
                if k in s.own: p.send('block',s.own[k])
        elif c=='reject': s.rej+=1; s.log(s.key,'ABGELEHNT von',p.a[0],d[:60])
    def head(s,p,h,a):
        k=dsha(h)
        if k not in s.N:
            if not check_aux(h,a,s.cid): s.log(s.key,'ungueltiger Kopf von',p.a[0]); return False
            with s.lk:
                tg=target(struct.unpack('<I',h[72:76])[0]); o=sorted(target(struct.unpack('<I',x[72:76])[0]) for x in s.N.values())
                if len(o)>10 and tg>8*o[len(o)//2]: s.log(s.key,'viel zu leichter Kopf von',p.a[0]); return False
                s.N[k]=h
            if a: s.ver4=struct.unpack('<I',h[:4])[0]
        if not any(x[4:36]==k for x in list(s.N.values())): s.get(p,k)      # ein Ende der Kette: den ganzen Block holen
        if s.tip: s.back(p,s.tip)
        return True
    def back(s,p,k):
        """fehlende Vorgaenger einzeln nachholen (hoechstens KEEP)"""
        n=0
        while k in s.N and n<s.KEEP: k=s.N[k][4:36]; n+=1
        if n<s.KEEP: s.one(p,k)
    def has(s,k):
        """liegt der Block k unter den letzten KEEP der Kette?"""
        x=s.tip; n=0
        while x in s.N and n<s.KEEP:
            if x==k: return True
            x=s.N[x][4:36]; n+=1
        return False
    def chain(s,n):
        """die letzten n Koepfe bis zum Tipp, neuester zuerst"""
        o=[]; k=s.tip
        while k in s.N and len(o)<n: o.append(s.N[k]); k=o[-1][4:36]
        return o
    def template(s,now):
        """Der naechste Block (nur Coinbase) auf dem Tipp, oder None. Bleibt, bis sich der Tipp aendert"""
        with s.lk:
            k=s.tip
            if s.tpl and s.tpl['prev']==k and now-s.txt<15: return s.tpl
            c=s.chain(11)
            if len(c)<11 or not s.ver4: return None
            h=s.h[k]+1; (t1,b1),(t0,_)=(struct.unpack('<II',x[68:76]) for x in c[:2]); raw=s.raw.get(k); s.txt=now; txs=s.pool.pick(h,sum(p.up for p in s.peers)) if k else []
            if s.tpl and s.tpl['prev']==k and s.tpl['ids']==[x['txid'] for x in txs]: return s.tpl
        if s.key in('lky','jkc'):
            if h%dict(lky=20,jkc=1440)[s.key]==0: return None      # Anpassungsblock: aussetzen
            bits=b1
        else: d=t1-t0-60; m=max(45,min(90,60+(abs(d)//8)*(1 if d>=0 else -1))); bits=to_bits(min(target(b1)*m//60,target(LIMIT)))
        t=max(int(now),sorted(struct.unpack('<I',x[68:72])[0] for x in c)[5]+1); v=subsidy(s.key,h,k[::-1].hex()); ss=push_h(h)+b'\x04'+os.urandom(4)+TAG
        out=[(v,s.scr)]; ids=[x['txid'] for x in txs]; tail=b''.join(x['raw'] for x in txs); full=None
        if s.key=='jkc':
            if not raw or not raw[2]: return None
            q=read_block(raw[2]); ph=q['txs'][-1]; assert ph['hogex'] and q['mweb']['kernel_mmr']==0 and q['mweb']['body_rest']==b'\0\0\0','Vorgaenger mit MWEB-Transaktionen'
            mw=dict(q['mweb']); mw['height']=h; mwh=mweb_header_bytes(mw); hog=([(ph['txid'],0,b'',ph['vin'][0][3])],[(ph['vout'][0][0],b'\x58\x20'+blake3(mwh))])
            hid=dsha(tx_ser(ph['ver'],*hog)); ids=ids+[hid]; tail+=tx_ser(ph['ver'],*hog,mid=b'\0\x08',end=b'\0')+b'\x01'+mwh+b'\0\0\0'
            assert 365001<=h<1425933; out=[(v-v//5,s.scr),(v//5,bytes.fromhex('a914ea397f71548cc83149ee542322a3bfac33c7cc9987'))]   # Entwicklerfonds, Pflicht
        vin=[(b'\0'*32,0xffffffff,ss,0xffffffff)]
        if any(x['flags']&1 for x in txs): out.append((0,commitment([wtxid(x) for x in txs]+[hid]))); full=tx_ser(1,vin,out,mid=b'\0\1',end=b'\x01\x20'+b'\0'*32)
        cb=tx_ser(1,vin,out); hd=struct.pack('<I',s.ver4)+k+merkle([dsha(cb)]+ids)+struct.pack('<III',t,bits,0)
        s.tpl=dict(prev=k,h=h,hd=hd,id=dsha(hd),body=cs(1+len(ids))+(full or cb)+tail,tg=target(bits),v=v,ids=[x['txid'] for x in txs],n=len(txs)); return s.tpl
SIZE=32
def tree(leaves):
    """{ketten-nummer: hash} -> Wurzel, {ketten-nummer: (Zweig, Platz)}"""
    pl={c:slot(0,c,SIZE) for c in leaves}; assert len(set(pl.values()))==len(pl),'zwei Ketten auf einem Platz'
    l=[b'\0'*32]*SIZE
    for c,x in leaves.items(): l[pl[c]]=x
    br={c:[] for c in leaves}; lv=0
    while len(l)>1:
        for c in leaves: br[c].append(l[(pl[c]>>lv)^1])
        l=[dsha(l[i]+l[i+1]) for i in range(0,len(l),2)]; lv+=1
    return l[0],{c:(br[c],pl[c]) for c in leaves}
