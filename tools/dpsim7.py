import math
words={}; chars={}
for line in open(r"D:\Program Files\DadaIME\data\decoder\core.dict",encoding="utf-8",errors="ignore"):
    parts=line.rstrip("\n").split("\t")
    if len(parts)<2: continue
    w,p=parts[0],parts[1]
    wt=int(parts[2]) if len(parts)>2 and parts[2].strip().isdigit() else 1
    key=p.replace(" ","")
    (chars if len(w)==1 else words).setdefault(key,[]).append((w,wt))
# user dict overlay
USER=1_000_000_000
for line in open(r"D:\Program Files\DadaIME\data\user_dict.yaml",encoding="utf-8",errors="ignore"):
    if not line.startswith("P\t"): continue
    parts=line.rstrip("\n").split("\t")
    if len(parts)<4: continue
    key,word,count=parts[1],parts[2],int(parts[3]) if parts[3].isdigit() else 1
    w=USER+count*1000
    if len(word)==1:
        lst=chars.setdefault(key,[])
        found=False
        for i,(c,wt) in enumerate(lst):
            if c==word: lst[i]=(c,max(wt,w)); found=True; break
        if not found: lst.append((word,w))
    else:
        lst=words.setdefault(key,[])
        found=False
        for i,(c,wt) in enumerate(lst):
            if c==word: lst[i]=(c,max(wt,w)); found=True; break
        if not found: lst.append((word,w))
for d in (words,chars):
    for k in d: d[k].sort(key=lambda x:-x[1])
COMMON=set("我你他她它的了是在有真吃什么们")
def pick_char(i,l):
    sub=raw[i:i+l]
    lst=chars.get(sub)
    if not lst: return None
    for c,wt in lst:
        if c and c[0] in COMMON: return c,wt
    return lst[0]
def pick_word(i,l):
    sub=raw[i:i+l]
    if sub in chars: return None
    lst=words.get(sub)
    if not lst: return None
    for w,wt in lst:
        if wt<4000: continue
        if wt<10000:
            blocked=False
            for k in range(2,len(sub)):
                pre=sub[:k]
                if pre in chars and chars[pre] and chars[pre][0][1]>8_000_000 and chars[pre][0][1]<1_000_000_000:
                    blocked=True; break
            if blocked: continue
        return w,wt
    return None
def best(r):
    global raw
    raw=r
    n=len(raw); dp=[None]*(n+1); dp[0]=(0,0,"",[])
    for i in range(n):
        if dp[i] is None: continue
        sc0=dp[i][0]
        for l in range(2,min(12,n-i)+1):
            hit=pick_word(i,l)
            if hit:
                w,wt=hit
                sc=sc0+l*250+len(w)*80+int(math.log(wt+1))*25-400
                if dp[i+l] is None or sc>dp[i+l][0]:
                    dp[i+l]=(sc,i,w,dp[i][3]+[(f"W:{raw[i:i+l]}={w}",sc-sc0)])
        for l in range(2,min(6,n-i)+1):
            hit=pick_char(i,l)
            if hit:
                c,wt=hit
                common=150 if c and c[0] in COMMON else 0
                sc=sc0+l*200+int(math.log(wt+1))*25+common-400
                if dp[i+l] is None or sc>dp[i+l][0]:
                    dp[i+l]=(sc,i,c,dp[i][3]+[(f"C:{raw[i:i+l]}={c}",sc-sc0)])
    end=n
    while end>0 and dp[end] is None: end-=1
    segs=[]; cur=end
    info=dp[cur][3] if dp[cur] else []
    while cur>0:
        sc,prev,w,_=dp[cur]; segs.append(w); cur=prev
    segs=list(reversed(segs))
    print(r, '->', ''.join(segs), segs)
    for x in info: print('  ',x)
    return segs
for r in ["dayouxi","nijintiandayouxima","dayouxima","youxima"]:
    best(r)
print('dayouxi words', words.get('dayouxi',[])[:5])
print('youxima words', words.get('youxima',[])[:5])
print('da chars', chars.get('da',[])[:5])
print('ma chars', chars.get('ma',[])[:5])
