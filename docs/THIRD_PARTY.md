# 第三方组件与数据源

## 词库生成输入（tools/dictgen/data/raw）

| 来源 | 许可 | 用途 |
|------|------|------|
| [THUOCL](https://github.com/thunlp/THUOCL) | MIT | 成语/地名/人名/IT/医学/财经/法律/诗词等 |
| [jieba](https://github.com/fxsjy/jieba) 词频 | MIT | 常用词与词频 |
| [pinyin-data](https://github.com/mozillazg/python-pinyin) / phrase-pinyin-data | MIT | 单字/词组拼音 |
| mapull 词表 | 项目内 raw 数据 | 补充词（使用前请再核对来源许可） |

输出：`core.dict`、`idiom.dict`、`place.dict`、`name.dict`、`tech.dict`、`poem.dict`  
上述输出用于发行时，应保留本文件与 MIT 许可副本。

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
