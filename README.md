# 哒哒输入法（DadaIME）

> 🔗 项目介绍页（含 B 站宣发片）：https://liufencn.github.io/Dada-Input-Method/  
> 🎬 开发者 B 站主页（设计理念 / 版本更新记录）：https://space.bilibili.com/37411464  
> 💬 QQ 交流群：369748859 · [点击链接加入群聊【点满兴趣的冒险者公会】](https://qm.qq.com/q/rVih1yqIIU)

一款**自研解码核**的跨平台中文输入法，覆盖 **Windows**、**Android** 与 **Linux** 三端。

哒哒输入法由**自研 Rust 解码核**（`ime-core`）驱动：Windows 走自研 TSF 壳（`dada_tsf` / `dada_engine`），Android 走 JNI + dadaime-sdk 框架，Linux 走 IBus（`ime-linux/`：`dada-ibus` / `dada-panel` / `dada-keyviz`）。词库由宽松许可数据（MIT 的 THUOCL / jieba 词频 / pinyin-data 等）经 `tools/dictgen` 自建生成。功能设计参考公开实现，**代码为自研，不包含 GPL 组件的发行**。

## 🌱 自学习输入法

哒哒的设计理念是**让输入法跟着你的表达习惯一起进步**：本地记录每次上屏与点选结果，动态提高你常用结果的权重，把经常使用的词前置。个人词库只保存在本机；统计只落 `data/input_stats.json`，可随时关闭或清空，不上传云端，也不参与多设备同步。

以下为作者本机 2026-09-26 — 2026-12-29 的真实使用统计：

| 指标 | 数值 |
|---|---|
| 连续使用 | 94 天 |
| 累计上屏 | 256,148 字 |
| 候选点选命中率 | 93.0%（4,104 / 4,413） |
| 个人词库词条 | 18,921 条 |
| 累计提交按键 | 730,561 次 |

近期版本（v398 — v409）围绕自学习与中文输入体验持续改进：14 键双拼、8 套辅助码、邻键纠错、多音字权重、P1 小模型重排、常用语前缀联想、剪贴板智能拆分、三空格快捷翻译、空格键内联声纹语音、`xian` 单音节首选修复、PC / Android 紧凑设置布局，以及内置**莱茵白昼 / 莱茵深夜**主题与 GitHub 在线更新。

---

## 📦 下载

三端安装包统一发布在同一个 [GitHub Release · v409](https://github.com/LiuFenCN/Dada-Input-Method/releases/tag/v409)：

| 平台 | 安装包 | 版本 |
|---|---|---|
| Windows 10 / 11 | [`DadaSetup-v409-202612282307.exe`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v409/DadaSetup-v409-202612282307.exe) | v409 |
| Windows 便携版 | [`dadashurufa-win-v409-202612282308-portable.zip`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v409/dadashurufa-win-v409-202612282308-portable.zip) | v409 |
| Android | [`dadashurufa-ime_12282230_release.apk`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v409/dadashurufa-ime_12282230_release.apk) | 20261228.2230 |
| Linux（Fedora 45 x86_64 · KDE Wayland / IBus） | [`dadashurufa-0.1.4-1.fc45.x86_64.rpm`](https://github.com/LiuFenCN/Dada-Input-Method/releases/download/v409/dadashurufa-0.1.4-1.fc45.x86_64.rpm) | 0.1.4（沿用旧包） |

Linux 安装：`sudo dnf install ./dadashurufa-0.1.4-1.fc45.x86_64.rpm`（或 `sudo rpm -Uvh …`），装完重启 IBus 或注销重登生效。

> 全离线运行：输入内容不采集、不上传云端，只为输入而存在。**统计只落本机**
> （`data/input_stats.json`），可在设置里一键关闭或清空，不参与多设备同步。

---

## ✨ 核心特性

### 🎯 常用语 · 触发文本
不再纠结"编码"概念——输入**触发文本**即出候选词条，**一个触发文本可对应多条常用语，一条常用语也可绑定多个触发文本**：

| 触发文本 | 候选词条 |
|---|---|
| `@` | `qq.com`、`163.com`、`gmail.com`… |
| `em`（或 `@`） | `邮箱地址`、`工作邮箱`… |
| `qq` | `QQ号`、`qq.com`… |
| `addr` | `收货地址`、`公司地址`… |

- 触发文本支持任意符号（`@`、`#` 等），支持**全角/半角归一化**（中文态输入 `@` 存成全角也能命中）
- 设置界面内置「**添加预置**」，一键填充常用模板，随时修改
- 输入触发文本后，候选窗即时列出全部词条，点选即上屏（Win 端与 Android 端均支持）

### 📊 输入统计 · 字数 / 词频 / 速度
回答「我到底打了多少字」：

- **字数**：累计、今日、连续输入天数；近 30 天柱状图 + 今日 24 小时时段分布
- **速度**：60 秒滚动窗口的实时「字/分钟」、今日峰值
- **效率**：平均每字按键数、候选命中率（点选次数 / 上屏次数）
- **词频**：高频词 Top 20（观察用；候选排序仍走解码核自己的词频/自学习）
- 口径：字数 = 上屏文本的非空白字符；词频按一次上屏为一个词条
- **只在本机**：`data/input_stats.json`，设置页可关闭 / 清空，不进同步通道
- **只读接口**：引擎在 `127.0.0.1:5558` 暴露 `/stats`（全量）与 `/stats/live`（轻量），
  供外部挂件（如 BongoCat 的「哒哒输入统计」插件）联动，接口不含任何上屏内容
  （插件源码见 BongoCat 项目的 `plugins/dada-stats`）

### 🎨 配色方案 · 整体换肤
配色是一个**整体主题**，同步作用于**候选窗、组字区、设置界面**等全部界面：

- 内置 40+ 套预设方案（搜狗风格、微信风格、暗黑、治愈喵岛、动森、终末地、液态玻璃、莱茵白昼 / 莱茵深夜等），一键切换
- **真实颜色预览**：方案卡片直接渲染该主题的真实色板（背景/高亮/候选/注释色条），选择即见效果
- 方案列表**限高滚动**，大量方案也不撑爆页面
- **自由编辑**：16 个色彩通道（背景/候选/高亮/序号/注释等）支持取色器与 HEX 精确调色，自定义方案

### 📋 跨设备剪贴板 & 文件接收
- **跨设备剪贴板同步**：同一局域网内多设备文本互通
- **文件/图片接收目录**（Win 端）：可在设置中指定接收目录，从其他设备直接传输图片与文件到指定文件夹，彻底解决"图片/文件粘贴不进文件夹"的痛点
- Android 端：接收的图片保存至相册、文件保存至下载目录

### ⌨️ 快捷键体系
| 功能 | 快捷键 |
|---|---|
| 中英文切换 | `Ctrl+Space`（系统级输入法开关，始终启用） |
| 中英文标点切换 | `Shift`（快速按一下；中文态生效）或 `Ctrl+.`，切换时候选窗显示「中文标点 / 英文标点」提示 |
| 繁体输出 | `Ctrl+Shift+F`，切换时显示「繁体输出 / 简体输出」提示 |
| 全角/半角 | `Shift+Space`（系统级，全角字符占两个英文字符宽度） |
| 候选翻页 | `PageUp`/`PageDown`/方向键/`-`/`=`/`+` |

> 模式切换（中英/标点/繁体）均带**候选窗提示**，不再"切了没反馈"。

### 🖱️ 按键可视化（内置 Keyviz 风格）
在屏幕角落实时显示你按下的按键，适合教学、演示、直播场景：

- **多按键历史**：连续按键**从左到右**依次显示多个键帽（最多 5 个），不再是只闪最新一个
- **键帽皮肤**：极简 / 笔记本 / 超薄 / PBT 四种键帽样式可切换（Keyviz 同款皮肤）
- **鼠标跟踪**：光标旁显示鼠标图形——左/右键点击、滚轮滚动实时高亮（官方复刻样式，无背景无边框）
- **鼠标常驻跟随**：指示器一直跟随光标移动，停止移动后自动淡出；指示器大小可调
- 全局键盘钩子 + 半透明气泡，**纯 Rust 实现**（`keyviz-rust/`，手写 Win32 FFI，零第三方依赖）
- 设置「按键提示」页签完整管理：位置 / 停留时长 / 透明度 / 键帽皮肤 / 字号 / 颜色 / 鼠标跟踪 / 动画 / 输入滤波

### 🔢 候选布局
候选数量、候选行距、序号等均可调，支持 9 候选等更多候选数，翻页不漂移。

### 🎧 打字音效
内置默认机械键音（`data/key_tick.wav`），也可指定任意 WAV 文件。

### 🗂️ 词库管理
- 每个词库（自学习/雾凇拼音/可选分类/自定义）显示**具体词条数**
- 支持导入 .dict.yaml 词库、浏览/删除词条、启用/禁用、自定义词库删除
- 自学习词库支持**合并重复词条**（按钮在词条页顶部）：连续同字归一（啊啊啊…→啊啊）、丢弃「单音节→单字」噪声；只被唯一更长词包含的短词折进长词的**拆分标签**（一条记录保留多种切法，如 `我们|一起出去玩`、`我们一起|出去玩`），词频并入长词，短拼音仍按拆分片段准确命中；有多个分支的公共前缀和固定词保留。记忆层同步去重，新学短词不再与长词并存

### 🎛️ 设置界面
- 所有设置卡片支持**点击折叠**，长设置页不再需要疯狂滚动
- 设置保存后即时生效（无需重启输入法）

---

## 🖥️ Windows 端

- **架构**：自研 TSF 壳（`dada_tsf`）+ 自研 Rust 解码核（`ime_core` / `dada_engine`）+ 设置程序（`ime-settings`）
- **输入方案**：全拼 / 双拼（小鹤、自然码、ABC、微软、搜狗、紫光、星空、首道）/ 其他方案（五笔86）；支持邻键纠错与多音字权重；候选窗在双拼下不再显示「双拼」前置标签；设置页以紧凑多列卡片展示输入方案
- **敏感输入保护**：密码、支付、验证码框自动直通英文，不组词、不弹候选、不学习、不计入统计（可在外观定制中关闭）
- **设置程序**：现代化 Web 界面（WebView2），支持全局搜索直达设置项，涵盖外观配色、常用语、剪贴板、快捷键、词库、输入方案等
- **隐藏窗口**：后端服务以隐藏窗口运行，打开设置不再弹出 cmd 黑框

### 🎮 游戏与引擎兼容

| 引擎 | 文本输入通路 | 哒哒的支持方式 |
|---|---|---|
| Unreal Engine（含堡垒之夜） | Slate 走 TSF，加载当前输入法的 TIP DLL | 正常环境走自研 TSF 壳；反作弊拦截第三方 TIP 加载时自动切到游戏通道 |
| Unity（Windows 独立版） | 传统 IMM32（`ImmGetContext` / `WM_IME_*`） | 不依赖引擎 IME：游戏通道（全局键盘钩子 + 进程外候选窗 + 字符上屏） |
| Godot（Windows 独立版） | IMM32（`ImmGetContext` / `WM_IME_*`） | 同上，游戏通道 |

**游戏通道工作方式**（设置 → 外观 → 游戏模式开启，默认开启）：

1. 未进入输入态时**一个键都不拦**，WASD/技能键原样交给游戏；
2. 在游戏里按 **Enter**（开聊天框），或**直接用鼠标点击聊天输入框**（系统光标变成“工”字形 I-beam 时），布防 15 秒，期间第一个字母/数字开始接管；布防期内按 Shift/退格/空格等不会撤销布防（只有 Esc、超时，或点击非文本框区域撤销）；
3. 候选与桌面候选窗完全一致：默认单行显示 `PageSize` 个候选（当前 9 个），**按 `-` 或 `=` 首次展开成 5 行 × 9 列网格**（展开后每行序号重新从 1 到 9）；展开态里 `=` / `-` 上下移行（移出第 5 行/第 1 行时向引擎翻下一块/上一块 45 条候选并跳到首行/末行），方向键 / Tab / PgUp / PgDn 在网格里移动高亮并自动跨块翻页，**数字键 1–9 选当前行第 N 个，空格选当前高亮**；未展开时方向键左右移动高亮，选词后自动收回单行；联想词按数字选、空格正常打空格；常用语触发态数字交给引擎继续拼触发词；
4. **内联拼音**：游戏通道是进程外接管，无法像 TSF 那样直接把组字串塞进输入框；因此在组词过程中把拼音实时打进游戏输入框（只对变化的后缀退格/补字），选词时先退格删掉拼音再上屏中文，取消时删掉拼音 —— 观感与普通窗口一致（拼音在输入框，候选窗只显示候选）；
5. 选词后优先 `SendInput(KEYEVENTF_UNICODE)` 上屏；被反作弊或权限挡住时自动退回 `WM_CHAR` 投递到前台焦点窗口（UE / Unity / Godot 的文本框都从 WM_CHAR 收字符）；
6. 按 **Enter** 发送（先上屏文本再补发 Enter）或 **Esc** 取消组词（聊天框保持打开；非组词态 Esc 才关闭聊天框）；**发送后聊天框若还开着，直接继续打字即可自动接管**（按系统光标是否可见区分聊天界面与正常游玩，不会吃掉游戏里的 WASD）；切出游戏或 60 秒无输入自动关闸；
7. 游戏候选窗与桌面候选窗共用同一套主题：配色（ColorData）、字体字号（FontFace / FontPoint）、背景样式（BgStyle：纯色 / 毛玻璃 / 流光 / 星点 / 渐变）、每页候选数（PageSize）、圆角与胶囊高亮都跟随设置实时变化；候选窗默认单行，`=`/`-` 可展开为与桌面一致的 5 行网格列表（译文候选显示 `N.译:xxx`），不再显示拼音行/提示行。

**进程识别**：能读取模块快照的进程，只要加载了 `dada_tsf.dll` 就交给 TSF；加载不到（Unity / Godot 不初始化 TSF、画面走 RawInput、或 EAC 等反作弊保护进程挡住模块枚举）一律判定为需要游戏通道。因此**不需要**为每款游戏维护进程名单，`data/game_procs.txt` 仅用于强制指定个别窗口化游戏。

**已知边界**：

- 独占全屏模式下第三方置顶候选窗可能被游戏画面盖住（文字仍会照常上屏），建议用无边框全屏/窗口化；
- 反作弊若拦截系统级 `SendInput` 注入，会自动改走 `WM_CHAR`，仍不行时日志会记录 `SendInput(unicode) blocked`；
- 堡垒之夜（EAC）不会把未签名的第三方 TSF DLL 加载进游戏进程（`dada_tsf.log` 中没有该游戏 PID），这是 EAC 侧的加载拦截，由游戏通道兜底。

## 📱 Android 端

- **架构**：自研 Rust 解码核（JNI）+ dadaime-sdk 框架
- **输入方案**：全拼 / 双拼（含首道、九键双拼）/ 九键（T9）/ 14 键双拼 / 笔画 / 英文 / 乱序；支持 8 套辅助码、邻键纠错与多音字权重；设置项统一收敛到自包含 Web 设置壳，输入方案使用紧凑双列卡片
- **敏感输入保护**：密码/PIN 框自动切英文，不显示剪贴板建议
- **特色**：九键整词自学习、逐字组词、左侧拼音选音、常用语触发、Emoji 快捷、跨设备传送（同 Wi-Fi 互传文本/图片/文件）

---

## 🐧 Linux 端

- **架构**：面向 KDE Plasma Wayland + IBus 的原生组件 —— `dada-ibus`（IBus 引擎，Rust）、`dada-panel`（自绘候选窗）、`dada-keyviz`（按键可视化）
- **发行包**：Fedora 45 x86_64 RPM（`ime-linux/packaging/dadashurufa.spec` + `build_rpm.sh`）；`%post` 自动把哒哒登记进 KWin 虚拟键盘与 IBus 切换列表
- **输入方案**：全拼 / 双拼 / 五笔 86，`Shift` 循环切换；英文直输支持 CapsLock 强制大写，`Ctrl+Space` 任意模式循环切换
- **词库**：核心词库 + 生僻字库 + 网络热词（`net`）+ 五笔 86（`wubi86`）+ 自学习个人词库（`~/user_dict.txt`，与 Windows / Android 同格式）
- **候选与外观**：单行候选窗、空格 / 数字选词、`-` / `=` / 方向键翻页；右键候选可「固定到首位 / 删除」；误选降权；标点智能（配对 / 包裹 / 半角）
- **按键显示**：`dada-keyviz` 实时悬浮显示按键，长按只算一次按下，不会反复闪烁

### 构建（Fedora）

```bash
# 需要 rustup / cargo、rpm-build、binutils 与桌面 IBus 运行库
cd ime-linux
bash packaging/build_rpm.sh
# 产物：~/rpmbuild/RPMS/x86_64/dadashurufa-<version>-1.fc45.x86_64.rpm
```

> 公共仓库已内置构建所需资源（`models/hw_ascii.bin` 与 `third_party/vault-core`），clone 后即可独立构建，不依赖仓库外的私有目录。

## 🧱 项目结构

```
dadashurufa/
├── src/                  # ime-core：双端共用 Rust 解码核（候选/常用语/剪贴板/统计服务）
├── ime-win/              # Windows DLL 导出（JNI/FFI 双端共用入口）
├── ime-android/          # Android JNI 解码器
├── ime-linux/            # Linux 端：IBus 引擎 / 候选面板 / 按键显示 + RPM 打包
├── keyviz-rust/          # 跨端按键可视化（Windows 全局钩子 / Linux 键帽悬浮窗）
├── third_party/vault-core/ # DAA 加密库内置副本（MIT，Windows 密码保险箱联动）
├── ime-settings/         # Windows 设置程序（Rust + tao/wry WebView2 + 内嵌前端）
│   └── frontend/         # 设置程序前端（React + Vite）
├── dada-tsf/             # 自研 Windows TSF 壳（发行组件）
├── dadaime/             # Android 应用（app + dadaime-sdk）
│   └── dadaime-sdk/         # Android 输入法 SDK
└── tools/dictgen/        # 词库生成（MIT 数据源，发行词库来源）
```

---

## 🔧 构建

### Windows

```bat
REM 1) 构建 Rust 解码核（ime_core.dll / ime-core.exe）
cargo build --release -p ime-core

REM 2) 构建 TSF 输入法（WeaselServer.exe / weaselx64.dll）
build_weasel_x64.bat

REM 3) 构建设置程序（前端 + Rust）
cd ime-settings\frontend && npm run build
cd .. && cargo build --release
```

### Android

```bat
cd dadaime
REM 交叉编译 Rust 解码核到 Android（JNI）
REM 然后 Gradle 构建 APK
gradlew assembleRelease
```

### Linux

```bash
cd ime-linux
bash packaging/build_rpm.sh   # 在 Fedora 目标机上执行，产物在 ~/rpmbuild/RPMS/x86_64/
```

---

## 📄 协议与致谢

- **主许可证**：仓库根目录 [`LICENSE`](LICENSE)（**GNU AGPL-3.0**；允许商用，但衍生作品与**网络服务**须同样以 AGPL-3.0 开源，见许可证第 13 条）。
- **发行组件**（`dada-tsf` / `dada_engine` / `ime_core` 解码核 / 自建词库）适用上述许可证。
- 词库生成数据源：THUOCL（MIT）、jieba（MIT）、pinyin-data / phrase-pinyin-data（MIT）等，详见 `docs/THIRD_PARTY.md`。`third_party/vault-core` 为作者自有 DAA 项目的 MIT 源码副本。
- 仓库内 `weasel/`、`rime-ice/`、`_keyviz_ref*/` 等为**开发对照用 GPL 资料，不得随产品分发**；打包请用 `scripts/package_exclude_gpl.ps1`。
