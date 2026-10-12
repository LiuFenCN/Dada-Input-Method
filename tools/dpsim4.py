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
WORD_FLOOR=4000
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
    # 常见词优先；过弱的词不进 DP（避免 泥金/提案/珍好）
    for w,wt in lst:
        if wt>=WORD_FLOOR: return w,wt
    return None
def best(raw):
    n=len(raw); dp=[None]*(n+1); dp[0]=(0,0,"")
    for i in range(n):
        if dp[i] is None: continue
        sc0=dp[i][0]
        for l in range(2,min(12,n-i)+1):
            hit=pick_word(raw,i,l)
            if hit:
                w,wt=hit
                sc=sc0+l*60+len(w)*900+math.log(wt+1)*50
                if dp[i+l] is None or sc>dp[i+l][0]: dp[i+l]=(sc,i,w)
        for l in range(2,min(6,n-i)+1):
            hit=pick_char(raw,i,l)
            if hit:
                c,wt=hit
                sc=sc0+l*60+math.log(wt+1)*40+(250 if c and c[0] in COMMON else 0)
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
    "women",
    "jintian",
    "shenme",
    "chile",
    "zhenweida",
    "zuguozhenweida",
    "nizhenhao",
    "womenyiqi",
    "tianqi",
    "zaogao",
    "zhende",
    "woshishui",
    "nihao",
    "xiexie",
    "zaijian",
]
for c in cases:
    print(f"{c:30s} -> {best(c)}")
