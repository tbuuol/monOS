"""Das GPU-Programm /work/ltcmine/miner: bekommt den Auftrag ueber die Datei data/job, meldet Treffer und Hashes je Sekunde.
Es sucht immer bis zum leichtesten Ziel (rund alle 50 s ein Treffer); was ein Treffer wert ist, entscheidet der Aufrufer."""
import os,subprocess,threading
from lib import W,LIMIT,target
class Gpu:
    def __init__(s):
        s.file=W+'/job'; open(s.file,'w').close(); s.hits=[]; s.rate=0; s.seq=0; s.jobs={}
        s.p=subprocess.Popen(['/work/ltcmine/miner','/work/ltcmine/scrypt.cl',s.file],stdout=subprocess.PIPE,text=True,env=dict(os.environ,RUSTICL_ENABLE='radeonsi',MINER_G='2048'))
        threading.Thread(target=s.read,daemon=True).start()
    def read(s):
        for l in s.p.stdout:
            l=l.split()
            if l[:1]==['FOUND']: s.hits.append((l[1],int(l[2])))
            elif l[:1]==['RATE']: s.rate=int(l[1])
    def alive(s): return s.p.poll() is None
    def job(s,j):
        """neuer Auftrag; j['hd'] = die 76 Bytes des Kopfs vor der Nonce"""
        s.seq+=1; i='j%d'%s.seq; s.jobs[i]=j; s.jobs.pop('j%d'%(s.seq-50),None)
        open(s.file+'.tmp','w').write('%s %s %064x\n'%(i,(j['hd']+b'\0'*4).hex(),target(LIMIT))); os.replace(s.file+'.tmp',s.file)
    def take(s):
        """die Treffer seit dem letzten Mal: (Auftrag, Nonce)"""
        while s.hits:
            i,n=s.hits.pop(0)
            if i in s.jobs: yield s.jobs[i],n
