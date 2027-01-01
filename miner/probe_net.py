"""tPEP-Koepfe holen: ab tail.json (letzte 400) oder ab dem Pruefpunkt 1.500.000"""
import json,os,time,threading,struct
from lib import *; from net import Peer
M=bytes.fromhex('fec1dbcc'); ADDR=[('3.216.226.159',44874),('34.198.62.248',44874),('135.181.168.83',44874),('207.244.232.43',44874),('195.201.39.118',44874),('52.55.155.188',44874)]
def tail(n):
    F=W+'/tail.json'; st=dict(h=1500000,loc=bytes.fromhex('283de0ba36bdb5ff9902a8a11119097f8546104f63efc9dade795e95cb4c242b')[::-1],L=[]); ev=threading.Event()
    if os.path.exists(F): j=json.load(open(F)); st.update(h=j['h'],loc=bytes.fromhex(j['loc']))
    start=(st['h'],st['loc'])
    ask=lambda p:p.send('getheaders',struct.pack('<I',70016)+b'\1'+st['loc']+b'\0'*32)
    def on(p,c,d):
        if ev.is_set(): return
        if c=='verack': ask(p)
        if c=='headers':
            r=R(d); k=r.cs()
            for _ in range(k):
                h,a=read_hdr(r); r.cs()
                if h[4:36]!=st['loc']: return
                st['h']+=1; st['loc']=dsha(h); st['L'].append((st['h'],h,a))
            st['L']=st['L'][-n:]
            if k==0: ev.set()
            else: ask(p)
    p=Peer(ADDR[2],M,70016,0,on,lambda:0)
    if not ev.wait(240): raise SystemExit('tPEP-Koepfe nicht bekommen')
    L=st['L']
    if len(L)>700: x=L[-600]; json.dump(dict(h=x[0],loc=dsha(x[1]).hex()),open(F,'w'))
    return L
