# 第三方组件与数据源

## 词库生成输入（tools/dictgen/data/raw）

采集脚本是 **`tools/dictgen/scripts/fetch_raw.py`**（不是 `scripts/fetch_raw.py`；
`.gitignore` 的注释里那个旧路径写错了）。raw 数据按 `.gitignore`
（`/tools/dictgen/data/raw/`）不入库，重建词库跑这一个脚本即可，
**别改文件名**——dictgen 与脚本都按固定文件名对应。

| 本地文件名 | 来源 | 许可 | 用途 |
|---|---|---|---|
| `jieba_dict.txt`（5.1 MB） | [jieba](https://github.com/fxsjy/jieba) 的 `dict.txt` | MIT | 常用词与词频 |
| `pinyin_char.txt`（354 KB） | pypinyin → [pinyin-data](https://github.com/mozillazg/pinyin-data) | MIT | 单字读音（词组共现过滤多音字） |
| `pinyin_phrase.txt`（1.1 MB） | pypinyin → [phrase-pinyin-data](https://github.com/mozillazg/phrase-pinyin-data) | MIT | 词组读音 |
| `thuocl/*.txt` | [THUOCL](https://github.com/thunlp/THUOCL) | MIT（`LICENSE` 一并下载到 `thuocl/`） | 9 个领域分类词表 |
| `mapull_word.txt`（5.9 MB） | [mapull/chinese-dictionary](https://github.com/mapull/chinese-dictionary) 的 `word/word.json` | MIT（仓库声明 Copyright (c) 2021 码谱） | 补充现代词汇广度 |

**mapull 的取用边界（已核对脚本行为）**：`fetch_raw.py` 从 63 MB 的 `word.json` 里
**只取 `word` 字段**（纯汉字 2~8 字词），**拼音用 pypinyin 重新生成**，
该库自带的 `pinyin` / `explanation`（汉语释义）**完全未使用、也从未入库**。
风险提示：有第三方文章称该数据集源自 **CC-CEDICT**（CC BY-SA，需署名且传染），
但仓库自身声明 MIT，未见 CC-CEDICT 署名要求；两者的分歧**未证实**。
当前立场：**只取词表这一事实本身就是最有效的缓解**（词表作为事实集合可版权性很弱），
但若将来要用它的释义或带调拼音，必须先解决这个分歧。

## 词库产物

| 产物 | 来源 | 说明 |
|---|---|---|
| `core.dict`（2.5 MB） | dictgen 编译上表 | 单字 + 常用词，引擎启动同步加载 |
| `core_rare.dict`（11.5 MB） | **同一个 dictgen 编译的同批词**，按词频阈值切出的低频分层 | 后台线程分块加载；**不是独立数据源**，许可随上表 |
| `idiom/place/name/tech/poem.dict` | dictgen 编译 THUOCL 分类库 | 可选分类词库 |
| `net.dict.yaml`（1.1 KB） | **项目自研**，手工收录网络热词（词\t拼音\t词频） | 设置页「词库管理」可开关 |
| `slang.dict.yaml` | **项目自研整理**：公开的 nbnhhsh（能不能好好说话）缩写翻译接口查询结果 + 人工校对补充（缩写\t释义\t权重） | 「黑话词库」可选词库；仅精确命中缩写时在英文直输回显后给出中文释义 |
| `stroke.dict.yaml`（3.5 MB） | 🔴 **第三方、无许可声明**：主码表源自台湾国发会「CNS11643 全字库」，附码表源自北大中文论坛，Rime 方案由 四季的風 / 雪齋 / Kunki Chou 整理，Ext J 扩充数据来自宋天 | 笔画输入依赖它；见 COMPLIANCE 待决策清单 |

输出用于发行时应保留本文件与 MIT 许可副本。

## 🔴 `stroke.dict.yaml` 留证（随包发行，许可未决）

**决策（2026-10-12）**：暂保留。笔画功能实际使用率远低于拼音，且风险性质是
**"未知"而非"已确认 GPL"**；在对外商用发行前必须落定。

**PC 端不装**（2026-10-12 定：PC 不做笔画/九键）：Windows 安装器
（`DadaIME_setup.nsi`）本就在 Delete `stroke.dict.yaml` 与 t9/stroke 两个 schema；
Linux `install_dev.sh` 同日对齐（跳过 + 清理旧安装残留）。⇒ 该文件**目前只随安卓包发行**，
所以下面的许可落定工作只对**安卓对外发行**是阻塞项。

文件头**原文照抄**（这是唯一的来源凭据，勿删勿改写）：

```
# Rime dictionary: stroke
# 五筆畫
# h,s,p,n,z 代表橫、豎、撇、捺、折
#
# 主碼表源自行政院國家發展委員會，CNS11643中文標準交換碼全字庫網站，http://www.cns11643.gov.tw。
# 由 Kunki Chou 整理
#
# 附碼表源自北大中文論壇
# 由孙海峰, 徐孟罗, 唐捺之, 谢振斌諸君整理
#
# 四季的風, 雪齋, Kunki Chou 製作 Rime 輸入方案
#
# 超集擴充數據（至 Ext J）來自宋天
```

| 组成 | 来源 | 许可状况 |
|---|---|---|
| 主码表 | 台湾行政院国发会 **CNS11643 全字库**（政府开放数据） | ✅ 政府资料开放授权条款（OGDL-Taiwan-1.0）→ 可商用，**须署名**（已在本文档登记，但**尚未写进产品致谢**——待办） |
| 附码表 | **北大中文论坛**，孙海峰/徐孟罗/唐捺之/谢振斌整理 | 🔴 无任何许可声明 |
| Rime 方案整理 | 四季的風 / 雪齋 / Kunki Chou | 🔴 无任何许可声明（Rime 生态多为 GPL 系） |
| Ext J 扩充（超集） | 宋天 | 🔴 无任何许可声明 |

三个 🔴 部分合计构成文件的相当比例，**不能靠"主码表可用"覆盖**。
待办（择一）：① 向 Rime stroke 方案整理者取得授权；② 只保留 CNS11643 部分，
自建其余字的笔画序列（需生成脚本 + 实机验证笔画输入不回归）；③ 找到可商用笔画数据换源。

## 平台 / 库

| 组件 | 许可 | 说明 |
|------|------|------|
| windows-rs | MIT/Apache | Windows API 绑定 |

## 仅开发对照（勿发行）

| 路径 | 许可 |
|------|------|
| weasel / WeaselTSF | GPL-3.0 |
| rime-ice 词库 | GPL-3.0 |
| _keyviz_ref | GPL-3.0 |

## 用户数据

- `user_dict.yaml`：用户自学习，**不属于发行许可范围内的第三方代码**；须随用户本机保留。
