"""Unbestaetigte Transaktionen einer Mitfahrer-Kette. Genommen wird nur, was zwei Peers fuehren, was kein Block schon enthaelt
oder anders ausgibt, und dessen Eltern bestaetigt oder vorher im selben Block sind. Gebuehren bleiben liegen (Eingangswerte unbekannt)."""
import time,struct,threading
from lib import R,cs,read_tx,sigcost
class Pool:
    def __init__(s,probe): s.probe=probe; s.ty=0x40000001 if probe else 1; s.lk=threading.RLock(); s.clear()
    def clear(s): s.tx={}; s.who={}; s.asked={}; s.conf={}; s.spent={}; s.old=set(); s.at=time.time()+25
    def want(s,p,ks):
        n=time.time(); ks=[k for k in ks if n-s.asked.get(k,0)>30]
        for k in ks: s.asked[k]=n
        for i in range(0,len(ks),500): w=ks[i:i+500]; p.send('getdata',cs(len(w))+b''.join(struct.pack('<I',s.ty)+k for k in w))
    def inv(s,p,k):
        with s.lk:
            if k in s.conf: return
            s.who.setdefault(k,set()).add(p.a[0])
            if k not in s.tx and len(s.tx)<1500: s.want(p,[k])
    def on(s,p,c,d):
        if c=='verack':
            if getattr(p,'srv',0)&4: p.send('mempool')
        elif c=='notfound':
            r=R(d)
            with s.lk: s.old|={(r.u32(),r.take(32))[1] for _ in range(r.cs())}     # nur bei JKC gefragt: Eltern, die kein Mempool mehr fuehrt
        else:
            r=R(d); x=read_tx(r); k=x['txid']
            if r.i!=len(d): return
            x['s']=sigcost(x)
            with s.lk:
                if k in s.conf: return
                s.tx[k]=x; s.who.setdefault(k,set())
                if s.probe: s.want(p,list({i[0] for i in x['vin']}-set(s.tx)-set(s.conf)-s.old))
    def block(s,h,txs,next_,peers):
        with s.lk:
            if not next_:
                s.clear()      # Umbau oder Luecke: von vorn
                for p in peers: p.up and s.on(p,'verack',b'')
            for x in txs:
                s.conf[x['txid']]=h; s.who.pop(x['txid'],None); s.tx.pop(x['txid'],None)
                for i in x['vin']: s.spent[i[:2]]=h
            for k in [k for k,x in s.tx.items() if any(i[:2] in s.spent for i in x['vin'])]: s.tx.pop(k)
            for m in(s.conf,s.spent):
                for k in [k for k,q in m.items() if q<h-100]: del m[k]
            if len(s.asked)>20000: s.asked.clear()
    def pick(s,height,up):
        with s.lk:
            if time.time()<s.at: return []
            need=2 if up>1 else 1; out=[]; done=set(); spent=set(); W=S=0; todo=[]
            for k,x in s.tx.items():
                if len(s.who.get(k,()))<need or x['flags']&~(1 if s.probe else 0) or x['hogex'] or any(i[:2] in s.spent for i in x['vin']): continue
                if s.probe and any(q[:2] in(b'\x58\x20',b'\x59\x20') for _,q in x['vout']): continue          # MWEB
                if x['ver']>=2 and any(not i[3]>>31 for i in x['vin']): continue
                if x['lock'] and not all(i[3]==0xffffffff for i in x['vin']) and x['lock']>=min(height,500000000): continue
                todo.append((k,x))
            while 1:
                rest=[]
                for k,x in todo:
                    E={i[0] for i in x['vin']}-done
                    if any((e in s.who and e not in s.conf) or (s.probe and e not in s.conf and e not in s.old) for e in E): rest.append((k,x)); continue
                    if any(i[:2] in spent for i in x['vin']) or W+len(x['raw'])>300000 or S+x['s']>40000: continue
                    W+=len(x['raw']); S+=x['s']; done.add(k); spent|={i[:2] for i in x['vin']}; out.append(x)
                if len(rest)==len(todo): return out
                todo=rest
