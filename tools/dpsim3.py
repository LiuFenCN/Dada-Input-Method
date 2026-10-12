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
COMMON=set("我你他她它的了是在有真吃什么们")
def pick_char(raw,i,l):
    sub=raw[i:i+l]
    lst=chars.get(sub)
    if not lst: return None
    for c,wt in lst:
        if c and c[0] in COMMON: return c,wt
    return lst[0]
def pick_word(raw,i,l):
    sub=raw[i:i+l]
    lst=words.get(sub)
    if not lst: return None
    return lst[0]
def best(raw, formula="v2"):
    n=len(raw); dp=[None]*(n+1); dp[0]=(0,0,"")
    for i in range(n):
        if dp[i] is None: continue
        sc0=dp[i][0]
        for l in range(2,min(12,n-i)+1):
            hit=pick_word(raw,i,l)
            if hit:
                w,wt=hit
                if formula=="v1":
                    sc=sc0+l*100+len(w)*400+math.log(wt+1)*50
                else:
                    sc=sc0+l*150+len(w)*200+math.log(wt+1)*80
                if dp[i+l] is None or sc>dp[i+l][0]: dp[i+l]=(sc,i,w)
        for l in range(2,min(6,n-i)+1):
            hit=pick_char(raw,i,l)
            if hit:
                c,wt=hit
                if formula=="v1":
                    sc=sc0+l*100+math.log(wt+1)*10
                else:
                    sc=sc0+l*150+math.log(wt+1)*15+(500 if c and c[0] in COMMON else 0)
                if dp[i+l] is None or sc>dp[i+l][0]: dp[i+l]=(sc,i,c)
    end=n
    while end>0 and dp[end] is None: end-=1
    segs=[]; cur=end
    while cur>0:
        sc,prev,w=dp[cur]; segs.append(w); cur=prev
    return list(reversed(segs))
cases=[
    "nijintianchileshenme",
    "jintiantianqizhenzaogao",
    "womenzuguozhenweida",
    "ni",
    "wom",
    "wm",
    "women",
    "jintian",
    "shenme",
    "chile",
    "zhenweida",
    "zuguozhenweida",
    "nizhenhao",
    "womenyiqi",
]
for formula in ("v1","v2"):
    print("====",formula)
    for c in cases:
        print(f"{c:30s} -> {best(c,formula)}")
