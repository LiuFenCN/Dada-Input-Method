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
| `stroke.dict.yaml`（3.5 MB） | 🔴 **第三方、无许可声明**：主码表源自台湾国发会「CNS11643 全字库」，附码表源自北大中文论坛，Rime 方案由 四季的風 / 雪齋 / Kunki Chou 整理，Ext J 扩充数据来自宋天 | 笔画输入依赖它；见 COMPLIANCE 待决策清单 |

输出用于发行时应保留本文件与 MIT 许可副本。

## 平台 / 库

| 组件 | 许可 | 说明 |
|------|------|------|
| windows-rs | MIT/Apache | Windows API 绑定 |
| YuyanIME / yuyansdk | BSD-3 | Android 参考 |

## 仅开发对照（勿发行）

| 路径 | 许可 |
|------|------|
| weasel / WeaselTSF | GPL-3.0 |
| rime-ice 词库 | GPL-3.0 |
| _keyviz_ref | GPL-3.0 |

## 用户数据

- `user_dict.yaml`：用户自学习，**不属于发行许可范围内的第三方代码**；须随用户本机保留。
