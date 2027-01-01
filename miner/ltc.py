"""Hauptziel Litecoin, Testnet oder main; im selben Hash fahren die gewaehlten Ketten mit (AuxPoW).
Testnet: Zeit = Vorgaenger + 301 s (Mindestschwierigkeit), ein Treffer liegt bereit, bis seine Zeit <= jetzt + 2 h ist; verteilt
         wird er an viele Peers, weil im Rennen die Sekunde zaehlt.
main:    ehrliche Uhrzeit, echte Schwierigkeit; ein Treffer geht an unseren eigenen Knoten, der ihn prueft und verteilt.
Stand, Transaktionen und MWEB kommen von chaind."""
import os,time,threading,struct
from lib import *; from net import Peer; from riders import Rider,tree,SIZE; from pay import pay; from gpu import Gpu; from stand import hx,save,found,write,gone; import mwblk
FORE=['142.132.147.162:19335','167.172.77.184:19335','94.156.189.23:19335','85.122.129.66:19335','148.113.49.162:19335']
class Chain:
    """die Hauptkette: Spitze laut chaind, naechster Block, Verteilen"""
    def __init__(s,key,log,dry=False,peers=True):
        s.key,s.log,s.dry,s.real=key,log,dry,key=='ltcmain'; s.scr=pay(key); s.name='ltcmain' if s.real else 'tltc'; s.own=found(s.name); s.sent=len(s.own); s.last=None; s.inn=None
        s.tip=dict(hash=None,h=0,t=0,raw=None); s.seenlast=None; s.pend=None; s.st=None; s.why=None; s.okay=None; s.peers=[]
        if not peers: return
        if s.real: A,magic=['127.0.0.1:9333'],'fbc0b6db'
        else:
            A,magic=list(FORE),'fdd2c8f1'
            try: A+=[p['addr'] for p in rpc('getpeerinfo') if not p['inbound'] and '[' not in p['addr']]
            except Exception as e: log('getpeerinfo',e)
        s.peers=[Peer((a.rsplit(':',1)[0],int(a.rsplit(':',1)[1])),bytes.fromhex(magic),70017,(9 if s.real else 8)|1<<24,s.on,lambda:s.tip['h']) for a in dict.fromkeys(A)]
    # ---- Peers
    def deliver(s,p):
        q=s.pend
        if q and time.time()<q['bis'] and p.__dict__.setdefault('seen',{}).get(q['prev'])!=q['k']:
            if s.real: p.send('headers',b'\1'+q['raw'][:80]+b'\0'); q['an'].add(p.a[0]); return     # unser Knoten holt ihn daraufhin selbst (getdata)
            if p.send('block',q['raw']): q['an'].add(p.a[0])
            p.send('getheaders',struct.pack('<I',70017)+b'\1'+bytes.fromhex(q['prev'])[::-1]+b'\0'*32)
    def on(s,p,c,d):
        if c=='verack': s.deliver(p)     # volle Knoten trennen uns nach Sekunden: sofort abgeben
        elif c=='headers':
            r=R(d)
            for _ in range(r.cs()): h=r.take(80); r.cs(); p.__dict__.setdefault('seen',{})[hx(h[4:36])]=hx(dsha(h))
        elif c=='getheaders' and s.real: p.send('headers',b'\0')
        elif c=='getdata':
            r=R(d)
            for _ in range(r.cs()):
                t,k=r.u32(),r.take(32)
                if t&0xffff==2 and k in s.own: p.send('block',s.own[k])
        elif c=='reject': s.log(s.name,'ABGELEHNT von',p.a[0],d[:60])
    def release(s,raw,prev,h):
        k=hx(dsha(raw[:80])); q=s.pend=dict(raw=raw,prev=prev,k=k,an=set(),bis=time.time()+100); s.log(s.name,'GESENDET',h,k[:16])
        for w in (3,7,10,20,20,30):
            for p in s.peers: s.deliver(p) if p.up else p.wake.set()
            time.sleep(w)
            if s.real:
                try: ok=rpc('getblockheader',k)['confirmations']>0
                except Exception: ok=False
                if ok: s.log(s.name,h,k[:16],'liegt in der Kette unseres Knotens'); return
                continue
            v=[getattr(p,'seen',{}).get(prev) for p in s.peers]
            if v.count(k)>=4 or s.pend is not q: break
        if s.real: s.log(s.name,h,k[:16],'NICHT uebernommen'); return
        s.log(s.name,h,'abgegeben an',len(q['an']),'Peers; fuehren ihn',v.count(k),'anderen',sum(x not in(None,k) for x in v),'keine Antwort',v.count(None))
    # ---- Stand
    def poll(s):
        b=rpc('getbestblockhash')
        if b==s.tip['hash'] or b==s.seenlast: return
        h=rpc('getblockheader',b); s.seenlast=b
        if h['height']<s.tip['h'] and not s.real: return     # chaind hat unseren Block noch nicht
        bits=ltc_bits(h['height']+1,h,lambda n:rpc('getblockheader',rpc('getblockhash',n))) if s.real else LIMIT
        s.tip=dict(raw=bytes.fromhex(rpc('getblock',b,0)),hash=b,h=h['height'],t=h['time'],mtp=h['mediantime'],bits=bits)
        s.log(s.name,'Tipp',h['height'],b[:16],'Zeit +%d s'%(h['time']-time.time()),'EIGENER' if bytes.fromhex(b)[::-1] in s.own else '')
    def row(s):
        k=bytes.fromhex(s.tip['hash'])[::-1]; n=0
        while k in s.own and n<1000: n+=1; k=s.own[k][4:36]
        return n
    def mwstate(s):
        """alle MWEB-Ausgaenge nach der Spitze: aus dem letzten Stand weitergerechnet, sonst aus chainds Index; None: noch nicht"""
        raw=s.tip['raw']; k=dsha(raw[:80]); o=s.st
        if o and o.hash==k: return o
        try: s.st=mwblk.follow(o,raw) if o and o.hash==raw[4:36] else mwblk.load(rpc,raw); s.why=None; return s.st
        except Exception as e:
            s.st=None
            if s.why!=repr(e): s.why=repr(e); s.log('MWEB-Stand:',repr(e))
    def time(s,now): return max(int(now),s.tip['mtp']+1) if s.real else s.tip['t']+301
    def build(s,now,extra,root,txs): return ltc_block(s.tip['raw'],s.tip['h']+1,s.time(now),s.scr,extra,root,txs,SIZE,s.st,s.tip['bits'])
    def pick(s):
        """Transaktionen fuer den naechsten Block -> (Liste, alles drin?). Mit MWEB: den ganzen Block einmal bauen und nachpruefen; haelt er nicht, ohne MWEB"""
        st=s.mwstate(); h=s.tip['h']+1; t=ltc_txs(h,st)
        if any(x.get('mw') for x in t):
            k=(s.tip['hash'],tuple(x['txid'] for x in t))
            if s.okay!=k:
                try: hd,body,_,_=s.build(time.time(),b'\0'*4,b'\1'*32,t); mwblk.verify(hd+b'\0'*4+body,s.tip['raw'],st); s.okay=k
                except Exception as e: s.log('MWEB-Block haelt der Pruefung nicht stand, ohne MWEB weiter:',repr(e)); return ltc_txs(h),True
        return t,st is not None
    def win(s,h80,j):
        """ein eigener Block: merken, darauf weiterbauen (Testnet), verteilen"""
        raw=h80+j['body']; k=dsha(h80); s.sent+=1; s.last=dict(h=j['h'],t=int(time.time()))
        if s.dry: s.log('TROCKEN, nicht gesendet:',s.name,j['h'],hx(k)[:16]); return
        s.own[k]=raw; save(s.name,j['h'],k,raw)
        threading.Thread(target=s.release,args=(raw,j['prev'],j['h']),daemon=True).start()
        if not s.real: s.tip=dict(s.tip,hash=hx(k),h=j['h'],t=j['t'],raw=raw)
    def count(s):
        d=0
        for k in list(s.own):
            try: d+=rpc('getblockheader',hx(k))['confirmations']>0
            except Exception: pass
        s.inn=[d,len(s.own)]
def run(main,keys,log,dry=False):
    C=Chain(main,log,dry); T=None
    if 'tpep' in keys: from tpep import TPep; T=TPep(log,pay('tpep'))
    RID=([T] if T else [])+[Rider(k,log) for k in keys if k!='tpep']
    for r in RID:
        if r is not T: r.sent=0; r.last=None
    gpu=Gpu(); start=int(time.time()); hits=[]; won=0; tp={}; cur=None; ready=None; nolt=None; txs=[]; full=False; last=tcheck=rlast=slast=0; beat=time.time()-210
    log('Start: Hauptziel',main,'Mitfahrer',','.join(keys) or '-','TROCKEN' if dry else '')
    def status(now):
        t=C.tip; tg=target(t['bits']) if t['raw'] else None
        write(dict(start=start,t=int(now),rate=gpu.rate,won=won,hits=hits[-10:],
            main=dict(key=main,h=t['h'],diff=target(0x1d00ffff)/tg if tg else None,mean=mean(tg,gpu.rate) if tg else None,tx=cur['n'] if cur else None,mw=cur['nm'] if cur else None,peers=sum(p.up for p in C.peers),
                sent=C.sent,inn=C.inn,last=C.last,row=C.row() if t['hash'] else 0,state='pause' if cur and not cur['h'] else 'on' if cur else 'start'),
            riders=[dict(chain=r.key,h=r.height(),mean=mean(tp[r.key]['tg'],gpu.rate) if r.key in tp else None,tx=tp[r.key]['n'] if r.key in tp else None,peers=sum(p.up for p in r.peers),sent=r.sent,inn=getattr(r,'inn',None),last=r.last) for r in RID]))
    while gpu.alive():
        time.sleep(0.02); now=time.time()
        if now-last>1:
            last=now
            try: C.poll()
            except Exception as e: log('chaind',repr(e))
        if C.tip['raw'] is None: continue
        if now-tcheck>(30 if C.real else 15 if full else 1) or (cur and cur['prev']!=C.tip['hash']):
            tcheck=now
            # hat chaind unseren eigenen Block noch nicht: jede Sekunde nachfragen, damit der naechste nicht leer bleibt
            try: txs,full=C.pick() if rpc('getbestblockhash')==C.tip['hash'] else ([],False)
            except Exception as e: txs=[]; full=True; log(C.name,'Transaktionen',repr(e))
        if now-rlast>0.5:
            rlast=now; tp={}
            for r in RID:
                try: x=r.template(now)
                except Exception as e:
                    x=None
                    if getattr(r,'why',None)!=repr(e): r.why=repr(e); log(r.key,'kein Auftrag:',r.why)
                if x: tp[r.key]=x
        key=(tuple(sorted((a,x['id']) for a,x in tp.items())),C.tip['hash'],int(now)//60 if C.real else 0,tuple(x['txid'] for x in txs))
        if cur is None or key!=cur['key']:
            root,at=tree({r.cid:tp[r.key]['id'] for r in RID if r.key in tp}) if tp else (None,{}); h=C.tip['h']+1
            try: hd,body,cb,br=C.build(now,os.urandom(4),root,txs)
            except AssertionError as e:
                if nolt!=C.tip['hash']: nolt=C.tip['hash']; log(C.name,'setzt aus:',e)
                if not root: time.sleep(1); continue
                h=0; hd,body,cb,br=bare_parent(bytes.fromhex(C.tip['hash'])[::-1],C.scr,int(now),os.urandom(4),root,SIZE)
            cur=dict(at=at,tp=tp,key=key,prev=C.tip['hash'],h=h,t=C.time(now),tg=target(C.tip['bits']),hd=hd,body=body,cb=cb,br=br,n=len(txs),nm=sum(1 for x in txs if x.get('mw')),fee=sum(x['fee'] for x in txs)); gpu.job(cur)
        for j,nonce in gpu.take():
            h80=j['hd']+struct.pack('<I',nonce); w=int.from_bytes(pow_hash(h80),'little'); what=[]
            if w>target(LIMIT): log('Treffer haelt der Pruefung nicht stand'); continue
            if j['h'] and w<=j['tg'] and j['prev']==C.tip['hash'] and check_ltc(h80+j['body'])[0]:
                if C.real or (j['h']%2016 and (ready is None or ready[1]['prev']!=C.tip['hash'] or j['fee']>ready[1]['fee'])):
                    ready=(h80,j); what.append('%s%s %d (%d Tx, davon %d MWEB)'%('*** MAINNET ' if C.real else '',C.name,j['h'],j['n'],j['nm']))
            for r in RID:
                x=j['tp'].get(r.key)
                if not x or w>x['tg']: continue
                raw=x['hd']+aux_ser(j['cb'],j['br'],h80,*j['at'][r.cid])+x['body']; k=x['id']
                if r is T:
                    if not T.good(x): continue
                    m=T.send(x,raw,dry); dry or save('tpep',x['h'],k,raw); what.append('tPEP %d %s (%d Tx) an %d Peers'%(x['h'],hx(k)[:16],x['n'],m)); continue
                r.own[k]=raw; m=0 if dry else sum(p.up and p.send('block',raw) for p in r.peers)
                won+=1; r.sent+=1; r.last=dict(h=x['h'],t=int(now)); hits.append(dict(chain=r.key,h=x['h'],t=int(now),id=hx(k),ok=None)); save(r.key,x['h'],k,raw); what.append('*** MAINNET %s %d %s (%d Tx) an %d Peers'%(r.key.upper(),x['h'],hx(k),x['n'],m))
            if what: log('TREFFER',' + '.join(what))
        if ready and ready[1]['prev']!=C.tip['hash']: ready=None
        if ready and now>=ready[1]['t']-7200:
            h80,j=ready; ready=None
            if C.real: won+=1; hits.append(dict(chain=main,h=j['h'],t=int(now),id=hx(dsha(h80)),ok=None))
            C.win(h80,j)
        if now-beat>300:
            beat=now; slast=0; C.count()
            if T: T.beat(now)
            for x in hits:
                r=next((r for r in RID if r.key==x['chain']),None); k=bytes.fromhex(x['id'])[::-1]
                if x['ok']: continue
                try: x['ok']=r.has(k) if r else rpc('getblockheader',x['id'])['confirmations']>0
                except Exception: x['ok']=False
            log('STAND',C.name,'gesendet',C.sent,'in der Kette',C.inn[0],'in Folge',C.row(),'PAUSE' if cur and not cur['h'] else '','| GPU',gpu.rate,'H/s | Peers',sum(p.up for p in C.peers),'| Mitfahrer',' '.join('%s:%s%s/%dP'%(r.key,r.height(),'(%dTx)'%tp[r.key]['n'] if r.key in tp else '(aus)',sum(p.up for p in r.peers)) for r in RID) or '-',('| tPEP gesendet %d, in der Kette %d von %d'%(T.sent,*T.inn)) if T else '','| Treffer main',won)
        if now-slast>30:
            slast=now
            try: status(now)
            except Exception as e: log('status',repr(e))
    log('Miner beendet',gpu.p.returncode); gone()
