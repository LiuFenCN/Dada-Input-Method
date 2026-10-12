import socket,struct,json
def frame(o):
    b=json.dumps(o).encode(); return struct.pack("<III",0x44414441,1,len(b))+b
def recv(s):
    s.settimeout(3)
    h=b""
    while len(h)<12: h+=s.recv(12-len(h))
    ln=struct.unpack_from("<I",h,8)[0]
    b=b""
    while len(b)<ln: b+=s.recv(ln-len(b))
    return json.loads(b)
s=socket.create_connection(("127.0.0.1",5557),2)
cases=[
    "nijintianchileshenme",
    "jintiantianqizhenzaogao",
    "womenzuguozhenweida",
    "ni","women","jintian","shenme","tianqi","zaogao",
    "nizhenhao","womenyiqi","zhenweida","woshishui","nihao","xiexie",
    "wom","wm","jinti","tiantian","nimen","tamen",
]
for text in cases:
    s.sendall(frame({"Reset":{"sid":0}})); recv(s)
    r={}
    for ch in text:
        s.sendall(frame({"KeyDown":{"sid":0,"vkey":ord(ch.upper()),"ch":ch,"ctrl":False,"shift":False,"alt":False}}))
        r=recv(s)
    cands=(r.get("candidates") or [])[:8]
    print(text, "->", cands)
