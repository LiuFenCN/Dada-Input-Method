# 词库 GPL 风险与换源计划

## 含 GPL/雾凇来源的词库（需换源或重建）

| 文件 | 线索 | 建议 |
|------|------|------|
| `base.dict.yaml` | 头注释 `iDvel/rime-ice`，含 THUOCL/清华/常用词表等 | **优先换源**：自建词表 + 公有领域/可商用语料 |
| `8105.dict.yaml` | `iDvel/rime-ice` | 常用字表可用国标字表自行生成 |
| `en.dict.yaml` / `en_ext.dict.yaml` | `iDvel/rime-ice` | **已删除**（v382）；英文改用自建 `en_builtin.dict.yaml`（2218 词，源自项目自带 `src/decoder/en_common.txt`） |
| `core.dict` / `idiom.dict` 等二进制 | 若由上述 yaml 编译 | 随源换源后重编 |

## 已换源 / 可保留

- `wubi86.dict.yaml`：五笔 86 码表，v382 起**不是 rime/rime-wubi 的 LGPL 版本**，
  而是由 `definite/ibus-table-chinese` 的 `wubi-jidian86.txt`（极点五笔 86 · 极爽词库 6.0，
  原表作者 Wozy）转换而来，授权 `LICENSE = Freely redistributable without restriction`。
  与旧 rime 表逐条比对：131916 条共有词中 131914 条编码一致，仅 2 个生僻字不同。
  **随包发布（三端五笔必需）**，`scripts/gpl/verify_apk_v4.py` 的 `[H]` 项断言其在包内。
- `en_builtin.dict.yaml`：自建英文基础词表（2218 词，自有数据，无第三方许可）
- `stroke.dict.yaml`：笔画
- `custom_phrases.dict.yaml` / `user_dict.yaml`：**用户数据，禁止并入发行许可争议**
- 自研 `zh_en.txt` 等翻译词典：随仓库自研许可

## 换源步骤（建议）

1. 建立 `data/decoder_v2/`：只放许可清晰的词表  
2. 用 `tools/dictgen` 从 yaml 编译 `core.dict`  
3. 设置里启用 v2 目录，引擎 `DICT_DIR` 切换  
4. 自学习 `user_dict.yaml` 格式保持不变、继续叠加  

## 法律口径

- 发行包不得包含 **rime-ice / weasel / librime(GPL 部分)**  
- 文档避免写「基于 Rime/Weasel」，改为「功能参考、实现自研」  
- 自研部分适用 `LICENSE`（AGPL-3.0，2026-10-13 换约）  
