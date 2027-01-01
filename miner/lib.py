"""Bloecke bauen und pruefen (Litecoin main und test, tPEP). Der Litecoin-Block traegt in seiner Coinbase die Wurzel der
Mitfahrer (AuxPoW). Dazu die Abfragen an unseren Knoten."""
import sys,os,struct,hashlib,json,base64,urllib.request,urllib.error
sys.path.append('/work/ltcmine')
from ltcblk import dsha,R,cs,read_tx,read_block,merkle,mweb_header_bytes,blake3,pow_hash,target
from addr import script
from mwblk import split_tx,Stage,build
D=os.path.dirname(os.path.abspath(__file__)); W=os.environ.get('MINER_DATA') or D+'/data'; TAG=b'/monOS/'; LIMIT=0x1e0fffff; MM=b'\xfa\xbemm'; TPEP=0x41   # Ketten-Nummer unserer tPEP-Bloecke: das Testnetz schreibt keine vor, 0x3f braucht Pepecoin Mainnet im selben Baum
# Fragen an unseren Knoten ueber seinen Share-Port: ohne Cookie, nur lesen. Nur das Litecoin-Testnetz fragt am Port mit
# Cookie (run.sh legt ihn nach data/), weil die Liste der Peers anders nicht zu haben ist.
PORTS=dict(kot=44884,ltcmain=9334,ltctest=19332); NODE=['ltctest']
def rpc(m,*p):
    hd={}
    if NODE[0]=='ltctest': hd['Authorization']='Basic '+base64.b64encode(open(W+'/cookie').read().strip().encode()).decode()
    try: f=urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:%d/'%PORTS[NODE[0]],json.dumps({'id':1,'method':m,'params':list(p)}).encode(),hd),timeout=20)
    except urllib.error.HTTPError as e:
        if e.code!=500: raise
        f=e      # der Grund steht in der Antwort
    with f: j=json.load(f)
    if j.get('error'): raise RuntimeError(j['error'])
    return j['result']
def push_h(h):
    b=h.to_bytes((h.bit_length()+8)//8,'little'); return bytes([len(b)])+b
def tx_ser(ver,vin,vout,lock=0,mid=b'',end=b''):
    return struct.pack('<I',ver)+mid+cs(len(vin))+b''.join(a+struct.pack('<I',b)+cs(len(c))+c+struct.pack('<I',d) for a,b,c,d in vin)+cs(len(vout))+b''.join(struct.pack('<q',v)+cs(len(s))+s for v,s in vout)+end+struct.pack('<I',lock)
def branch(ids):
    """Merkle-Zweig der ersten Transaktion"""
    l=list(ids); out=[]
    while len(l)>1:
        if len(l)&1: l.append(l[-1])
        out.append(l[1]); l=[dsha(l[i]+l[i+1]) for i in range(0,len(l),2)]
    return out
wtxid=lambda t:dsha(t['raw']) if t['flags']&1 and not t['hogex'] else t['txid']
commitment=lambda w:b'\x6a\x24\xaa\x21\xa9\xed'+dsha(merkle([b'\0'*32]+w)+b'\0'*32)
SIG={0xac:1,0xad:1,0xba:1,0xae:20,0xaf:20}
def ops(b):
    """Signatur-Pruefungen in einem Skript, Befehl fuer Befehl wie Core (GetSigOpCount); Daten zaehlen nicht"""
    i=n=0
    while i<len(b):
        c=b[i]; i+=1
        if 0<c<76: i+=c
        elif 76<=c<=78:
            k=1<<c-76
            if i+k>len(b): break
            i+=k+int.from_bytes(b[i:i+k],'little')
        elif c!=0xba: n+=SIG.get(c,0)
    return n
def last(b):
    """letzter Daten-Schub eines Eingangs-Skripts (bei P2SH das eigentliche Skript)"""
    i=0; d=b''
    while i<len(b):
        c=b[i]; i+=1; k=c if c<76 else 0
        if 76<=c<=78: w=1<<c-76; k=int.from_bytes(b[i:i+w],'little'); i+=w
        d=b[i:i+k]; i+=k
    return d
def sigcost(x):
    """obere Grenze der Kosten im Block (GetTransactionSigOpCost): normale Skripte und P2SH x 4, Witness x 1, Taproot 0"""
    n=4*sum(ops(c) for _,c in x['vout'])+4*sum(ops(i[2])+ops(last(i[2])) for i in x['vin']) if not x.get('only') else 0
    for w in x['wit']:
        if w and w[-1][:1]!=b'\x50' and not(len(w[-1])>=33 and w[-1][0]&0xfe==0xc0 and len(w[-1])%32==1): n+=1 if len(w)==2 and len(w[1])==33 else ops(w[-1])
    return n+4*sum(ops(c) for k in (x.get('mw') or {'K':[]})['K'] for _,c in k['po'])
def choose(P,height,maxw,stage=None,rel=True):
    """Eltern vor Kindern, ohne Konflikte; ausgelassen: relative Sperren (rel; Kotia hat keine), Sperren nach Uhrzeit. stage (mwblk):
    welche mit MWEB-Teil passen"""
    out=[]; done=set(); spent=set(); W=S=0; more=True
    while more:
        more=False
        for k,x in sorted(P.items(),key=lambda kv:-kv[1].get('fee',0)/len(kv[1]['raw'])):
            if k in done or any(i[0] in P and i[0] not in done for i in x['vin']): continue
            mw=x.get('mw')
            if (x['flags']&~1 or any(s[:2]==b'\x59\x20' for _,s in x['vout'])) and not mw or any(s[:2]==b'\x58\x20' for _,s in x['vout']): continue
            if rel and x['ver']>=2 and any(not i[3]>>31 for i in x['vin']): continue
            if x['lock'] and not all(i[3]==0xffffffff for i in x['vin']) and x['lock']>=min(height,500000000): continue
            s=sigcost(x)
            if W+len(x['raw'])>maxw or S+s>60000 or any(i[:2] in spent for i in x['vin']): continue
            if mw and not(stage and stage.take(x)): continue
            W+=len(x['raw']); S+=s; done.add(k); spent|={i[:2] for i in x['vin']}; out.append(x); more=True; break
    return out
SEEN={}
def ltc_txs(height,st=None):
    """aus chainds Mempool (dort schon geprueft); st = MWEB-Stand auf der Spitze, ohne ihn bleiben MWEB-Transaktionen liegen"""
    P={}; m=rpc('getrawmempool')
    for t in set(SEEN)-set(m): del SEEN[t]
    for t in m:
        if t not in SEEN:
            try:
                r=rpc('getrawtransaction',t); x=split_tx(bytes.fromhex(r if isinstance(r,str) else r['hex']))
                x['fee']=round(rpc('getmempoolentry',t)['fee']*1e8); assert x['txid'][::-1].hex()==t and (not x.get('only') or x['fee']==x['mw']['fee']); SEEN[t]=x
            except (RuntimeError,AssertionError,KeyError,TypeError): continue
        P[SEEN[t]['txid']]=SEEN[t]
    return choose(P,height,400000,Stage(st,height))
def ltc_block(prev_raw,height,ntime,scr,extra,aux,txs,size=1,st=None,bits=LIMIT):
    """-> Kopf76, Rumpf, Coinbase ohne Witness, Merkle-Zweig. aux = Wurzel der Mitfahrer (interne Bytefolge), None: keiner faehrt mit"""
    prev=read_block(prev_raw); ph=prev['txs'][-1]; assert ph['hogex'] and prev['mweb'],'Vorgaenger ohne MWEB'
    mwh,mwb,pin,pout,chg=build(prev['mweb'],st,height,txs); fee=sum(x['fee'] for x in txs); txs=[x for x in txs if not x.get('only')]
    hog=([(ph['txid'],0,b'',ph['vin'][0][3])]+pin,[(ph['vout'][0][0]+chg,b'\x58\x20'+blake3(mwh))]+pout)
    hb=tx_ser(ph['ver'],*hog); hf=tx_ser(ph['ver'],*hog,mid=b'\0\x08',end=b'\0'); hid=dsha(hb)
    ss=push_h(height)+(MM+aux[::-1]+struct.pack('<II',size,0) if aux else b'\x04')+extra+TAG; assert len(ss)<=100
    out=[((50*10**8>>height//840000)+fee,scr)]
    if txs: out.append((0,commitment([wtxid(x) for x in txs]+[hid])))
    vin=[(b'\0'*32,0xffffffff,ss,0xffffffff)]; cb=tx_ser(2,vin,out); full=tx_ser(2,vin,out,mid=b'\0\1',end=b'\x01\x20'+b'\0'*32) if txs else cb
    ids=[dsha(cb)]+[x['txid'] for x in txs]+[hid]
    hd=struct.pack('<I',0x20000000)+dsha(prev_raw[:80])+merkle(ids)+struct.pack('<II',ntime,bits)
    return hd,cs(len(ids))+full+b''.join(x['raw'] for x in txs)+hf+b'\x01'+mwh+mwb,cb,branch(ids)
def bare_parent(prev,scr,ntime,extra,aux,size):
    """Traegerkopf ohne gueltigen tLTC-Block (tLTC setzt aus): die Mitfahrer pruefen nur Coinbase, Zweig und Arbeit"""
    cb=tx_ser(2,[(b'\0'*32,0xffffffff,MM+aux[::-1]+struct.pack('<II',size,0)+extra+TAG,0xffffffff)],[(0,scr)])
    return struct.pack('<I',0x20000000)+prev+dsha(cb)+struct.pack('<II',ntime,LIMIT),b'',cb,[]
def ltc_bits(height,prev,at):
    """Schwierigkeit des Blocks height auf Litecoin main (CalculateNextWorkRequired): alle 2016 Bloecke neu, Ziel 3,5 Tage.
    prev = Kopf des Vorgaengers wie ihn der Knoten nennt, at(hoehe) = ein frueherer Kopf"""
    b=int(prev['bits'],16)
    if height%2016: return b
    t=302400; d=max(t//4,min(t*4,prev['time']-at(height-2017)['time'])); x=target(b); sh=1 if x.bit_length()>235 else 0
    return to_bits(min((x>>sh)*d//t<<sh,target(0x1e0fffff)))
work=lambda tg:(1<<256)//(tg+1)
def mean(tg,rate):
    """mittlere Zeit bis zu einem Treffer in Sekunden, None solange die Geschwindigkeit unbekannt ist"""
    return work(tg)//rate if rate else None
# ---- tPEP ----
def to_bits(t):
    n=(t.bit_length()+7)//8; m=t>>8*(n-3) if n>3 else t<<8*(3-n)
    if m&0x800000: m>>=8; n+=1
    return n<<24|m
def pep_bits(ptime,pbits,gtime,t):
    if t>ptime+120: return LIMIT
    d=ptime-gtime-60; m=60+(abs(d)//8)*(1 if d>=0 else -1); m=max(45,min(90,m))
    return to_bits(min(target(pbits)*m//60,target(LIMIT)))
def pep_block(prev,height,ntime,bits,scr,extra,txs):
    """-> Kopf80 (Version mit AuxPoW-Bit, Kette 0x3f), Transaktionsteil. Gebuehren bleiben liegen (ohne Knoten nicht pruefbar)"""
    ss=push_h(height)+bytes([len(extra)])+extra+TAG; cb=tx_ser(1,[(b'\0'*32,0xffffffff,ss,0xffffffff)],[(10000*10**8,scr)])
    return struct.pack('<I',TPEP<<16|0x104)+prev+merkle([dsha(cb)]+[x['txid'] for x in txs])+struct.pack('<III',ntime,bits,0),cs(1+len(txs))+cb+b''.join(x['raw'] for x in txs)
def aux_ser(cb,br,parent80,cbr=(),idx=0): return cb+b'\0'*32+cs(len(br))+b''.join(br)+b'\0'*4+cs(len(cbr))+b''.join(cbr)+struct.pack('<I',idx)+parent80
def read_aux(r):
    cb=read_tx(r); r.take(32); b1=[r.take(32) for _ in range(r.cs())]; i1=r.u32(); b2=[r.take(32) for _ in range(r.cs())]; i2=r.u32(); return cb,b1,i1,b2,i2,r.take(80)
def read_hdr(r):
    h=r.take(80); return h,read_aux(r) if h[1]&1 else None
def fold(h,br,i):
    for b in br: h=dsha(b+h) if i&1 else dsha(h+b); i>>=1
    return h
def check_pep(h,a):
    """Arbeit und AuxPoW eines tPEP-Kopfs"""
    tg=target(struct.unpack('<I',h[72:76])[0])
    if a is None: return int.from_bytes(pow_hash(h),'little')<=tg
    cb,b1,i1,b2,i2,par=a; s=cb['vin'][0][2]; root=fold(dsha(h),b2,i2)[::-1]; p=s.find(root)
    if i1 or p<0 or fold(cb['txid'],b1,0)!=par[36:68]: return False
    if s.count(MM)>1 or (MM in s and s.find(MM)+4!=p) or (MM not in s and p>20): return False
    size,nonce=struct.unpack('<II',s[p+32:p+40]); x=(nonce*1103515245+12345+(struct.unpack('<I',h[:4])[0]>>16))&0xffffffff; x=(x*1103515245+12345)&0xffffffff
    return size==1<<len(b2) and i2==x%size and int.from_bytes(pow_hash(par),'little')<=tg
def check_ltc(raw):
    b=read_block(raw); t=b['txs']; c=[s for _,s in t[0]['vout'] if s[:6]==b'\x6a\x24\xaa\x21\xa9\xed']
    return merkle([x['txid'] for x in t])==raw[36:68] and t[-1]['vout'][0][1][2:]==b['mweb']['hash'] and (not c or c[-1][:38]==commitment([wtxid(x) for x in t[1:]])),len(t),bool(c)
