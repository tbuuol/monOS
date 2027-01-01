"""Was alle Hauptziele brauchen: eigene Bloecke auf der Platte, Stand fuer Admin und Monitor (data/status.json)"""
import os,json
from lib import W,R,dsha
hx=lambda b:b[::-1].hex()
def save(n,h,k,raw): open(W+'/found-%s-%d-%s.hex'%(n,h,hx(k)[:8]),'w').write(raw.hex())
def found(n):
    """eigene Bloecke frueherer Laeufe: {Hash: Block}"""
    o={}
    for f in os.listdir(W):
        if f.startswith('found-%s-'%n): r=bytes.fromhex(open(W+'/'+f).read()); o[dsha(r[:80])]=r
    return o
def write(x):
    """Felder: start, t, rate, main{key,h,diff,mean,tx,peers,sent,inn,last,row,state}, riders[{chain,h,mean,tx,peers,sent,inn,last}]; inn = [davon in der Kette, von],
    hits[{chain,h,t,id,ok}] (Treffer auf echten Ketten), won. Hoehe h = letzter Block der Kette"""
    f=W+'/status.json'; open(f+'.tmp','w').write(json.dumps(x)); os.replace(f+'.tmp',f)
def gone():
    try: os.remove(W+'/status.json')
    except OSError: pass
