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
for k in ["shishui","qizhen","zhenwei","tiantian","zaogao","zhenweida","weida","da","zaijian","zai","jian","xian","xi","an","jinti","chile","nimen","tamen","shenme","zhende","women"]:
    print(f"W[{k}]", words.get(k,[])[:6])
    print(f"C[{k}]", chars.get(k,[])[:6])
    print()
