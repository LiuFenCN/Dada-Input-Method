import math
words={}; chars={}
for line in open(r"D:\Program Files\DadaIME\data\decoder\core.dict",encoding="utf-8",errors="ignore"):
    parts=line.rstrip("\n").split("\t")
    if len(parts)<2: continue
    w,p=parts[0],parts[1]
    wt=int(parts[2]) if len(parts)>2 and parts[2].strip().isdigit() else 1
    key=p.replace(" ","")
    (chars if len(w)==1 else words).setdefault(key,[]).append((w,wt))
for d in (words,chars):
    for k in d: d[k].sort(key=lambda x:-x[1])
def show(key):
    print(f"WORD[{key}]", words.get(key,[])[:6])
    print(f"CHAR[{key}]", chars.get(key,[])[:6])
for k in ["jintian","nijin","tian","women","wo","men","zhenhao","zhen","hao","chile","shenme","tianqi","zaogao","zhen","zuguo","weida","nizhenhao","nijintian"]:
    show(k)
    print()
