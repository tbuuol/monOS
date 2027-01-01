import sys; sys.path.append('/work/ltcmine'); from ltcblk import dsha
B='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
def script(a,kinds):
    n=0
    for c in a: n=n*58+B.index(c)
    r=n.to_bytes(25,'big'); assert dsha(r[:21])[:4]==r[21:],'Pruefsumme '+a
    k=kinds[r[0]]; return b'\x76\xa9\x14'+r[1:21]+b'\x88\xac' if k=='pkh' else b'\xa9\x14'+r[1:21]+b'\x87'
