"""Auszahlungsadressen -> Skript, mit Pruefsumme und Kennung der Kette. Sie stehen nur auf der Box, in der Datei auszahlung
neben diesem Programm (gehoert root, der Miner liest sie nur): je Zeile  <Kette> <Adresse> [<Skript in hex>]
Das Skript ist fuer Kotia: geminte Coins gehen auf denselben oeffentlichen Schluessel wie die gestakten (P2PK)."""
import os,hashlib
from addr import script
from ltcblk import dsha
F=os.path.join(os.path.dirname(os.path.abspath(__file__)),'auszahlung')
KINDS=dict(kot={46:'pkh'},ltcmain={48:'pkh',50:'sh'},ltctest={0x6f:'pkh',0x3a:'sh',0xc4:'sh'},tpep={0x71:'pkh',0xc4:'sh'},pep={56:'pkh'},doge={30:'pkh'}); HRP=dict(ltcmain='ltc',ltctest='tltc')
C='qpzry9x8gf2tvdw0s3jn54khce6mua7l'
def bech(a,want):
    hrp,d=a.rsplit('1',1); assert hrp==want,'Kennung'; v=[C.index(c) for c in d]; chk=1
    for x in [ord(c)>>5 for c in hrp]+[0]+[ord(c)&31 for c in hrp]+v:
        t=chk>>25; chk=(chk&0x1ffffff)<<5^x
        for i,g in enumerate([0x3b6a57b2,0x26508e6d,0x1ea119fa,0x3d4233dd,0x2a1462b3]):
            if t>>i&1: chk^=g
    assert chk==1 and v[0]==0,'Pruefsumme'; n=0
    for x in v[1:-6]: n=n<<5|x
    k=len(v[1:-6])*5; p=(n>>(k%8)).to_bytes(k//8,'big'); assert len(p)==20; return b'\0\x14'+p
def table(text):
    o={}
    for l in text.splitlines():
        w=l.split('#')[0].split()
        if w: assert w[0] in KINDS and len(w) in(2,3) and w[0] not in o,'auszahlung: '+l; o[w[0]]=w[1:]
    return o
def to_script(k,a,raw=None):
    s=bech(a,HRP[k]) if k in HRP and a.startswith(HRP[k]+'1') else script(a,KINDS[k])
    if raw is None: return s
    r=bytes.fromhex(raw); assert len(r)==35 and r[0]==33 and r[1] in(2,3) and r[34]==0xac,'kein Skript auf einen Schluessel'
    assert s==b'\x76\xa9\x14'+hashlib.new('ripemd160',hashlib.sha256(r[1:34]).digest()).digest()+b'\x88\xac','Schluessel und Adresse passen nicht zusammen'
    return r
def pay(k):
    t=table(open(F).read())
    if k not in t: raise SystemExit('keine Auszahlungsadresse fuer '+k)
    return to_script(k,*t[k])
def address(k): return table(open(F).read())[k][0]
if __name__=='__main__':
    for k in table(open(F).read()): print(k,address(k),'ok',pay(k).hex())
