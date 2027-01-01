"""Hauptziel Kotia: geminte Bloecke zwischen den gestakten (Kotia 1.1.0, powpos2027; die Regeln stehen in chaind/chains/kot).
- Scrypt zaehlt wieder, sobald die mittlere Zeit der letzten 11 Bloecke REACT erreicht hat. Die Version traegt dann Bit 27.
- Schwierigkeit: aus den letzten zwei GEMINTEN Bloecken; die gestakten zaehlen dafuer nicht.
- 100 KOT + Gebuehren, ausgezahlt auf den Schluessel, mit dem die Box stakt. Keine Block-Signatur (leer).
- Jede Transaktion traegt ihre Zeit: keine nach dem Block, keine vor dem Coin, den sie ausgibt.
- Der fertige Block geht an unseren eigenen Knoten (Kopf anbieten, er holt den Block), der ihn prueft und verteilt."""
import os,time,threading,struct
from lib import *; from net import Peer; from gpu import Gpu; from pay import pay; from stand import hx,save,found,write,gone
N=dict(node=('127.0.0.1',46174),magic='3db58000',pow_end=1_000_000,react=1_798_761_660,version=0x28000000,before=((999_999,1717185620,0x1c044523),(999_997,1717185555,None)),limit=0x1e0fffff,retarget=True)
BIT=1<<27; REWARD=100*10**8; AHEAD=15
def read_tx(r):
    """wie ltcblk.read_tx, mit der Zeit hinter der Version"""
    a=r.i; v,t=r.u32(),r.u32(); n=r.cs(); fl=0
    if n==0: fl=r.u8(); n=r.cs(); assert fl==1,'Merkmal'
    vin=[(r.take(32),r.u32(),r.take(r.cs()),r.u32()) for _ in range(n)]; vout=[(r.i64(),r.take(r.cs())) for _ in range(r.cs())]
    wit=[[r.take(r.cs()) for _ in range(r.cs())] for _ in vin] if fl else []; lock=r.u32()
    return dict(ver=v,time=t,flags=fl,vin=vin,vout=vout,wit=wit,hogex=False,lock=lock,raw=r.b[a:r.i],txid=dsha(ser(v,t,vin,vout,lock)))
def ser(v,t,vin,vout,lock=0): return tx_ser(v,vin,vout,lock,mid=struct.pack('<I',t))
def next_bits(last_time,bits,prev_time):
    """CalculateNextTargetRequired: Abstand 120 s, Spanne 600 s, der Abstand zaehlt hoechstens 20 min"""
    if not N['retarget']: return bits
    d=last_time-prev_time; d=120 if d<0 else min(d,1200); x=target(bits)*(4*120+2*d)//(6*120); lim=(1<<236)-1
    return to_bits(x if 0<x<=lim else lim)
def coinbase(height,t,value,scr,extra): return ser(1,t,[(b'\0'*32,0xffffffff,push_h(height)+extra,0)],[(value,scr)])
def block(prev,height,t,bits,scr,extra,txs,version=None):
    """-> Kopf76, Rumpf. prev = Hash des Vorgaengers (interne Bytefolge)"""
    cb=coinbase(height,t,REWARD+sum(x['fee'] for x in txs),scr,extra); assert len(push_h(height)+extra)<=100
    hd=struct.pack('<I',N['version'] if version is None else version)+prev+merkle([dsha(cb)]+[x['txid'] for x in txs])+struct.pack('<II',t,bits)
    return hd,cs(1+len(txs))+cb+b''.join(x['raw'] for x in txs)+b'\0'
def check(raw,prev,height,ptime,bits,fees):
    """der fertige Block noch einmal von vorn gelesen; wirft, was nicht stimmt"""
    r=R(raw); h=r.take(80); txs=[read_tx(r) for _ in range(r.cs())]; assert r.take(1)==b'\0' and r.i==len(raw),'Ende'
    v,t,b=struct.unpack('<I',h[:4])[0],*struct.unpack('<II',h[68:76]); cb=txs[0]
    assert v==N['version'] and h[4:36]==prev and b==bits and merkle([x['txid'] for x in txs])==h[36:68],'Kopf'
    assert ptime<t<=time.time()+AHEAD and cb['time']<=t<=cb['time']+15 and all(x['time']<=t for x in txs),'Zeit'
    assert cb['vin'][0][:2]==(b'\0'*32,0xffffffff) and cb['vin'][0][2].startswith(push_h(height)) and sum(v for v,_ in cb['vout'])==REWARD+fees,'Coinbase'
    assert int.from_bytes(pow_hash(h),'little')<=target(bits),'Arbeit'
    return dsha(h)
SEEN={}
def waiting():
    """die wartenden Transaktionen unseres Knotens (dort geprueft), mit Gebuehr und der Zeit ihrer Coins"""
    ids=rpc('getrawmempool')
    for t in set(SEEN)-set(ids): del SEEN[t]
    for t in ids:
        if t in SEEN: continue
        try:
            r=rpc('getrawtransaction',t); x=read_tx(R(bytes.fromhex(r if isinstance(r,str) else r['hex']))); assert x['txid'][::-1].hex()==t
            x['fee']=round(rpc('getmempoolentry',t)['fee']*1e8); x['coins']=0
            for p in {i[0] for i in x['vin']}: q=rpc('getrawtransaction',p[::-1].hex()); x['coins']=max(x['coins'],struct.unpack('<I',bytes.fromhex((q if isinstance(q,str) else q['hex'])[8:16]))[0])
            SEEN[t]=x
        except (RuntimeError,AssertionError,KeyError,TypeError): continue
    return {SEEN[t]['txid']:SEEN[t] for t in ids if t in SEEN},{bytes.fromhex(t)[::-1] for t in ids}
def pick(P,ids,height,t):
    """was in den Block zur Zeit t darf, Eltern vor Kindern; ids = alle, die warten (auch ungelesene)"""
    P={k:x for k,x in P.items() if x['time']<=t and x['coins']<=x['time'] and not x['flags']}      # Witness erst, wenn SegWit an ist und die Coinbase ihn nennt
    while 1:       # ohne seine Eltern kommt keiner mit
        out=[k for k,x in P.items() if any(i[0] in ids and i[0] not in P for i in x['vin'])]
        if not out: break
        for k in out: del P[k]
    return choose(P,height,400000,rel=False)      # Signatur-Grenze: choose bleibt unter 60000 von 79000; Q-Eingaenge (100 je Stueck, ueber 3000 Bytes) passen hoechstens 130 hinein
class Mined:
    """die letzten zwei geminten Bloecke unter der Spitze, der neueste zuerst: [(Hoehe, Zeit, Bits)]"""
    def __init__(s): s.at=None; s.two=[]
    def __call__(s,tip):
        new=[]; h=tip
        while len(new)<2:
            if s.at and (h['height'],h['hash'])==s.at: new+=s.two; break
            if h['height']<=N['pow_end'] or h['time']<N['react']: new+=[x for x in N['before']]; break
            p=rpc('getblockheader',h['previousblockhash'])
            if h['version']&BIT and p['mediantime']>=N['react']: new.append((h['height'],h['time'],int(h['bits'],16)))
            h=p
        s.at=(tip['height'],tip['hash']); s.two=new[:2]; return s.two
class Node:
    """unser eigener Knoten ueber P2P: ihm wird der Kopf gezeigt, er holt den Block, prueft und verteilt ihn"""
    def __init__(s,height): s.own={}; s.new=None; s.p=Peer(N['node'],bytes.fromhex(N['magic']),70013,9,s.on,height,relay=0)
    def head(s,p): p.send('headers',b'\1'+s.own[s.new][:80]+b'\0\0')
    def on(s,p,c,d):
        if c=='verack' and s.new: s.head(p)
        elif c=='getheaders':
            if s.new: s.head(p)
            else: p.send('headers',b'\0')
        elif c=='getdata':
            r=R(d); no=b''; n=0
            for _ in range(r.cs()):
                t,k=r.u32(),r.take(32)
                if t&0xffff==2 and k in s.own: p.send('block',s.own[k])
                else: no+=struct.pack('<I',t)+k; n+=1
            if n: p.send('notfound',cs(n)+no)
        elif c=='reject': print('Kotia-Knoten lehnt ab',d[:60],flush=True)
    def give(s,k,raw,bis=60):
        """-> True, sobald der Knoten den Block in seiner Kette fuehrt"""
        s.own[k]=raw; s.new=k; e=time.time()+bis; n=0
        while time.time()<e:
            if n%10==0: s.head(s.p) if s.p.up else s.p.wake.set()
            n+=1; time.sleep(1)
            try:
                if rpc('getblockheader',hx(k))['confirmations']>0: s.new=None; return True
            except Exception: pass
        s.new=None; return False
def run(log,dry=False):
    scr=pay('kot'); own=found('kot'); gpu=Gpu(); mined=Mined(); start=int(time.time()); S=dict(h=0); node=Node(lambda:S['h'])
    tip=None; cur=None; two=[]; bits=None; P,ids={},set(); last=tpoll=slast=0; beat=time.time()-240; hits=[]; done=None; lastown=None; sent=len(own); inn=None; told=None
    log('Start: Hauptziel kot, eigene bisher',sent,'TROCKEN' if dry else '')
    def give(k,raw,x):
        ok=node.give(k,raw); x['ok']=ok; log('kot',x['h'],x['id'][:16],'liegt in der Kette unseres Knotens' if ok else 'NICHT uebernommen')
    while gpu.alive():
        time.sleep(0.02); now=time.time()
        if now-last>1:
            last=now
            try:
                b=rpc('getbestblockhash')
                if not tip or b!=tip['hash']:
                    t=rpc('getblockheader',b); two=mined(t); tip=t; S['h']=t['height']; bits=next_bits(two[0][1],two[0][2],two[1][1]); tpoll=0
                    log('kot Spitze',t['height'],b[:16],'EIGENER' if bytes.fromhex(b)[::-1] in own else '','| letzter geminter',two[0][0],'| Schwierigkeit %.4g'%(target(0x1d00ffff)/target(bits)))
                if now-tpoll>5: tpoll=now; P,ids=waiting()
            except Exception as e:
                if told!=repr(e): told=repr(e); log('chaind',told)
        if not tip: continue
        on=tip['height']>=N['pow_end'] and tip['mediantime']>=N['react']
        if on and done!=tip['hash']:
            t=max(int(now),tip['time']+1)
            if t<=now+AHEAD:
                txs=pick(P,ids,tip['height']+1,t); key=(tip['hash'],t//30,tuple(x['txid'] for x in txs))
                if cur is None or key!=cur['key']:
                    hd,body=block(bytes.fromhex(tip['hash'])[::-1],tip['height']+1,t,bits,scr,b'\x04'+os.urandom(4)+TAG,txs)
                    cur=dict(key=key,hd=hd,body=body,h=tip['height']+1,prev=tip['hash'],ptime=tip['time'],bits=bits,n=len(txs),fee=sum(x['fee'] for x in txs)); gpu.job(cur)
        for j,nonce in gpu.take():
            h80=j['hd']+struct.pack('<I',nonce); w=int.from_bytes(pow_hash(h80),'little')
            if w>target(LIMIT): log('Treffer haelt der Pruefung nicht stand'); continue
            if w>target(j['bits']) or j['prev']!=tip['hash'] or done==tip['hash']: continue
            raw=h80+j['body']
            try: k=check(raw,bytes.fromhex(j['prev'])[::-1],j['h'],j['ptime'],j['bits'],j['fee'])
            except AssertionError as e: log('eigener Block haelt der Pruefung nicht stand:',repr(e)); continue
            x=dict(chain='kot',h=j['h'],t=int(now),id=hx(k),ok=None); log('TREFFER *** KOTIA %d %s (%d Tx, %.8f KOT)'%(j['h'],hx(k),j['n'],(REWARD+j['fee'])/1e8),'TROCKEN, nicht gesendet' if dry else '')
            done=j['prev']      # auf diese Spitze keinen zweiten
            if dry: continue
            own[k]=raw; sent+=1; lastown=dict(h=j['h'],t=int(now)); hits.append(x); save('kot',j['h'],k,raw); threading.Thread(target=give,args=(k,raw,x),daemon=True).start()
        if now-beat>300:
            beat=now; slast=0; d=0
            for k in list(own):
                try: ok=rpc('getblockheader',hx(k))['confirmations']>0
                except Exception: ok=False
                d+=ok
                for x in hits:
                    if x['id']==hx(k): x['ok']=ok
            inn=[d,sent]; log('STAND kot',tip['height'],'gesendet',sent,'in der Kette',d,'| GPU',gpu.rate,'H/s | im Block',cur['n'] if cur else 0,'Tx | Knoten','ja' if node.p.up else 'nein')
        if now-slast>30:
            slast=now; tg=target(bits)
            try: write(dict(start=start,t=int(now),rate=gpu.rate,won=sent,hits=hits[-10:],riders=[],main=dict(key='kot',h=tip['height'],diff=target(0x1d00ffff)/tg,mean=mean(tg,gpu.rate),tx=cur['n'] if cur else None,mw=None,peers=int(node.p.up),
                sent=sent,inn=inn,last=lastown,lastmined=two[0][0],row=0,state='on' if cur and on else 'rule')))
            except Exception as e: log('status',repr(e))
    log('Miner beendet',gpu.p.returncode); gone()
