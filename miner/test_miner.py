"""Pruefung des Miners an echten Bloecken. Fragt nur unsere Knoten (Share-Ports), sendet nichts, braucht keine GPU.
  python3 test_miner.py            alle Pruefungen
  python3 test_miner.py muster TX  baut den Block fuer chaind/chains/kot (testdata/mined-by-our-miner.hex), TX = the_payment_for_our_own_miner"""
import sys,os,time,struct,tempfile,multiprocessing
os.environ.setdefault('MINER_DATA',tempfile.mkdtemp())
import lib,kot,mine,pay; from lib import R,dsha,merkle,target,LIMIT,rpc,pow_hash
# der Schluessel, auf den der echte Block 999999 auszahlt
KEY='21031c881a95d1ce9df1f9652b555c1d1d1e0676d3493d08102e7af6709e0d004501ac'; ADDR='Kf8n1tpNbxPkVoYTVv9Fn3D2tcCT6pnQfV'
def raw(h): return bytes.fromhex(rpc('getblock',rpc('getblockhash',h),0))
def head(h): return rpc('getblockheader',rpc('getblockhash',h))
def raises(f,*a):
    try: f(*a)
    except (AssertionError,SystemExit,KeyError,ValueError): return True
    raise Exception('angenommen: %r'%(a,))
def t_aufruf():
    assert mine.wanted(['m','Q','kot','-'])==('kot',[]) and mine.wanted(['m','Q','ltcmain','doge,tpep'])==('ltcmain',['doge','tpep'])
    for a in(['Q','kot','pep'],['Q','btc','-'],['Q','ltctest','flop'],['Q','ltctest','pep,pep'],['ltctest','-'],['Q','ltctest','']): raises(mine.wanted,['m']+a)
def t_adressen():
    assert pay.to_script('kot',ADDR,KEY).hex()==KEY and pay.to_script('kot',ADDR)[:3]==b'\x76\xa9\x14'
    raises(pay.to_script,'kot','KXBuScbT38NKLGkmXYBYmF1pv2HNHzeY5b',KEY); raises(pay.to_script,'kot','KFoB2nX5tmvsgNQNUVowHuwFG6wWN8dtci'); raises(pay.to_script,'ltcmain',ADDR); raises(pay.to_script,'ltcmain','tltc1qw508d6qejxtdg4y5r3zarvary0c5xw7klfsuq0'); raises(pay.to_script,'kot',ADDR[:-1]+'M')
    assert pay.to_script('ltctest','tltc1qw508d6qejxtdg4y5r3zarvary0c5xw7klfsuq0')[:2]==b'\0\x14'; raises(pay.table,'kot a\nkot b'); raises(pay.table,'flop x')
def t_kotia_echter_block():
    """der letzte geminte Block vor der Pause, aus seinen Angaben neu gebaut: Byte fuer Byte derselbe"""
    lib.NODE[0]='kot'; b=raw(999_999); r=R(b); h=r.take(80); assert r.cs()==1; cb=kot.read_tx(r); s=cb['vin'][0][2]; p=lib.push_h(999_999); assert s.startswith(p)
    t,bits,n=struct.unpack('<III',h[68:]); hd,body=kot.block(h[4:36],999_999,t,bits,cb['vout'][0][1],s[len(p):],[],0x20000000); assert hd+struct.pack('<I',n)+body==b
    assert int.from_bytes(pow_hash(h),'little')<=target(bits)
def t_kotia_schwierigkeit():
    """Bits von 500 echten Bloecken, geminte und gestakte je fuer sich"""
    lib.NODE[0]='kot'; S={0:[],1:[]}; n=[0,0]
    for h in range(999_500,1_000_000):
        r=R(raw(h)); hd=r.take(80); c=r.cs(); cb=kot.read_tx(r); pos=int(c>1 and kot.read_tx(r)['vout'][0]==(0,b'')); t,b=struct.unpack('<II',hd[68:76]); l=S[pos]
        if len(l)>1: assert kot.next_bits(l[-1][0],l[-1][1],l[-2][0])==b,h; n[pos]+=1
        l.append((t,b))
        for q,i in((999_997,1),(999_999,0)):
            if h==q: assert not pos and kot.N['before'][i][:2]==(h,t) and kot.N['before'][i][2] in(None,b)
    assert min(n)>50,n; return '%d gemint, %d gestakt'%tuple(n)
def t_kotia_naechster():
    """der naechste Block auf der heutigen Spitze mit allem, was wartet, gegen die eigene Nachpruefung"""
    lib.NODE[0]='kot'; tip=rpc('getblockheader',rpc('getbestblockhash')); m=kot.Mined(); two=m(tip); bits=kot.next_bits(two[0][1],two[0][2],two[1][1]); assert m(tip)==two
    if two[0][0]==999_999: assert bits==0x1c039e21,hex(bits)   # dieselbe Zahl rechnet der Knoten (chains/kot/src/headers.rs)
    assert tip['mediantime']>=kot.N['react']; P,ids=kot.waiting(); t=max(int(time.time()),tip['time']+1); h=tip['height']+1; prev=bytes.fromhex(tip['hash'])[::-1]; txs=kot.pick(P,ids,h,t); fee=sum(x['fee'] for x in txs)
    hd,body=kot.block(prev,h,t,bits,bytes.fromhex(KEY),b'\x04abcd'+lib.TAG,txs); b=hd+b'\0'*4+body; old=kot.pow_hash
    try:
        raises(kot.check,b,prev,h,tip['time'],bits,fee)       # ohne Arbeit
        kot.pow_hash=lambda x:b'\0'*32; kot.check(b,prev,h,tip['time'],bits,fee)
        for a in((b,prev,h+1,tip['time'],bits,fee),(b,prev,h,t,bits,fee),(b,prev,h,tip['time'],bits+1,fee),(b,prev,h,tip['time'],bits,fee+1),(b+b'\0',prev,h,tip['time'],bits,fee),(b[:3]+b'\x20'+b[4:],prev,h,tip['time'],bits,fee)): raises(kot.check,*a)
    finally: kot.pow_hash=old
    return 'Hoehe %d, Bits %08x, letzter geminter %d, %d Tx'%(h,bits,two[0][0],len(txs))
def t_kotia_auswahl():
    def tx(n,frm,t=100,coins=50,fl=0,ver=1,seq=0xffffffff,fee=10): return dict(txid=bytes([n])*32,ver=ver,time=t,coins=coins,flags=fl,vin=[(bytes([frm])*32,0,b'',seq)],vout=[(1,b'\x51')],wit=[],lock=0,raw=b'x'*200,fee=fee,hogex=False)
    go=lambda *x,ids=():[y['txid'][0] for y in kot.pick({y['txid']:y for y in x},{y['txid'] for y in x}|{bytes([i])*32 for i in ids},1000,100)]
    assert go(tx(1,90),tx(2,1,fee=99))==[1,2]                       # Eltern zuerst, auch wenn das Kind mehr zahlt
    assert go(tx(1,90,t=101),tx(2,1))==[] and go(tx(1,90,coins=101))==[] and go(tx(1,90,fl=1),tx(2,1),tx(3,91))==[3]
    assert go(tx(2,1),ids=(1,))==[]                                  # die Eltern warten, sind aber nicht lesbar
    assert go(tx(1,90,ver=2,seq=5))==[1] and go(tx(1,90),tx(2,90))==[1]
def t_kotia_echte_zahlungen():
    """Zahlungen aus echten Bloecken, als laegen sie in der Warteschlange: gelesen, Zeiten ihrer Coins, aufgenommen"""
    lib.NODE[0]='kot'; top=rpc('getblockcount'); L={}; h=top
    while len(L)<12 and h>top-6000:
        r=R(raw(h)); hd=r.take(80); n=r.cs()
        for i in range(n):
            x=kot.read_tx(r)
            if i>1: L[x['txid'][::-1].hex()]=(x,h,struct.unpack('<I',hd[68:72])[0])
        h-=1
    assert L,'keine Zahlung gefunden'; echt=kot.rpc; kot.SEEN.clear()
    kot.rpc=lambda m,*p:list(L) if m=='getrawmempool' else {'fee':0.001} if m=='getmempoolentry' else echt(m,*p)
    try: P,ids=kot.waiting()
    finally: kot.rpc=echt; kot.SEEN.clear()
    assert len(P)==len(L) and all(x['fee']==100000 and 1_500_000_000<x['coins']<=x['time']<=L[x['txid'][::-1].hex()][2] for x in P.values())
    w=[x for x in P.values() if x['flags']]; got=kot.pick(P,ids,top+1,int(time.time())); assert len(got)>=len(P)-len(w)-sum(1 for x in P.values() if any(i[0] in {y['txid'] for y in w} for i in x['vin']))
    return '%d Zahlungen seit Block %d, %d aufgenommen'%(len(P),h,len(got))
def t_litecoin_schwierigkeit():
    lib.NODE[0]='ltcmain'; top=rpc('getblockcount')//2016*2016
    for h in range(top-2016*25,top+1,2016): assert lib.ltc_bits(h,head(h-1),head)==int(head(h)['bits'],16),h
    for h in(top-1,top-500): assert lib.ltc_bits(h,head(h-1),head)==int(head(h)['bits'],16)
    return '26 Wechsel bis %d'%top
def t_litecoin_block():
    """der naechste Litecoin-Block mit allem, was wartet (auch MWEB), und drei Mitfahrern darin"""
    import ltc,mwblk,riders; from lib import check_ltc,aux_ser,read_hdr,check_pep; lib.NODE[0]='ltcmain'
    old=ltc.pay; ltc.pay=lambda k:pay.to_script('ltcmain','ltc1qw508d6qejxtdg4y5r3zarvary0c5xw7kgmn4n9'); C=ltc.Chain('ltcmain',print,True,False); ltc.pay=old; C.poll(); txs,_=C.pick()
    for _ in range(4):
        if C.st: break
        C.poll(); txs,_=C.pick()     # ein neuer Block mitten im Lesen
    assert C.st,'MWEB-Stand fehlt'
    H={c:struct.pack('<I',c<<16|0x104)+bytes(64)+struct.pack('<III',1,LIMIT,0) for c in(lib.TPEP,0x3f,0x62)}; root,at=riders.tree({c:dsha(x) for c,x in H.items()})
    hd,body,cb,br=C.build(time.time(),b'abcd',root,txs); b=hd+b'\0'*4+body; assert check_ltc(b)[0]; mwblk.verify(b,C.tip['raw'],C.st); assert struct.unpack('<I',hd[72:76])[0]==C.tip['bits']
    q=lib.read_block(b); f=sum(x['fee'] for x in txs); assert sum(v for v,_ in q['txs'][0]['vout'])==(625000000>>(C.tip['h']+1>=3360000))+f,q['txs'][0]['vout']
    lib.pow_hash=riders.pow_hash=lambda x:b'\0'*32
    try:
        for c,x in H.items():
            h,a=read_hdr(R(x+aux_ser(cb,br,hd+b'\0'*4,*at[c]))); assert (check_pep(h,a) if c==lib.TPEP else riders.check_aux(h,a,c)); assert not riders.check_aux(h,a,0x99)
    finally: lib.pow_hash=riders.pow_hash=pow_hash
    hd,body,cb,_=C.build(time.time(),b'abcd',None,txs); assert lib.MM not in cb and check_ltc(hd+b'\0'*4+body)[0]
    return 'Hoehe %d, %d Tx, davon %d MWEB'%(C.tip['h']+1,len(txs),sum(1 for x in txs if x.get('mw')))
def hunt(hd,tg,a,step,q):
    n=a
    while q.empty():
        if int.from_bytes(pow_hash(hd+struct.pack('<I',n)),'little')<=tg: q.put(n); return
        n+=step
def muster(tx):
    x=kot.read_tx(R(bytes.fromhex(tx))); x['fee']=1000; t=1_798_761_660+3600; t-=t%16
    hd,body=kot.block(b'\7'*32,1_566_000,t,LIMIT,bytes.fromhex(KEY),b'\x04abcd'+lib.TAG,[x]); q=multiprocessing.Queue(); P=[multiprocessing.Process(target=hunt,args=(hd,target(LIMIT),i,3,q)) for i in range(3)]
    for p in P: p.start()
    for p in P: p.join()
    print((hd+struct.pack('<I',q.get())+body).hex())
if __name__=='__main__':
    if sys.argv[1:2]==['muster']: muster(sys.argv[2]); raise SystemExit
    bad=0
    for n,f in list(globals().items()):
        if not n.startswith('t_'): continue
        t=time.time()
        try: r=f(); print('ok   ',n[2:],'-',r or '','(%.1f s)'%(time.time()-t),flush=True)
        except Exception as e: bad+=1; import traceback; print('FEHLER',n[2:],repr(e),traceback.format_exc().splitlines()[-3:-1],flush=True)
    print('alle gut' if not bad else '%d falsch'%bad); raise SystemExit(bad>0)
