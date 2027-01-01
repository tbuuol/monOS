"""Miner der Box, mit der GPU: mine.py Q <Hauptziel> <Mitfahrer|->
  Hauptziel  kot      Kotia (kot.py), ohne Mitfahrer: Kotia kennt kein AuxPoW, und eine Coinbase mit Zeit liest keine andere Kette
             ltctest  Litecoin Testnet, ltcmain  Litecoin (beide ltc.py)
  Mitfahrer  tpep,pep,doge in beliebiger Auswahl, - = keiner. Ein Scrypt-Lauf zaehlt fuer alle zugleich.
Das Q ist das Kennwort, an dem /etc/init.d/S69mergemine den laufenden Miner erkennt.
Umgebung: MINER_TROCKEN=1 sendet nichts (Probe), MINER_DATA=Ordner fuer die eigenen Dateien. Ende: stop.sh"""
import sys,os,time
MAINS=('kot','ltctest','ltcmain'); RIDERS=('tpep','pep','doge')
def log(*a):
    n=time.time(); print(time.strftime('%d. %H:%M:%S',time.gmtime(n))+'.%03d '%(n%1*1000)+' '.join(map(str,a)),flush=True)
def wanted(a):
    """-> (Hauptziel, [Mitfahrer]); was nicht in den Listen steht, wird nicht gestartet"""
    if len(a)!=4 or a[1]!='Q' or a[2] not in MAINS: raise SystemExit('Aufruf: mine.py Q %s <Mitfahrer|->'%'|'.join(MAINS))
    k=[] if a[3]=='-' else a[3].split(',')
    if len(set(k))!=len(k) or any(x not in RIDERS for x in k): raise SystemExit('Mitfahrer nur aus %s'%','.join(RIDERS))
    if a[2]=='kot' and k: raise SystemExit('bei Kotia faehrt keiner mit')
    return a[2],k
if __name__=='__main__':
    main,keys=wanted(sys.argv); dry=os.environ.get('MINER_TROCKEN')=='1'
    import lib; lib.NODE[0]=main
    if main=='kot': import kot; kot.run(log,dry)
    else: import ltc; ltc.run(main,keys,log,dry)
