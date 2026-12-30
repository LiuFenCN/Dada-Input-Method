# 哒哒输入法（DadaIME）

> 🔗 项目介绍页：https://liufencn.github.io/Dada-Input-Method/  
> 🎬 开发者 B 站主页（设计理念 / 版本更新记录）：https://space.bilibili.com/37411464  
> 💬 QQ 交流群：369748859 · [点击链接加入群聊【点满兴趣的冒险者公会】](https://qm.qq.com/q/rVih1yqIIU)

一款**自研解码核**的跨平台中文输入法，覆盖 **Windows**、**Android** 与 **Linux** 三端。

哒哒坚持**全链路离线运行**与**本地自学习**：不依赖云端，不采集输入内容，候选会随着你的使用习惯逐步调整，越用越顺手。

## 🌱 设计理念

- **输入法应该适应人**：每个人的表达习惯不同。哒哒在本机记录上屏与点选结果，动态提高常用结果的权重，把经常用的词前置。
- **隐私优先**：无账号、无云端上传；统计只保存在本机，可随时关闭或清空，不参与多设备同步。
- **三端一致**：Windows、Android 与 Linux 共用同一套自研解码核与个人词库格式，换设备也能延续习惯。
- **克制、即时**：设置保存即生效，不打扰写作与游戏。

## ✨ 核心特性

### 🌱 自学习与词库

- 本机记录输入与选择，动态调整候选权重，让常用词越来越靠前。
- 支持个人词库合并重复词条与拆分标签去重，减少重复记录。
- 支持导入 `.dict.yaml` 词库，管理、启用或删除自定义词库；每个词库显示词条数量。
- 长期本机实测：候选点选命中率约 **93%**。所有统计仅留本机，可在设置中关闭或清空。

### ⌨️ 输入方案

- **Windows**：全拼 / 双拼（小鹤、自然码、ABC、微软、搜狗、紫光、星空、首道）/ 五笔 86；支持邻键纠错与多音字权重。
- **Android**：全拼 / 双拼（含首道、九键双拼）/ 九键（T9）/ 14 键双拼 / 笔画 / 英文 / 乱序；支持 8 套辅助码、邻键纠错与多音字权重。
- **Linux**：全拼 / 双拼 / 五笔 86，`Shift` 循环切换。

### 🎯 常用语 · 触发文本

- 输入触发文本即可出现对应常用语；一个触发文本可绑定多条常用语，一条常用语也可绑定多个触发文本。
- 支持任意符号触发（如 `@`、`#`）与全角 / 半角归一化。
- 设置界面内置「添加预置」，常用邮箱、地址等模板一键填充，随时修改。
- Windows 与 Android 均支持。

### 📊 输入统计

- 统计累计字数、今日字数、连续输入天数、速度、平均每字按键数与候选命中率。
- 提供近 30 天趋势与高频词 Top 20，供个人回顾使用。
- **只存本机、可关闭、可清空**，不上传云端，不参与多设备同步。

### 🎨 外观主题

- 内置 40+ 套配色方案（含搜狗风格、微信风格、暗黑、治愈喵岛、动森、终末地、液态玻璃、莱茵白昼 / 莱茵深夜等），一键切换。
- 配色整体作用于候选窗、组字区与设置界面；方案卡片展示真实色板，选择即见效果。
- 支持 16 个色彩通道自定义与取色器 / HEX 调色；候选窗字体可读取系统已安装字体。
- 支持日间 / 夜间自动切换。

### 📋 跨设备互传

- 同一局域网内配对后同步剪贴板（文本、图片与文件）与个人词库，无需账号、不经过云端。
- Windows 可指定文件 / 图片接收目录；Android 接收的图片进入相册、文件进入下载目录。
- 配对需要用户确认，支持逐台移除。

### 🖱️ 按键提示与打字音效

- 实时显示按键，支持多键历史（最多 5 个）、四种键帽皮肤与鼠标点击 / 滚轮提示。
- 位置、停留时长、透明度、字号、颜色等均可调。
- 内置默认按键音，也可指定任意 WAV 文件。

### 🎮 游戏兼容

- 适配 Unreal Engine、Unity、Godot 等常见游戏窗口，游戏内支持中文输入、候选选择与联想。
- 不抢占移动、技能等常规游戏按键；未进入输入状态时不拦截键盘操作。
- 独占全屏下第三方候选窗可能被游戏画面遮挡，建议使用无边框全屏或窗口化模式。

### 🔐 隐私与安全

- **全离线运行**：输入内容不采集、不上传云端。
- **敏感输入保护**：密码、支付、验证码等输入场景自动保护，不组词、不弹候选、不学习、不计入统计。
- **统计与词库仅本机保存**：可随时关闭、清空或删除；跨设备传输仅限用户主动配对的设备。
- **源码开放透明**：仓库以 LiuFenCN NonCommercial Attribution License 1.0 开放源码，欢迎审阅与反馈；非商业用途免费，商业用途需取得作者书面授权。

## ⌨️ 快捷键（Windows）

| 功能 | 快捷键 |
|---|---|
| 中英文切换 | `Ctrl+Space` |
| 中英文标点切换 | `Shift`（中文态快速按一下）或 `Ctrl+.` |
| 繁体输出 | `Ctrl+Shift+F` |
| 全角 / 半角 | `Shift+Space` |
| 手写板 | `Ctrl+Alt+H` |
| 候选翻页 | `PageUp` / `PageDown` / 方向键 / `-` / `=` / `+` |

模式切换时，候选窗会显示对应状态提示。

## 📦 下载

三端安装包统一发布在 [GitHub Release · v410](https://github.com/LiuFenCN/Dada-Input-Method/releases/tag/v410)：

| 平台 | 安装包 | 版本 |
|---|---|---|
| Windows 10 / 11 | [`DadaSetup-v410-202612310635.exe`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v410/DadaSetup-v410-202612310635.exe) | v410 |
| Windows 便携版 | [`dadashurufa-win-v410-202612310636-portable.zip`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v410/dadashurufa-win-v410-202612310636-portable.zip) | v410 |
| Android 9+ | [`dadashurufa-ime_12310537_release.apk`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v410/dadashurufa-ime_12310537_release.apk) | 20261231.0537 |
| Linux（Fedora 45 x86_64 · KDE Wayland） | [`dadashurufa-0.1.4-1.fc45.x86_64.rpm`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v410/dadashurufa-0.1.4-1.fc45.x86_64.rpm) | 0.1.4（沿用旧包） |

Linux 安装：`sudo dnf install ./dadashurufa-0.1.4-1.fc45.x86_64.rpm`，装完重启输入法服务或重新登录即可生效。

> 所有平台均离线运行；统计只保存在本机，可在设置中关闭或清空。

## 📄 协议与致谢

- **主许可证**：仓库根目录 [`LICENSE`](LICENSE)（**LiuFenCN NonCommercial Attribution License 1.0**，基于 PolyForm Noncommercial 1.0.0 + Additional Attribution Terms）：非商业用途免费，分发副本及产品界面 / 关于页须展示仓库、作者和联系方式；商业用途需事先取得作者书面授权。完整条款见 `LICENSE`，版权声明见 `NOTICE`，商业授权见 `COMMERCIAL.md`，中文导读见 `LICENSE.zh-CN.md`，变更说明见 `LICENSE-CHANGE.md`。
- **使用限制**：不向 Anthropic 及其关联方授予任何许可；不得用于宣扬、支持、美化、辩解或传播军国主义、日本军国主义、侵略战争、战争罪、反人类罪、恐怖主义等目的。详见 `LICENSE` 第 6、7 条。
- **旧版本**：2026-12-30 之前发布的版本仍按其发布时的 GNU AGPL-3.0 授权，已授予的权利不可撤销。
- 词库由宽松许可数据（THUOCL、jieba 词频、pinyin-data / phrase-pinyin-data 等，MIT）自建生成，第三方说明见 [`docs/THIRD_PARTY.md`](docs/THIRD_PARTY.md)。
- 功能设计参考公开实现，**代码为自研，不包含 GPL 组件的发行**；第三方组件与许可证见 `licenses/`。