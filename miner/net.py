import socket,threading,time,os,struct
from lib import dsha,R,cs,TAG
class Peer(threading.Thread):
    """Bleibende Verbindung; on(peer, befehl, nutzlast) bekommt alles ausser Handschlag und Ping"""
    def __init__(s,a,magic,ver,serv,on,height,ua=TAG,relay=1): super().__init__(daemon=True); s.ua=ua; s.relay=relay; s.a,s.magic,s.ver,s.serv,s.on,s.height=a,magic,ver,serv,on,height; s.s=None; s.up=False; s.off=0; s.wl=threading.Lock(); s.wake=threading.Event(); s.start()
    def send(s,c,p=b''):
        try:
            with s.wl: s.s.sendall(s.magic+c.encode().ljust(12,b'\0')+struct.pack('<I',len(p))+dsha(p)[:4]+p)
            return True
        except Exception: return False
    def rd(s,n):
        b=bytearray()
        while len(b)<n:
            x=s.s.recv(min(262144,n-len(b)))
            if not x: raise EOFError
            b+=x
        return bytes(b)
    def run(s):
        while 1:
            try:
                s.s=socket.create_connection(s.a,8); s.s.settimeout(300); s.s.setsockopt(socket.IPPROTO_TCP,socket.TCP_NODELAY,1)
                s.send('version',struct.pack('<iQq',s.ver,s.serv,int(time.time()))+b'\0'*52+os.urandom(8)+cs(len(s.ua))+s.ua+struct.pack('<i',s.height())+bytes([s.relay]))
                while 1:
                    h=s.rd(24); p=s.rd(struct.unpack('<I',h[16:20])[0]); c=h[4:16].rstrip(b'\0').decode()
                    if c=='version': s.srv=struct.unpack('<Q',p[4:12])[0]; s.off=struct.unpack('<q',p[12:20])[0]-int(time.time()); s.send('verack')
                    elif c=='ping': s.send('pong',p)
                    else:
                        if c=='verack': s.up=True; s.send('sendheaders')
                        s.on(s,c,p)
            except (OSError,EOFError): pass
            except Exception as e: print('Peer',s.a[0],repr(e),flush=True)
            s.up=False
            try: s.s.close()
            except Exception: pass
            s.wake.wait(45); s.wake.clear()
