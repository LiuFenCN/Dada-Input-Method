#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""构建「黑话词库」数据文件 slang.dict.yaml。

数据来源：
1. 公开的 nbnhhsh（能不能好好说话）接口按候选缩写逐个查询，取票数靠前的前 3 个释义；
2. 人工补充常用/带数字/英文/饭圈/游戏/职场缩写。
输出格式：缩写<TAB>释义<TAB>权重（同一缩写多个释义按行排列，权重高者在前）。
由输入法解码器的 slang 可选词库加载。
"""
import json
import re
import time
import urllib.request
from pathlib import Path

OUT = Path("dadaime/dadaime-sdk/src/main/assets/decoder/slang.dict.yaml")

# 候选缩写：网络流行语 / 饭圈 / 游戏 / 二次元 / 职场 / 常见英文聊天缩写
CANDIDATES = """
yyds awsl xswl nsdd zqsg yygq yysy dbq srds bdjw ssfd whks bhys djll gzs plmm plgg
xgg xjj cqy cdx nss rnb kdl kswl xql gkd dssq cgx tql wfl tnl nbcs pyq yxh ylq
ljyx gnps ijjc wdcc ssmy bml drl zgrb xgj yjjc yjgj jms jm xdm jrm dym dddd ddd
hxd hxdm u1s1 uus uu yyds yyxd xswl xsl xsw nb tnd tnnd yyds wsl wswl xmsl yqzh
yysy xswl pyq yxh ylq lsp lxfs hhsh dssq cxk yjjc yjgj ssmy wdcc nbcs dddd
ootd ootw ootn motd grwm mlbb plog vlog bgm ost pv mv cv cos jk vtuber vup
acg gal rpg slg fps moba mmo mmorpg rts pve pvp npc boss buff nerf op gg ez
carry adc ap apc sup jg mid top bot gank ks kda afk lag ping fw emo
kfc mxbc pdd pxx xhs tb jd wb wx vx qq gzh zfb yhk sfz
kpi okr pua cpu gpu npu ic hc offer base leader push owner ddl todo sync
fyi asap btw tbd tba imo imho lol brb stfu wtf omg idk irl tbh smh fomo yolo
thx plz b4 l8r gr8 cul8er oic asl
cp cpf wf nh sj zx hyh kp jz lxs md rk xf ssy yx xq
bg bl gl be he oe
idol c位 no
233 666 555 886 520 5201314 1314 886 orz otl qwq
dd ddl kdl kswl xql gkd gkg yyds yysy yyy
zj zs zx zy zz zzm zgl zq gl
gj gxgx hhh hhhh buhuiba? 
db dbq
xswl xsl
xmsl xml
tnl tnnd tmd
rnm nmsl
cxk ikun
jntm
giegie
xswl
awsl
""".split()

# 去重并只保留字母数字
candidates = []
for w in CANDIDATES:
    w = w.strip().lower()
    if not w or not re.fullmatch(r"[a-z0-9]{2,14}", w):
        continue
    if w not in candidates:
        candidates.append(w)

# 人工补充/校正（权重高于接口候选；仍然按释义排序）
MANUAL = {
    "yyds": ["永远的神", "永远滴神"],
    "awsl": ["啊我死了"],
    "xswl": ["笑死我了"],
    "nsdd": ["你说得对"],
    "zqsg": ["真情实感"],
    "yygq": ["阴阳怪气"],
    "yysy": ["有一说一", "有一说一，确实"],
    "u1s1": ["有一说一"],
    "dbq": ["对不起"],
    "srds": ["虽然但是"],
    "bdjw": ["不懂就问"],
    "ssfd": ["瑟瑟发抖"],
    "whks": ["无话可说"],
    "bhys": ["不好意思"],
    "plmm": ["漂亮妹妹"],
    "plgg": ["漂亮哥哥"],
    "xgg": ["小哥哥"],
    "xjj": ["小姐姐"],
    "cgx": ["处关系", "超搞笑"],
    "cdx": ["处对象"],
    "cqy": ["处Q友", "求扩列"],
    "nss": ["暖说说"],
    "rnb": ["真牛逼"],
    "tql": ["太强了"],
    "wfl": ["我服了"],
    "tnl": ["太内卷了", "天哪了"],
    "gkd": ["搞快点"],
    "dssq": ["大势所趋"],
    "nb": ["牛逼"],
    "nbcs": ["没人在乎", "nobody cares"],
    "kdl": ["磕到了"],
    "kswl": ["磕死我了"],
    "xql": ["小情侣"],
    "jms": ["姐妹们"],
    "jrm": ["家人们"],
    "xdm": ["兄弟们"],
    "hxdm": ["好兄弟们"],
    "dym": ["大冤种"],
    "dddd": ["懂的都懂"],
    "dd": ["滴滴", "顶顶"],
    "bml": ["别骂了", "闭麦了"],
    "gy": ["恭喜"],
    "gxgx": ["恭喜恭喜"],
    "pyq": ["朋友圈"],
    "yxh": ["营销号"],
    "ylq": ["娱乐圈"],
    "ljyx": ["垃圾营销"],
    "gnps": ["关你屁事"],
    "ijjc": ["一骑绝尘"],
    "wdcc": ["弯道超车"],
    "ssmy": ["盛世美颜"],
    "drl": ["打扰了"],
    "zgrb": ["做个人吧"],
    "djll": ["顶级流量"],
    "gzs": ["工作室"],
    "yjjc": ["一骑绝尘"],
    "yjgj": ["有句讲句"],
    "yx": ["营销"],
    "hyh": ["后援会"],
    "wf": ["唯粉"],
    "cp": ["处对象", "配对CP", "情侣"],
    "cpf": ["CP粉"],
    "bg": ["男女恋爱", "背景"],
    "bl": ["男同性恋", "耽美"],
    "gl": ["女同性恋", "百合"],
    "be": ["坏结局", "悲了"],
    "he": ["好结局", "和了"],
    "oe": ["开放结局"],
    "ootd": ["今日穿搭"],
    "ootw": ["本周穿搭"],
    "ootn": ["今晚穿搭"],
    "motd": ["今日妆容"],
    "grwm": ["跟我一起准备", "get ready with me"],
    "mlbb": ["像自己唇色但更好看的口红", "my lips but better"],
    "plog": ["图片博客"],
    "vlog": ["视频博客"],
    "bgm": ["背景音乐"],
    "ost": ["影视原声"],
    "pv": ["宣传视频"],
    "mv": ["音乐视频"],
    "cv": ["声优", "配音演员"],
    "cos": ["角色扮演"],
    "jk": ["女子高中生制服"],
    "vtuber": ["虚拟主播"],
    "vup": ["虚拟UP主"],
    "acg": ["二次元文化"],
    "gal": ["美少女游戏"],
    "rpg": ["角色扮演游戏"],
    "slg": ["策略游戏"],
    "fps": ["第一人称射击游戏"],
    "moba": ["多人在线战术竞技游戏"],
    "mmo": ["大型多人在线游戏"],
    "mmorpg": ["大型多人在线角色扮演游戏"],
    "rts": ["即时战略游戏"],
    "pve": ["玩家对战环境"],
    "pvp": ["玩家对战玩家"],
    "npc": ["非玩家角色"],
    "boss": ["首领"],
    "buff": ["增益效果"],
    "nerf": ["削弱"],
    "op": ["过强", "片头曲"],
    "gg": ["完蛋了", "good game"],
    "ez": ["简单", "easy"],
    "carry": ["带飞"],
    "adc": ["射手", "物理输出核心"],
    "ap": ["法术输出核心"],
    "apc": ["法术输出核心"],
    "sup": ["辅助"],
    "jg": ["打野"],
    "mid": ["中路"],
    "top": ["上路"],
    "bot": ["下路"],
    "gank": ["抓人"],
    "kda": ["击杀死亡助攻比"],
    "afk": ["挂机", "离开键盘"],
    "lag": ["卡顿"],
    "ping": ["网络延迟"],
    "emo": ["情绪低落"],
    "pua": ["精神控制"],
    "kpi": ["关键绩效指标"],
    "okr": ["目标与关键结果"],
    "cpu": ["中央处理器", "洗脑"],
    "gpu": ["显卡"],
    "ddl": ["截止日期", "deadline"],
    "todo": ["待办事项"],
    "plz": ["请", "please"],
    "thx": ["谢谢", "thanks"],
    "btw": ["顺便说一句"],
    "fyi": ["供你参考"],
    "asap": ["尽快"],
    "lol": ["大笑"],
    "brb": ["马上回来"],
    "omg": ["天哪"],
    "idk": ["我不知道"],
    "tbh": ["说实话"],
    "smh": ["摇头"],
    "fomo": ["害怕错过"],
    "yolo": ["你只活一次"],
    "xswl": ["笑死我了"],
    "xmsl": ["羡慕死了"],
    "wsl": ["我死了", "我酸了"],
    "wswl": ["笑死我了"],
    "yqzh": ["疫情之后"],
    "ky": ["没眼力", "不会读空气"],
    "prpr": ["舔屏"],
    "soga": ["原来如此"],
    "nbcs": ["没人在乎"],
    "ikun": ["蔡徐坤粉丝"],
    "cxk": ["蔡徐坤"],
    "jk": ["女高中生制服"],
    "xhs": ["小红书"],
    "tb": ["淘宝"],
    "jd": ["京东"],
    "pdd": ["拼多多"],
    "pxx": ["拼多多"],
    "zfb": ["支付宝"],
    "yhk": ["银行卡"],
    "sfz": ["身份证"],
    "gzh": ["公众号"],
    "vx": ["微信"],
    "wx": ["微信"],
    "wb": ["微博"],
    "pyq": ["朋友圈"],
    "kfc": ["肯德基", "疯狂星期四"],
    "mxbc": ["蜜雪冰城"],
    "nt": ["脑瘫"],
    "rnmtq": ["日你妈退钱"],
    "tmd": ["他妈的"],
    "tnnd": ["他奶奶的"],
}


def guess(words):
    body = json.dumps({"text": " ".join(words)}, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(
        "https://lab.magiconch.com/api/nbnhhsh/guess",
        data=body,
        headers={
            "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) DadaIME-dict-builder",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=25) as resp:
        return json.loads(resp.read().decode("utf-8"))


results = {}
for i in range(0, len(candidates), 20):
    batch = candidates[i : i + 20]
    try:
        rows = guess(batch)
    except Exception as e:
        print(f"batch {i} failed: {e}")
        rows = []
    for row in rows:
        name = (row.get("name") or "").strip().lower()
        trans = [str(x).strip() for x in (row.get("trans") or []) if str(x).strip()]
        if name:
            results[name] = trans
    time.sleep(0.25)

# 清洗接口释义：去括号注释/超长/明显垃圾，保留前 3 条
COMMON_ENGLISH = {
    "no", "be", "he", "top", "mid", "bot", "sup", "lag", "ping", "boss", "base",
    "push", "sync", "offer", "leader", "carry", "idol", "vlog", "plog", "cos",
    "todo", "ddl", "thx", "plz", "btw", "asap", "fyi", "imo", "imho", "lol",
    "brb", "omg", "idk", "irl", "tbh", "smh", "fomo", "yolo", "wtf", "stfu",
}
OFFENSIVE = {"nmsl", "rnm", "rnmtq", "tmd", "tnnd", "tnd", "nt", "md", "xjb", "sb", "cnm"}


def clean_trans(name, items):
    out = []
    seen = set()
    for s in items:
        s = re.sub(r"[（(].*?[）)]", "", s).strip()
        s = re.sub(r"\s+", " ", s)
        if not s or len(s) > 20:
            continue
        if s.lower() == name or s.lower() in {"x"}:
            continue
        if s in seen:
            continue
        # 过滤露骨/辱骂类噪音（保留正常的黑话条目）
        if any(bad in s for bad in ["他妈", "日你", "你妈", "操你", "下面", "射了"]):
            continue
        seen.add(s)
        out.append(s)
    return out[:3]


final = {}
for name, items in results.items():
    if name in COMMON_ENGLISH or name in OFFENSIVE or name.isdigit():
        continue
    cleaned = clean_trans(name, items)
    if cleaned:
        # 接口票数第一通常最常用，避免把生僻/错义堆进词库
        final[name] = cleaned[:1]
for name, items in MANUAL.items():
    if name in final:
        merged = []
        for s in items + final[name]:
            if s not in merged:
                merged.append(s)
        final[name] = merged[:2]
    else:
        final[name] = items[:2]

# 输出：文件名、版本、声明；每行 缩写\t释义\t权重（同缩写按权重降序）
OUT.parent.mkdir(parents=True, exist_ok=True)
lines = [
    "---",
    "name: slang",
    'version: "2026.12"',
    "sort: by_weight",
    "use_preset_vocabulary: false",
    "# 黑话词库：网络缩写 / 饭圈 / 游戏 / 二次元 / 职场黑话（设置程序「词库管理」可开关）",
    "# 数据来源：公开的 nbnhhsh 缩写翻译接口 + 项目人工整理；格式：缩写 \\t 释义 \\t 权重",
    "---",
    "",
]
count = 0
for name in sorted(final):
    for rank, meaning in enumerate(final[name]):
        weight = 200 - rank * 40
        lines.append(f"{name}\t{meaning}\t{weight}")
        count += 1
OUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
print(f"wrote {OUT} entries={len(final)} meanings={count} candidates={len(candidates)}")