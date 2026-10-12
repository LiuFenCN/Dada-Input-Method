import math,sys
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
def pick_word(raw,i,l,floor):
    sub=raw[i:i+l]
    if sub in chars:  # 单音节同音词不进 DP
        return None
    lst=words.get(sub)
    if not lst: return None
    for w,wt in lst:
        if wt<floor: continue
        # 低频词不得压过「超高频单字」开头的拆分（石水 vs 是+谁）
        if wt < 10000:
            blocked=False
            for k in range(2, len(sub)):
                pre=sub[:k]
                if pre in chars and chars[pre] and chars[pre][0][1] > 8000000:
                    blocked=True
                    break
            if blocked:
                continue
        return w,wt
    return None
def best(raw, wl, ww, wf, cl, cf, cc, sp, floor):
    n=len(raw); dp=[None]*(n+1); dp[0]=(0,0,"")
    for i in range(n):
        if dp[i] is None: continue
        sc0=dp[i][0]
        for l in range(2,min(12,n-i)+1):
            hit=pick_word(raw,i,l,floor)
            if hit:
                w,wt=hit
                sc=sc0+l*wl+len(w)*ww+math.log(wt+1)*wf-sp
                if dp[i+l] is None or sc>dp[i+l][0]: dp[i+l]=(sc,i,w)
        for l in range(2,min(6,n-i)+1):
            hit=pick_char(raw,i,l)
            if hit:
                c,wt=hit
                sc=sc0+l*cl+math.log(wt+1)*cf+(cc if c and c[0] in COMMON else 0)-sp
                if dp[i+l] is None or sc>dp[i+l][0]: dp[i+l]=(sc,i,c)
    end=n
    while end>0 and dp[end] is None: end-=1
    segs=[]; cur=end
    while cur>0:
        sc,prev,w=dp[cur]; segs.append(w); cur=prev
    return list(reversed(segs))
# v6: 长度为主
P=dict(wl=250,ww=80,wf=25,cl=200,cf=25,cc=150,sp=400,floor=4000)
cases=[
    ("nijintianchileshenme","你今天吃了什么"),
    ("jintiantianqizhenzaogao","今天天气真糟糕"),
    ("womenzuguozhenweida","我们祖国真伟大"),
    ("women","我们"),
    ("jintian","今天"),
    ("shenme","什么"),
    ("tianqi","天气"),
    ("zaogao","糟糕"),
    ("nizhenhao","你真好"),
    ("womenyiqi","我们一起"),
    ("zhenweida","真伟大"),
    ("zuguozhenweida","祖国真伟大"),
    ("woshishui","我是谁"),
    ("nihao","你好"),
    ("xiexie","谢谢"),
    ("zhende","真的"),
    ("ni","你"),
    ("chile","吃了"),
    ("jinti","今体|近体|金题"),
    ("tiantian","天天"),
    ("xian","先|现|线|见"),
    ("nimen","你们"),
    ("tamen","他们"),
]
print("PARAM",P)
ok=fail=0
for raw,expect in cases:
    got=best(raw,**P)
    concat="".join(got)
    # 宽松判断：期望前缀或包含期望字符序列
    exp_core=expect.split("|")[0].replace("|","")
    alts=expect.split("|")
    hit = (concat==exp_core) or exp_core.startswith(concat) or concat.startswith(exp_core[:2]) and exp_core[:2] in concat
    # 精确：连接后等于主期望
    strict = concat==exp_core or concat in alts
    mark="OK" if strict else ("~" if exp_core[:2] in concat or concat in exp_core else "NO")
    if strict: ok+=1
    else: fail+=1
    print(f"{mark:2} {raw:28s} got={concat!s:20s} {got}  expect={expect}")
print(f"strict {ok}/{ok+fail}")
