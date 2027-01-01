"""Mitfahrer Pepecoin Testnet: Kopfbaum direkt von den Peers (meiste Arbeit gewinnt), eigene Bloecke, Transaktionen eines Peers.
Ehrliche Uhrzeit, ein Treffer geht sofort hinaus. Nach aussen dieselben Griffe wie riders.Rider: template, height, own, peers."""
import time,struct,threading,os
from lib import *; from net import Peer; from stand import hx,found; import probe_net
class TPep:
    key='tpep'; cid=TPEP
    def __init__(s,log,scr):
        s.log,s.scr=log,scr; s.lk=threading.RLock(); s.N={}; s.pool={}; s.src=None; s.own=found('tpep'); s.sent=len(s.own); s.last=None; s.inn=None; s.tpl=None; s.apart=0; s.snap=0
        L=probe_net.tail(1200)
        for i,(q,h,a) in enumerate(L):
            t,b=struct.unpack('<II',h[68:76])
            if i<2: s.N[dsha(h)]=dict(p=h[4:36],h=q,t=t,b=b,w=i)
            else: assert s.put(h,a,'Start')
        s.tip=max(s.N,key=lambda k:s.N[k]['w']); log('tPEP',s.height())
        s.peers=[Peer(a,probe_net.M,70016,0,s.on,lambda:s.height()) for a in probe_net.ADDR]
    def height(s): return s.N[s.tip]['h']
    def put(s,h,a,src):
        k=dsha(h); p=h[4:36]; N=s.N
        if k in N: return True
        if p not in N: return False
        t,b=struct.unpack('<II',h[68:76]); o=N[p]
        if not check_pep(h,a) or pep_bits(o['t'],o['b'],N[o['p']]['t'] if o['p'] in N else 0,t)!=b: s.log('tPEP: ungueltiger Kopf von',src); return True
        N[k]=dict(p=p,h=o['h']+1,t=t,b=b,w=o['w']+(1<<256)//(target(b)+1)); return True
    def locator(s):
        k=s.tip; o=[]; n=1
        while k in s.N and len(o)<30:
            o.append(k)
            for _ in range(n):
                if k in s.N: k=s.N[k]['p']
            if len(o)>8: n*=2
        return cs(len(o))+b''.join(o)
    def ask(s,p): p.send('getheaders',struct.pack('<I',70016)+s.locator()+b'\0'*32)
    def snapshot(s,p): s.src=p; s.pool.clear(); p.send('mempool')
    def on(s,p,c,d):
        N=s.N
        if c=='verack': s.ask(p)
        elif c=='inv':
            r=R(d); v=[(r.u32(),r.take(32)) for _ in range(r.cs())]
            if any(t==2 and k not in N for t,k in v): s.ask(p)
            if p is s.src:
                w=[k for t,k in v if t==1 and k not in s.pool][:2000]
                if w: p.send('getdata',cs(len(w))+b''.join(struct.pack('<I',1)+k for k in w))
        elif c=='tx' and p is s.src:
            x=read_tx(R(d))
            with s.lk: s.pool[x['txid']]=x
        elif c=='getheaders':
            # ein Peer kennt den Vorgaenger eines angekuendigten Blocks nicht: unseren Zweig ab seinem Locator liefern
            r=R(d); r.u32(); loc={r.take(32) for _ in range(r.cs())}; out=[]
            with s.lk:
                g=s.tip
                while g in N and g not in loc and len(out)<2000: out.append(g); g=N[g]['p']
            if g in loc and out and all(k in s.own for k in out): p.send('headers',cs(len(out))+b''.join(s.hdr_aux(k)+b'\0' for k in reversed(out)))
        elif c=='headers':
            r=R(d); n=r.cs()
            if n==0: p.head=s.tip   # Antwort auf unseren Locator ohne Neues: er fuehrt unsere Spitze
            with s.lk:
                for _ in range(n):
                    h,a=read_hdr(r); r.cs()
                    if not s.put(h,a,p.a[0]): s.ask(p); break
                    k=dsha(h); p.head=k
                    if k in N and N[k]['w']>N[s.tip]['w']:
                        s.tip=k; s.log('tPEP Tipp',N[k]['h'],hx(k)[:16],'von',p.a[0],'EIGENER' if k in s.own else ''); s.snapshot(p)
            if n>=2000: s.ask(p)
        elif c=='getdata':
            r=R(d)
            for _ in range(r.cs()):
                t,k=r.u32(),r.take(32)
                if k in s.own: p.send('block',s.own[k])
        elif c=='reject': s.log('tPEP ABGELEHNT von',p.a[0],d[:60])
    def hdr_aux(s,k):
        """Kopf + AuxPoW eines eigenen Blocks, wie er in einer headers-Nachricht steht"""
        r=R(s.own[k]); read_hdr(r); return s.own[k][:r.i]
    def template(s,now):
        """der naechste Block; derselbe wie zuletzt, solange sich Spitze, Schwierigkeit und Transaktionen nicht aendern"""
        if now-s.snap>1 and (not s.pool or now-s.snap>60):
            s.snap=now; q=next((p for p in s.peers if p.up and getattr(p,'head',s.tip)==s.tip),None)
            if q and s.src is not q: s.snapshot(q)
        with s.lk:
            k=s.tip; n=s.N[k]; txs=choose(dict(s.pool),n['h']+1,200000); g=k; ts=[]
            for _ in range(11): ts.append(s.N[g]['t']); g=s.N[g]['p']
            t=max(int(now),sorted(ts)[5]+1); b=pep_bits(n['t'],n['b'],s.N[n['p']]['t'],t)
        key=(k,b,tuple(x['txid'] for x in txs))
        if not s.tpl or s.tpl['key']!=key: hd,body=pep_block(k,n['h']+1,t,b,s.scr,os.urandom(4),txs); s.tpl=dict(key=key,prev=k,h=n['h']+1,hd=hd,id=dsha(hd),body=body,tg=target(b),n=len(txs))
        return s.tpl
    def good(s,x): return x['prev']==s.tip
    def send(s,x,raw,dry=False):
        """ein Treffer: nachpruefen, selbst darauf weiterbauen, verteilen -> an wie viele Peers"""
        r=R(raw); h,a=read_hdr(r); assert check_pep(h,a); k=x['id']
        if dry: return 0
        s.own[k]=raw
        # Ungefragt gesendete Bloecke verwirft ein Knoten, wenn sie keine Mehrarbeit bringen (verlorenes Rennen) oder ihm der
        # Vorgaenger fehlt. Darum zusaetzlich der Kopf: dann fragt er nach (getheaders/getdata) und holt den ganzen Zweig.
        m=sum(p.up and p.send('block',raw) and p.send('headers',b'\1'+s.hdr_aux(k)+b'\0') for p in s.peers)
        s.sent+=1; s.last=dict(h=x['h'],t=int(time.time()))
        with s.lk:
            s.put(h,a,'uns')
            if k in s.N: s.tip=k; s.pool.clear(); s.src=None
        return m
    def beat(s,now):
        """alle 5 min: wie viele der eigenen liegen in der Kette (soweit wir zurueckschauen)? Fuehren die Peers unsere Spitze? Folgt uns 15 min keiner, folgen wir dem Netz"""
        N=s.N; c=0
        with s.lk:
            g=s.tip
            while g in N: c+=g in s.own; g=N[g]['p']
            s.inn=[c,sum(k in N for k in s.own)]; anc=set(); g=s.tip
            while g in N and len(anc)<3000: anc.add(g); g=N[g]['p']
            ups=[p for p in s.peers if p.up and getattr(p,'head',None) in N]; off=[p for p in ups if p.head not in anc]
            if ups and len(off)==len(ups):
                s.apart=s.apart or now
                if now-s.apart>=900:
                    k=max((p.head for p in off),key=lambda x:N[x]['w']); s.tip=k; s.pool.clear(); s.src=None; s.apart=0
                    s.log('tPEP: kein Peer folgt unserem Zweig seit 15 min, wir folgen dem Netz bei',N[k]['h'],hx(k)[:16])
            else: s.apart=0
        for p in s.peers: p.up and s.ask(p)
