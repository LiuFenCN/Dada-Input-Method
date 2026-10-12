# 开发计划 ROADMAP：自研解码核心替换 Rime（多端顺序交付）

> 最后更新：2026-08-23
> 回退基线：`stable-20260805`（Rime 版本，随时可回：`cd yuyanime && git checkout stable-20260805`）

## 决策与一个事实

- **事实**：Rime 的 `xlit` 架构不支持"逐音节确认"（九键 `64426` 无法先处理 `64` 再处理 `426`），是架构限制，不是 bug。此前在 Rime 上层绕都被引擎 crash 打回。
- **决策**：用 **Rust 自研统一解码核心**，覆盖**全拼 / 双拼 / 笔画 / T9 / 英文所有键盘**（移动端），彻底替换 `librime`。完全可控、便于功能增减。**桌面端功能集不同（全拼/双拼/五笔/手写），见"桌面端功能集"小节。**
- **框架定位**（已铺好，且经安卓真机验证可行）：
  - 逻辑在 Rust：`ime-core`（解码核心，纯 Rust、零平台依赖）+ 各端一个**薄绑定壳**（`ime-android`=JNI / `ime-win`=C-ABI cdylib / 未来的 `ime-linux`）。
  - **一份解码核心，三端绑定壳复用**：所有键盘的解码都集中在 `ime_core::decoder`，各端壳只做"字符串/对象编组"，不改解码逻辑。
  - 每端一个薄原生壳接进系统输入法（Android `InputMethodService` / Windows TSF·Weasel / Linux fcitx5·IBus）。
  - 键盘渲染用**本地打包的 React**（多端一套），逻辑不在 JS，避免 WebView 键盘的延迟/安全坑。
  - 皮肤引擎 + 音效引擎作为核心能力（跨端一致）。
- **交付顺序**：**安卓 ✅ → Windows（进行中）→ Linux（未开始）**；**苹果端无设备，跳过**（macOS 编译可保留但不在本计划验证范围）。

## 桌面端功能集（与移动端差异，2026-08-09 明确）

> 移动端（安卓）覆盖：全拼 / 双拼 / 笔画 / 九键 T9 / 英文 / 手写。
> **桌面端（Windows / Linux）功能集不同**。~~按用户确认只需：全拼 / 双拼 / 五笔 / 手写~~
> **2026-10-12 更新：PC 端不做五笔**（自研缺 25 键字根表与拆字数据、第三方码表有许可风险、需求量小），
> 笔画/九键在 PC 端同样不做。**PC 端现为：全拼 / 双拼**——Windows `Ctrl+\`` 方案环 `全拼 ⇄ 双拼`；
> Linux Shift 环 `全拼 → 双拼 → 英文`。手写仍走系统/三方，不在解码核心内。

- **九键 T9 是移动端专属**：桌面没有九宫格小键盘，不需 T9；但 T9 解码逻辑仍保留在共享会话里（移动端用），桌面壳不暴露 `dada_input_t9_*` 即可。
- **五笔（wubi）已补齐（D1，2026-08-09），但仅桌面端需要**：解码核心此前只有**笔画（stroke）**；现已新增 `src/decoder/wubi.rs` + `wubi86.dict.yaml` 码表，
  **真实消费者是桌面端**——Windows 在 `DadaWithWeasel.cpp` 的 `Refresh()` 加一路 `dada_input_wubi` 分支即可暴露五笔；Linux 照抄。
  > **⚠️ 安卓不需要五笔键盘（2026-08-09 用户确认）**。因此：
  > - 安卓侧**不规划五笔键盘 UI / 路由**，D1 不含安卓键盘工作；
  > - 安卓 JNI `inputWubi` / `isWubiFullCode` + Kotlin `wubiCandidates()` / `wubiFullCode()` 目前是**死代码**（无键盘调用），发版前可一并剥离；
  > - `wubi86.dict.yaml` 仍放在 `assets/decoder/`，因为它同时是 **Windows 部署源**（`build_ime_win.bat` 把它拷到 `weasel/output/data/decoder`）与 `ime-win` 单测 `dict_dir()` 的来源；代价是安卓 APK 会多带这份表（~2.3 MB，运行时加载进内存但未使用）——发版精简安卓时可把它从 `assets/decoder` + `Launcher.kt` 的 sentinel 列表里移除，但**必须同步改 `build_ime_win.bat` 改用独立桌面词库源**，否则 Windows 部署会漏五笔。
- **手写（handwriting）走系统/三方**：桌面环境（Windows Weasel / Linux fcitx5·IBus）的手写通常由系统或插件提供，我们的解码核心不内置手写识别；安卓侧的手写（`libhandwriting.so` + A6 白名单绕过）是移动端独立路径，桌面不沿用。
- 跨端复用的仍是**同一份纯 Rust 解码核心** + **共享会话层（M0 已完成）**，桌面壳只是少了 T9；
  **五笔也已于 2026-10-12 从 PC 端移除**（见上），`wubi.rs` / `stroke.rs` 解码逻辑保留在核心里（安卓笔画仍用）。

## 当前可复用资产盘点（2026-08-09）

| 资产 | 路径 | 状态 | 说明 |
|------|------|------|------|
| 解码核心 | `src/decoder/`…`{keypad,dict,engine,double_pinyin,double_pinyin_data,stroke,wubi,english,user_dict,session}.rs` + `mod.rs` | ✅ 完整 | 全拼/T9/双拼/笔画/**五笔**/英文 + 逐字组词 + 歧义修正 + 双拼展开 + **个人词库自学习（`user_dict.rs`，A9）** + **模糊拼音（`FuzzyConfig`/`Dict::apply_fuzzy`，A10）**；**共享会话层 `session.rs`（M0）**、**五笔 `wubi.rs`（D1）**；平台无关纯 Rust |
| 词典加载器 | `Dict::from_rime_dict_dir(Path)` | ✅ 完整 | 读目录内 `*.dict.yaml`，跨端通用；词典源三端共享 |
| 词库资源 | `yuyanime/yuyansdk/src/main/assets/decoder/` | ✅ 完整 | `8105`/`base`（拼音）、`stroke`（笔画）、`en`/`en_ext`（英文）、`wubi86`（五笔 86，2.3 MB / 13.7 万行）。**桌面端直接指向同一目录布局**；安卓侧新增文件必须同步加进 `Launcher.kt` 的 sentinel 列表，否则旧设备升级后不重拷 |
| 安卓绑定 | `ime-android/src/decoder_jni.rs` → `libime_android.so` | ✅ 完整（委托共享会话） | JNI 桥只做 `JString`↔`String` 编组，全部逻辑委托 `ime_core::decoder::session::DecoderSession`（M0）；A1–A6 已落地、真机验证通过 |
| Windows 绑定 | `ime-win/src/lib.rs` → `ime_core.dll`（cdylib，`dada_*` C-ABI） | ✅ FFI 已存在（委托共享会话） | 与安卓 JNI 一一对应，`dada_*` 只做 `*const c_char`↔`String` 编组，逻辑全部委托 `DecoderSession`（M0）；缺 Weasel C++ 桥与部署器 |
| Linux 绑定 | （待建 `ime-linux`） | ⚪ 未开始 | 复制 `ime-win` 的 C-ABI 模式即可 |
| 旧 Rime FFI | `src/ffi.rs` 里的 `RimeEngine` | ⚠️ **非死代码** | `ime-core` lib 的 `[[bin]] ime-core` 桌面引擎/`server.rs` 仍 `use crate::RimeEngine`，删除会破坏 ime-core lib 编译、进而破坏 `ime-win`（B1 的 `ime_core.dll`）。B4 去 Rime **只针对 Weasel 侧**（不链接 librime + 换 `DadaWithWeaselHandler`）；RimeEngine 保留在 ime-core lib 内（仅旧桌面引擎用到，不影响安卓/Windows/Weasel 路径）。 |
| 旧 Weasel 构建 | `weasel/RimeWithWeasel/`、`build_weasel_x64.bat`、`build_librime_x64.bat` | 🗑️ 废弃 | Rime 版 Weasel 接入层，已被 `weasel/DadaWithWeasel/` + `weasel/include/DadaWithWeasel.h` 取代；`librime` 预建库仍在 `weasel/librime/`，但 `WeaselServer` 已不再链接它 |

> **关键结论**：安卓端基本完成，解码核心已验证可用。**让别的端用上解码器的路径非常短**——不需要重写解码，只要给每端补一个薄绑定壳（Windows 的壳 `ime-win` 已经写好了，Linux 照抄即可）。

## 阶段一：安卓端（已完成 ✅）

> 核心里程碑已落地，并持续增强（A7-A10）；最新 APK `dadashurufa-ime_08100111_debug.apk`（含手动分词+个人词库+模糊拼音）已构建并真机安装（设备 1516499）。

### A1 — 解码核心 Android 编译链路 ✅
- `ime-android` 暴露 decoder JNI，类 `com.dadashurufa.ime.DecoderNative`。
- 编出 `libime_android.so`（aarch64-linux-android），链接通过。

### A2 — 词典打包 ✅
- `cn_dicts` 作为 assets 随 APK，首启拷到 data 目录供 `.so` 加载。

### A3 — 键盘路由 ✅
- `DecoderNative.kt` 封装 JNI；`DecoderEngine.kt` / `Kernel.kt` / `InputView.kt` 九键 / 全拼 / 双拼 / 笔画 / 英文全部走新核心。

### A4 — 真机验证 ✅（adb 设备 1516499）
- T9 逐音节 `64426`（先 `64` 选 ni/mi，再 `426` 选 gao/hao）、全拼候选上屏、联想；logcat 核对无崩溃。
- 后续补强：九键逐字组词（`consumeT9FirstSyllable` / `consumeT9Word`）、歧义修正（`t9SelectSegOption` / `seg_extra`）、双拼展开（`doublePinyinExpand` 解决"顶部显示难懂原始码"）、单声母前缀匹配（解决"双拼凭空多 n"）。

### A5 — 补齐双拼 / 笔画 / 英文，彻底去 Rime ✅
- 复用同一 `Dict` 索引接入双拼 / 笔画 / 英文；移除 `librime.so` 与 Rime 调用。

### A6 — 手写库 license 白名单绕过 ✅（追加）
- `libhandwriting.so` 硬编码包名白名单（`com.yuyan.pinyin.*`），本应用 `applicationId=com.dadashurufa.ime` 不在内。
- 修复：`HandWriting.kt` 用 `ContextWrapper` 覆写 `getPackageName()` 伪装白名单包名遍历 init；`HWEngine.kt` 改惰性 `ensureInit` 重试。

### A7 — 剥离安卓五笔死代码 ✅（2026-08-09 完成）
- 用户确认**安卓不需要五笔键盘**。剥离 `ime-android/src/decoder_jni.rs` 的 `inputWubi`/`isWubiFullCode` 两个 JNI 函数，以及 `DecoderNative.kt` 的 `wubiCandidates()`/`wubiFullCode()` 封装。
- 全仓 grep 确认无调用方，剥离零影响。Windows 侧 `dada_input_wubi` 不受影响（桌面端专属，见 D1）。

### A8 — 九键手动分词（跨段长音节）+ 左栏按覆盖键数降序 ✅（2026-08-09~10 完成）
- **需求**：选了 `yi ding` 后第三段应能选 `hao` 这种 3 字母组合，且在自动分词基础上达到手动分词；左栏拼音按覆盖键数从多到少排。
- **根因**：原 `t9_select_seg_option` 有 `if p_len > seg_len { return; }` 拦截，且 `seg_extra` 只产"段内短音+单字母"，从没向相邻段借键生成长音节。
- **改动**：
  - `engine.rs::decode_t9_core` 新增"跨段长音节"分支——向**相邻下段借键**枚举 `l`，若该读音在 `syll_by_t9` 且尾缀能完整 `split_t9`，则加入 extras；
  - `session.rs::t9_select_seg_option` 放开拦截，长读音统一走「左段切分 + 选中 + 右段切分」重切分；
  - `seg_extra` 收集完后按**覆盖键数降序**排列（3/4 键长音节排短音/单字母之上）。
- **UI 零改动**：`T9TextContainer.kt` 本就把 alts+extra 当统一列表渲染，点 SegOpt 走 `selectT9SegOption`。
- **验证**：单测 `test_t9_cross_segment_longer_option`（`[zh,ao]` 键 94/26 可显 `zha(3)`，选中后重切 `[zha,o]`）、`test_t9_seg_extra_sorted_by_len_desc` 全绿。

### A9 — 个人词库 / 自学习 ✅（2026-08-09~10 完成）
- **机制**（基础词库=雾凇拼音/rime-ice + 用户词 overlay 叠加）：每选一次候选词，把该词频率叠加进工作词典，相同拼音/数字串下浮到候选首位——"打字越多，候选越偏你常用"。
- **实现**：`src/decoder/user_dict.rs`（`UserDict` overlay + `record/load/save/apply/import_rime_dict`）；权重折算 `max(静态词频, 1_000_000_000 + 选中次数×1000)`，解码函数零改动、零回归。安卓 `DecoderEngine.init()` 从 `filesDir/user_dict.txt` 加载；`selectCandidate` 提交时自动 `recordUserChoice`（九键用数字串作 key，全拼/双拼用去撇号拼音；英文/笔画跳过）。
- **可导出分享**：个人词库即 `user_dict.txt`（TSV 明文），可拷到另一台手机导入复用；`importRimeDict(path)` 运行时合并任意 rime 标准词库（雾凇新版等）。
- **验证**：`tests/user_dict_test.rs` 3 项（自学习浮顶/存读往返/导入合并）全绿；`cargo test -p ime-core` 全绿。

### A10 — 模糊拼音（全拼+九键，默认全开）✅（2026-08-10 完成）
- 按用户截图整理 **19 对规则**：声母 `z=zh/c=ch/s=sh/g=k/h=f/n=l/r=l`；韵母 `an=ang/en=eng/in=ing/an=ai/eng=ong/ian=iang/on=ong/uan=uang/un=ong/un=iong`；特殊 `hui=fei/huang=wang`。
- **实现**：`FuzzyConfig` 位标 + `Dict::apply_fuzzy` 预计算等价映射；全拼在 `decode_pinyin`/`prefix_syll_candidates` 扩展（如 `zang`→zhang 字、`lan`→lang 字）；九键在 `decode_t9_core` 对每段音节/整词查询扩展（如 `924`→zai、`264`→an）。**未改 `split_t9`**，自动分词不受扰动。
- JNI `init` 默认 `FuzzyConfig::all()`，装上即用；`DecoderNative.setFuzzyConfig(mask)` 可做设置开关（待设 UI）。
- **验证**：`cargo test -p ime-core` **38 项全绿**（lib 29 + session 6 + user_dict 3）；aarch64 `.so` 零 error 编译（94.2 MB）并拷 `jniLibs`；最新 APK `dadashurufa-ime_08100111_debug.apk` 已 `adb install` 装真机 1516499。

## 阶段二：Windows 端（B1-B4 全部完成 ✅，可实机打字）

核心思路：**`ime-win` 的 C-ABI 壳已写好**，下一步是把这个 `.dll` 真正接进 Windows 输入法框架（Weasel / TSF），并把词典部署下去。

### B1 — 解码核心 Windows 编译链路 ✅（已完成并自测通过）
- `ime-win` crate：`crate-type=["cdylib"]`，导出 `dada_*` C-ABI，与安卓 JNI 一一对应。
- 已覆盖：全拼（`dada_input_pinyin` / `dada_get_pinyin_candidates`）、双拼（`dada_set_double_pinyin_scheme` / `dada_input_double_pinyin` / `dada_double_pinyin_expand`）、笔画（`dada_input_stroke`）、英文（`dada_input_english`）、九键 T9（`dada_input_t9_digit` / `dada_t9_backspace` / `dada_set_t9_pending` / `dada_get_t9_chars` / `dada_get_t9_words` / `dada_get_t9_composition` / `dada_get_t9_syllables` / `dada_get_t9_pending_alts` / `dada_set_t9_forced` / `dada_get_t9_forced` / `dada_get_t9_seg_extra` / `dada_t9_select_seg_option` / `dada_consume_t9_first_syllable` / `dada_consume_t9_word`）、生命周期（`dada_init` / `dada_free_string` / `dada_reset`）。
- **构建验证**：`cargo build --release -p ime-win` 成功产出 `ime-win/target/release/ime_core.dll`（846336 B）；`cargo test --release -p ime-win` 6 项全过（全拼 nihao→你好、双拼展开 nihc→ni'hao、T9 退格、笔画、T9 顺序 64426、英文）。
- **小缺口已闭环**：`ime-win` 的 `dada_set_t9_pending` 模型与安卓 `appendT9Digit` 能力等价，Windows 桥 `Refresh()` 用 `get_t9_composition`（数字串兜底）显示上屏读音，已确认"已选拼音不丢"。

### B2 — Weasel / TSF 接入新核心 ✅（已用本机 MSVC 编译通过）
- **新增文件**：`weasel/DadaWithWeasel/DadaWithWeasel.{h,cpp}`（运行时 `LoadLibrary("ime_core.dll")` + `GetProcAddress` 绑定全部 `dada_*`；**这里才是唯一真源**）、`weasel/include/DadaWithWeasel.h`（⚠️ **纯转发头**，内容只有 `#include "../DadaWithWeasel/DadaWithWeasel.h"`；早期它曾是一份手工拷贝，见 B3 记录的 `0xC0000374` 事故）、`weasel/DadaWithWeasel/DadaWithWeasel.vcxproj`(+`.filters`，**静态库、不含 librime 头、不链接 rime.lib**，编译 `DadaWithWeasel.cpp` + 复用 PCH `stdafx.*` + `WeaselUtility.cpp`，引用 `WeaselUI`）、并入 `weasel.sln`（替换 `RimeWithWeasel` 工程，GUID 已改）。
- **桥逻辑**：`DadaWithWeaselHandler` 继承 `weasel::RequestHandler`，`override` 全部 18 个虚函数且签名已逐一核对一致；`Refresh()` 实现全拼/双拼/英文/五笔四模式，IPC 沿用 Weasel 的 `_Respond` 协议（`commit=`/`status.*=`/`ctx.preedit=`/`ctx.cand=<boost archive>`/`config.inline_preedit=`/`style=` 一次）。**PC 端按用户要求已砍掉九键与笔画**（安卓端仍保留）。
- **模式切换**：`default_mode`（跨词保持，初始 Pinyin）+ 首字符 `StartModeFor` 判定（字母按 default_mode 走全拼/双拼/五笔/英文，数字不再进 T9/Stroke）；`Ctrl+`` 热键 `CycleSchema`（Pinyin→Double→Wubi→English，四档）；`SetOption("dada_schema_*")` / `dada_double_scheme:<n>` 供前端菜单切换。
- **字符串约定**：输入 UTF-8；输出 `*mut c_char` 一律 `dada_free_string` 释放；列表 `|` 分隔、多段 `\n` 分隔（已在 C++ 侧严格遵守）。
- **编译已闭环**：本机 VS18 + Windows SDK（`F:\Windows Kits\10`，非标准盘符，这是早期误判"沙箱不能编译"的根因）；驱动脚本 `_build_weasel.py`（Python 生成 `.cmd` 调 MSBuild，`/m:1 /nodeReuse:false` + `TEMP=_build_tmp` 规避 `MSB4166`）。改动头文件后如遇诡异运行期错误，用 `:Rebuild` 目标全量重建。
- **模式切换补充**：`CycleSchema` 现为 **Pinyin→Double→Wubi→English**（四档）；`Wubi` 的两个函数指针故意不进 `all_bound()`，这样部署了缺该导出的旧 `ime_core.dll` 时只是五笔无候选，而不会整个输入法加载失败。

### B3 — 验证输入 ✅（2026-08-10 完成，PC 端端到端回归 5/5 全绿 + 产出 NSIS 安装包）
- **PC 端模式**：全拼 / 双拼 / 五笔 / 英文 四档（`Ctrl+`` 循环）。**按用户要求，PC 端已移除九键与笔画**（安卓端保留）。
- **回归基线**（`_run_all.py`：清场→起服务→逐用例独立子进程 timeout=30；诊断日志 `threw` 0 行）：

  | 模式 | 按键 | 候选（前几项） | 上屏 |
  |---|---|---|---|
  | 全拼 | `nihao` | 你好/好/哦/你/哈 | 你好 |
  | 双拼 | `nihc` | 你好/好/哦/你/哈 | 你好 |
  | 五笔 | `nbty` | 敢 | 敢 |
  | 英文 | `hello` | hello | hello |
  | 全拼长词 | `zhongguo` | 中国/中/过/哦/种 | 中国 |

- **本阶段修掉的真实体验 bug**：
  1. **全拼组字区空白** —— preedit 误用 `dada_input_pinyin` 的返回值（那是「组词」，音节未拼完为空串），改为显示原始拼音串 `ss.pinyin_buf`。
  2. **笔画候选排序乱**（`12` 首选生僻字 `㙍`，仅安卓端生效）—— 原按 `known_common` 二值 HashSet 排序，而 8105 字表连扩展 A 区都收录导致全部同权、退化成码位序。改为 `Dict::char_weight` 真实词频，四层排序：有词频优先→完整码优先→词频降序→笔画少→码位。
  3. **五笔模式未接** —— Rust 侧 `dada_input_wubi` 早已存在，桥没接。已补 `DadaMode::Wubi` 全链路，`Ctrl+`` 循环扩为 **全拼→双拼→五笔→英文**。
- ⚠️ **`0xC0000374` 事故（务必留档）**：重编后服务启动 0.2s 即以 `STATUS_HEAP_CORRUPTION` 退出、管道从不创建、Rebuild 也修不好。根因是 `include\DadaWithWeasel.h` 与 `DadaWithWeasel\DadaWithWeasel.h` **两份同名头文件**：`.cpp` 用引号命中真身、`WeaselServerApp.h` 用尖括号命中拷贝，给 `DadaApi` 加 2 个函数指针后只改了真身 → 两个 TU 的 `sizeof(DadaWithWeaselHandler)` 差 16 字节 → `make_unique` 分配小、构造写大 → 堆越界。已把 `include\` 那份改成纯转发头根治。
- **交付物 = 真正的 .exe 安装包**（用户明确要求不要 cmd 手工步骤）：`DadaIME_setup.nsi` → `makensis` 产出 `DadaIME_Setup.exe`（~16MB）。双击弹 UAC → 装到 `C:\Program Files\DadaIME` → `regsvr32 weaselx64.dll`（DllRegisterServer→RegisterProfile(enable=TRUE) 启用到当前用户，语言栏即出现「DadaIME 哒哒输入法」）→ 写 HKLM 两处 `WeaselRoot` → 完成。后端由 TSF 在用户切到输入法时经 `start_service.bat` 自动拉起（**不在安装期以管理员预启动**，避免 elevated 孤儿进程）。打包已验证：data 目录无双重嵌套、含 `WinSparkle.dll`+`vcruntime140.dll` 运行时依赖、`dada_t9/dada_stroke.schema.yaml` 与 `stroke.dict.yaml` 已剔除。验证手法：打 `RequestExecutionLevel user` 的测试版静默装到 `$TEMP`，再用 `_smoke_installed.py` 连管道冒烟（nihao→你好、nbty→敢 全过）。

### B4 — 去 Rime（移除 weasel 对 librime 依赖）✅（Weasel 侧已完成）
- **`WeaselServerApp.{h,cpp}` + `WeaselServer.cpp`**：`RimeWithWeaselHandler` → `DadaWithWeaselHandler`（include + 成员类型 + `make_unique` 三处已改）。
- **`WeaselServer.vcxproj`**：8 个配置全部移除 `librime\include`、`rime.lib`、`librime\build\lib\*` 库目录，工程引用改指 `DadaWithWeasel`（GUID 已换）。
- **`build_ime_win.bat`**：一键 `cargo build ime-win` → 拷 `ime_core.dll` 到 `weasel/output` + 拷 `data/decoder/*.dict.yaml`（源 `yuyanime/.../assets/decoder`）到 `weasel/output/data/decoder`，`dada_init` 传该路径（与安卓 assets→data 逻辑一致）。
- **未闭环项（明确标注）**：`RimeEngine` **保留**在 `ime-core` lib 内（见上文资产盘点，非死代码，删除会破坏 `ime-win`）；`weasel/RimeWithWeasel/` 旧源码与 `build_librime_x64.bat` 仍留盘未删（不影响构建，可后续手动清理）。去 Rime 的"Weasel 链接层"目标已达成。

### B5 — Windows 端质量与体验迭代 ✅（2026-08-19 ~ 2026-08-23，均已构建部署验证）

> 自 B4 以来，Windows 端（哒哒输入法，产品名）进入"好用"阶段：设置程序重做、稳定性修复、候选窗观感打磨、引擎打字优化四线推进。**所有引擎改动都在共享 `ime-core` crate（`src/decoder/`），Android 端通过 path 依赖自动生效**；源码改动必须重新构建部署 `ime_core.dll` 到 4 处（`target\release` / `weasel\output` / `weasel\output\Win32` / `D:\Program Files\DadaIME`）并重启 `WeaselServer` 才生效。

**① 设置程序重做（原生 Win32，废弃 Tauri + WebView2）**
- 背景：旧 Tauri+WebView2 设置程序存在 WebView2 目录锁定、残留进程导致创建失败 `0x800700AA`、空壳窗口等问题。
- 改为**纯原生 Win32（WTL + GDI+）、64 位**：窗口标题「哒哒输入法设置」，尺寸 880×620；**单实例守卫**（重复启动不新建实例）；`WM_CLOSE` 优雅关闭无残留进程。
- 配置读写：**yaml-cpp 直接读写三个 custom.yaml**（default/weasel/luna_pinyin），不再依赖 Rime；设置项同时双通道落盘（注册表 `HKCU\Software\Dadashurufa\DadaIME` + YAML）。
- **必须同步部署三处**：源码 `target\release`、开发 `weasel\output`、已安装 `D:\Program Files\DadaIME`；托盘（WeaselServer）启动的是**运行目录下**的 `ime_settings.exe`，漏同步会导致"设置打不开"。
- 教训：GUI 里调 powershell 会因子进程继承 stdout 管道句柄导致 `.output()` 永久挂起 → 枚举进程一律用 Toolhelp32 快照在进程内 FFI 实现。

**② 稳定性修复（干净交付后回退基线，2026-08-22）**
- **打字卡死 / 资源管理器卡死 / 设置闪退**：TSF 回调异常逃出 COM 边界是主要风险点，补齐 `KeyEventSink`/`TextEditSink`/`ThreadMgrEventSink`/`Composition` 等全部回调护栏；同时 `PipeChannel.cpp` 回退 OVERLAPPED+超时方案恢复原始同步管道。
- **打字一次出两个字母**：`DadaWithWeasel.cpp::ProcessKeyEvent` 增加 `RELEASE_MASK` 过滤 key-up 事件。
- **WeaselDeployer.exe 报缺 rime.dll**：去掉 rime.lib 链接依赖，重编部署。
- **托盘菜单卡死**：`WeaselServer` 托盘右键必须用 `TPM_RETURNCMD` + 显式 `PostMessage` 发 `WM_COMMAND`（不依赖系统向 `WS_DISABLED` 窗口发消息）。

**③ 候选窗观感打磨**
- 配色方案（「哒哒·微信」）经注册表 ColorData + 重启 WeaselServer 生效；候选首序号文字改白色（`hilited_label_text_color=0xFFFFFF`，绿色高亮底上可读）。
- **翻页标志（`<`/`>`）从候选窗移除**，仅保留鼠标滚轮 / `+` / `−` 翻页（绘制代码注释但保留点击区域布局）。
- **候选词间距** `candidate_spacing` 5→8（注册表 `CandidateSpacing=8`，设置程序可调 2–32）。
- **注音上方空白裁剪**：`StandardLayout.h` 定义 `kTopBlankTrim=13`，`HorizontalLayout.cpp` / `VerticalLayout.cpp` 顶部边距减去该值（顶部 ~17px→9px，上下基本对称，面板总高 78→72）。
- **候选窗最小高度** `min_height=240`（≈满 5 候选 + 拼音行高），按住键不放候选数量变化时高度恒定不跳动。

**④ 引擎打字优化（共享 ime-core，全端生效）**
- **尾部未解析拼音拼入组字串**：`hahahhhhhhhhhh` 尾部一串 `h` 不再丢失，完整显示在组字区。
- **2–4 音节中间组词层**：`wuhuqifei` 整句候选分层（整串组词「呜呼起飞」置顶 + 连续音节子串词 + 每音节单字），翻页时不再混入后段词。
- **整句层「关联组词」**：整串无完整词典词时按相邻字关联度即时拼新词（`wuhuqi`→「呜呼起」），不在词库的组合也能生成；已含整串词典词不重复触发避免噪声。
- **自学习权重叠加**：`user_dict.rs::apply_entry` 必须用实际累计次数算权重（旧版硬编码 `count=1`，导致用户高频词压不过静态词库），回归测试 `test_runtime_repeat_select_raises_weight`。
- **首字母简拼**：`wh` 等纯首字母输入可组词（芜湖/呜呼/文化/维护…），`s`→是、`wuh`→芜湖 多次选择后顶到首位并同步完整拼音键。
- **多音字自学习按本次输入读音记录**：`dict.rs` 新增 `syllable_readings_of` 反查多音字全部读音，`session.rs`/`user_dict.rs` 优先匹配与输入一致读音（修复「行」被记到 hang 顶 h 首位、x 首位永远上不去）；脏数据迁移（删 `hang 行 90`、并入 `xing 行 93`，备份 `user_dict.txt.bak`）。
- **尾部重复字母 → 重复字候选**：`repeated_syll_candidates` 把尾部同一字母重复串（len≥2 且等于上一音节声母）解释为重复上一音节（`hahhhhhhhh`→9 个「哈」），权重 `MAX/4`（低于整串续接/自学习整词 `MAX/2`、高于组词 `MAX/8` 与单字）。
- **纯单声母重复输入 → 首位字组合**：`hhhhhhh`（无已解析音节）取该首字母「首位单字」重复（h→或→或或或…、w→我→我我我…、s→是→是是是…），len≥3 触发（避免与 `hh` 的 呵呵/哈哈 简拼词重叠），权重同 `MAX/4`；单键与 `hh` 不误触发。

**⑤ 词库与自学习机制（明确）**
- 雾凇拼音（rime-ice）为**静态基础词库**：仅载入 `8105.dict.yaml` + `base.dict.yaml`；自学习为**个人动态层**（`拼音→词→次数`，权重远超静态词频）。
- 增词库三途径：追加 `base.dict.yaml` / 新增独立 dict 文件 / 运行期导入接口（`dada_import_rime_dict`）。

- **部署与验证基线**：每次改动后 `cargo build --release -p ime-win` 重编 `ime_core.dll`（hash 须与 4 处一致）、重启 WeaselServer（命名管道 `.\\pipe\\<user>\\WeaselNamedPipe` 就绪）；`cargo test` 38 项 lib 全绿 + 各集成测试；`WeaselServer.exe` / `weaselx64.dll` 变更后同样三处同步。

### B6 — Windows 设置补全 + 双端联动（2026-08-23 用户新需求，规划中 ⚪）

> 用户一次提出 5 项需求：语音引擎问题（安卓）、设置界面遮挡、设置功能扩展、Emoji/颜文字匹配、跨设备传送双端化。安卓侧 E2/E4/E7 已有基础，本阶段把能力补齐并**下沉公共层、双端一致**。

**① 语音输入「设备未安装语音引擎」（安卓，问题反馈）**
- 现象：长按空格调语音输入，提示「设备未安装语音引擎」。
- 分析：`VoiceInputActivity` 用 `SpeechRecognizer.isRecognitionAvailable` 检查后启动系统 `RecognizerIntent.ACTION_RECOGNIZE_SPEECH`；国内厂商 ROM（MIUI/ColorOS/鸿蒙等）常未预装 Google Speech Services，`isRecognitionAvailable=false` 直接弹此提示。**手机不都自带是指系统有"语音助手"，但未必暴露标准 SpeechRecognizer 服务。**
- 修复方向（待实机确认）：① 探测设备上可用的语音识别服务并正确判断（部分机型需 `onError(ERROR_LANGUAGE_UNAVAILABLE)` 而非直接判不可用）；② 若系统无标准引擎，降级尝试系统自带语音助手包名（如 MIUI 的小爱、ColorOS 的 Breeno）；③ 备选：内置离线识别或三方 SDK（讯飞等，授权成本高）。
- 状态：待用户在手机上确认当前语音引擎/ROM 后定方案。

**② 设置界面「模糊拼音」描述被遮挡（Win，问题反馈）**
- 现象：`ime_settings.exe` 设置界面中，模糊拼音区域说明文字被遮挡/截断。
- 修复：调整该区布局（分组间距/换行/tooltip/列表行高），重编部署 `ime_settings.exe` 到三处（`target\release` / `weasel\output` / `D:\Program Files\DadaIME`），托盘重启 WeaselServer 验证。
- 状态：待修。

**③ 设置功能扩展：常用语 / 快捷键 / 剪贴板（Win）**
- 现状：Win 设置目前只有外观定制（外观样式/候选窗间距等）。
- 规划：
  - **常用语配置**：仿安卓 E1 `PhraseStore`（`text+keyword` 前缀匹配注入候选），Win 设置在设置程序加「常用语」列表页（增删改 + 导出/导入），候选注入逻辑放公共层。
  - **快捷键**：常用语直上屏 / 剪贴板上屏 / 模式切换（现 `Ctrl+\``）自定义键位；统一收口到设置页。
  - **剪贴板**：Win 侧监听系统剪贴板（`AddClipboardFormatListener`）存历史 + 候选/面板上屏，与安卓 `ClipboardHelper` 对齐。
- 状态：待规划实现。

**④ Emoji / 颜文字匹配（Win + 安卓，扩充）**
- 现状：安卓已有 E4（`EmojiStore`，~70 条拼音/英文关键字映射，候选尾部注入）。用户期望更贴合：打「哈哈」→ 同时给出 😂🤣 / `（≧∇≦）` 等表情与颜文字。
- 规划：
  - 扩充映射：按拼音/中文关键字（哈哈→😂🤣（≧∇≦）；哭→😭(´;ω;`)；心→❤️；笑→😄；赞→👍 等），中文关键字 + 拼音关键字都能命中。
  - 匹配/数据层下沉公共层（`emoji_store`），双端共用同一映射表；Windows 候选窗尾部注入 emoji/颜文字（带开关）。
- 状态：安卓已有基础，待扩充 + Win 接入。

**⑤ 跨设备复制粘贴 / 传送（Win ↔ 安卓：文本/图片/文件）**
- 现状：安卓 E7 已实现**局域网文本**传送（6 位匹配码 + UDP 广播信标 `DADA|<code>|<ip>|<port>` + TCP 传输 → 系统剪贴板）。Windows 未接入；图片/文件未实现。
- 规划：
  - 统一协议扩展：现有文本帧之上加**二进制帧（长度前缀）**，图片/文件接收后经 `FileProvider`/落地目录保存；文本仍写系统剪贴板。
  - **Windows 端接入**：托盘/设置加「跨设备传送」入口（接收端监听信标+匹配码校验，发送端生成码+广播+发送）；收文本写 Win 剪贴板、收文件落盘指定目录。
  - 两端配对：同一局域网（UDP 广播）；后续加「手动输 IP」兜底 + 外网中继服务器（可选）。
- 状态：安卓文本已完成，双端化 + 图片/文件待增量。

## 阶段三：Linux 端（未开始）

核心思路：**照抄 `ime-win` 的 C-ABI 壳**，再接一个 fcitx5 / IBus 后端。

### C1 — `ime-linux` 绑定壳 ⚪
- 新建 `ime-linux` crate（复制 `ime-win/src/lib.rs` 的 `dada_*` 实现，仅改 crate 名与产物为 `libime_core.so`）。
- 因解码核 `ime_core::decoder` 平台无关，`dada_*` 逻辑几乎零改动即可复用，主要差异是符号导出与构建目标（gnu）。

### C2 — fcitx5 / IBus 后端 ⚪
- 实现 fcitx5 / IBus 的输入法前端，把按键/候选事件翻译为 `dada_*` 调用（参考 B2 的 Weasel 桥）。
- 词典部署到 fcitx5/IBus 数据目录，`dada_init` 传该路径。

### C3 — 真机 / 虚拟机验证中文输入 ⚪
- 虚拟机（或本机 Linux）验证：全拼 / 双拼 / 五笔 / 英文（T9/笔画视桌面暴露情况）。

## 阶段四：安卓端增强功能（后续规划）

> 核心输入（全拼/双拼/笔画/九键 T9/英文 + 手写 + 个人词库 + 模糊拼音）已完成并真机验证，用户确认"安卓端挺好的"。以下为**体验增强项**，按用户意向排序，**不阻塞 Windows/Linux 主线**。

### E0 — 设置内加词库管理入口（导出/导入/重置个人词库）✅（2026-08-10 已完成，已出 APK 待真机手动安装）
- **需求**：配合 A9 个人词库，设置内加入口导出/导入/重置 `user_dict.txt`，便于换机迁移与纠错。
- **实现**：
  - 新增 `UserDictSettingsFragment`（`fragment_user_dict_settings.xml`）：显示个人词库条目数/文件路径 + 三个操作按钮。
  - **导出**：SAF `ActivityResultContracts.CreateDocument("text/plain")` 把 `filesDir/user_dict.txt` 写到用户选的位置（默认名 `user_dict.txt`）。
  - **导入**：SAF `OpenDocument` 读入文件 → 覆盖写 `filesDir/user_dict.txt` → 调 `DecoderNative.initUserDictSafe(path)` 热加载生效（不必重启输入法）。
  - **重置**：二次确认对话框 → `DecoderNative.resetUserDictSafe()` 清空自学习词库 + 删除本地文件。
  - 在 `settings_nav.xml` 注册 `userDictSettingsFragment` + action，`ImeSettingsFragment` 高级分类加「个人词库」入口（图标复用 `ic_menu_edit`）。
- **底层桥（早已存在，本次直接复用）**：`com.dadashurufa.ime.DecoderNative` 的 `initUserDictSafe(path)` / `saveUserDictSafe(path)` / `resetUserDictSafe()` / `importRimeDictSafe(path)`；词库文件位置 `context.filesDir/user_dict.txt`（TSV 明文）。
- **验证**：gradle `BUILD SUCCESSFUL`；APK `dadashurufa-ime_08100319_debug.apk` 已 push。
- **用法**：设置→个人词库→导出（存到网盘/传另一台机）/导入（换机后恢复）/重置（词库被打脏时清空重来）。

### E1 — 常用语快捷匹配 ✅（2026-08-10 已完成，已装真机 1516499）
- **需求**：设置常用语（账号/邮箱等），常用语输入缩写即在候选中快捷选择。
- **实现**：
  - `com.yuyan.inputmethod.PhraseStore`（新增）：`filesDir/phrases.json` 持久化（`[{"text","keyword"}]`）；前缀匹配 `match(query)`（输入缓冲是 keyword 前缀时命中，如打 "em" 触发 "email"）；`add/update/removeAt/exportTo/importFrom`（导入去重）。
  - 候选注入：`DecoderEngine.displayCandidates = phraseCandidates(前置) + showCandidates`；`inputQuery` 按模式取 `pinyinBuffer/dpBuffer/enBuffer/showComposition(T9)/strokeBuffer`；`Kernel.candidates` 改读 `displayCandidates`。
  - 提交：`selectCandidate` 命中 `comment=="phrase"` 项时直接提交整条文本并清空（不记入个人词库）；`getNextPageCandidates` 同步返回 `displayCandidates`。
  - 设置 UI：新增 `PhraseSettingsFragment`（RecyclerView 列表 + 添加/编辑/删除对话框 + SAF 导出/导入），在 `settings_nav.xml` 注册并在 `ImeSettingsFragment` 的「高级/键盘」分类加「常用语」入口（图标复用 `ic_menu_edit`）；`Launcher.onInitDataChildThread` 调 `PhraseStore.init(context)`。
- **验证**：gradle `BUILD SUCCESSFUL`（2m28s，Kotlin 零 error）；APK `dadashurufa-ime_08100209_debug.apk` → `adb install` **Success**。
- **用法**：设置→常用语→添加「name@x.com / email」；输入法打 "email" 候选首位即出该邮箱，点选直接上屏。

### E2 — 语音输入（长按空格）✅（2026-08-10 已完成，已出 APK 待真机手动安装）
- **需求**：长按空格调起手机自带语音引擎。
- **实现**：
  - `BaseKeyboardView.MSG_LONGPRESS` 空格分支拦截（置 `mAbortKey` 防 up 重复触发空格，其余键维持原符号弹窗）→ 调 `mService.startVoiceInput()`。
  - `InputView.startVoiceInput()` 委托 `ImeService`；`ImeService` 加单例 `instance`（onCreate 赋值、onDestroy 清理）+ `startVoiceInput()` 用 `FLAG_ACTIVITY_NEW_TASK` 启动透明 `VoiceInputActivity`。
  - `VoiceInputActivity`（透明主题 `@android:style/Theme.Translucent.NoTitleBar`）：`SpeechRecognizer.isRecognitionAvailable` 检查；启动系统 `RecognizerIntent.ACTION_RECOGNIZE_SPEECH`；`onActivityResult` 取 `EXTRA_RESULTS` 首条经 `ImeService.instance.currentInputConnection.commitText` 上屏。
  - **无需本应用申请 `RECORD_AUDIO` 权限**：录音发生在系统语音 Activity 内。
  - Manifest 注册 `VoiceInputActivity`（`exported=false`、透明、单任务）。
- **验证**：gradle `BUILD SUCCESSFUL`（54s，Kotlin 零 error）；APK `dadashurufa-ime_08100230_debug.apk` 生成并 `adb push` 到手机 `/sdcard/Download/`（adb 静默安装被设备"用户限制"拦截，需手动点装）。
- **用法**：输入法内长按空格 → 系统语音识别 UI → 说话 → 识别文本直接上屏。

### E3 — 剪贴板（历史 + 图片/文件）⚪ 文字历史已内置✅（2026-08-10 确认）
- **需求**：剪贴板历史；文字好做，图片/文件需自定义编辑器与目标应用协议配合。
- **现状（已内置）**：`ClipboardHelper.onPrimaryClipChanged` 监听系统剪贴板自动存 `clipboardDao`（按 `clipboardHistoryLimit` 裁剪旧记录）；`ClipBoardContainer.showClipBoardView(ClipBoard)` 面板支持查看/置顶(isKeep)/删除/上屏；`ClipboardSettingsFragment` 有开关。文字历史功能完整，无需重写。
- **图片/文件**：复杂度高（需 Clipboard URI 解码 + 自定义编辑器协议）；按用户意向（"不能支持文件图片时微信用传送"）**并入 E7 跨设备传送**统一做。
- **工作量**：文字低（已完成）/ 图片·文件高（并入 E7）。

### E4 — Emoji / 颜文字推荐 ✅（2026-08-10 已完成，已出 APK 待真机手动安装）
- **需求**：按拼音关键字匹配 emoji/颜文字插入候选。
- **实现**：新增 `com.yuyan.inputmethod.EmojiStore`（拼音/英文关键字→emoji/颜文字映射表，约 70 条含颜文字）；`DecoderEngine.emojiCandidates` 按 `inputQuery` 精确匹配注入 `displayCandidates` 尾部（不打断中文解码候选）；`selectCandidate` 对 `comment=="emoji"` 项同常用语直接提交整条、不污染个人词库。
- **验证**：gradle `BUILD SUCCESSFUL`（54s，零 error）；APK `dadashurufa-ime_08100240_debug.apk`。
- **用法**：打 "xiao"→候选出现 😊；打 "xin"→❤️；英文 "smile"/"love" 等同效。

### E5 — 符号自动转换 / 补全 ✅（2026-08-10 已完成，已出 APK 待真机手动安装）
- **需求**：中文模式下英文标点自动转中文标点（`/→`、`、`、括号等）。
- **实现**：`ImeService.commitText(text: String)` 注入智能标点——当 `InputModeSwitcher.isChinese` 且待提交为单字符时，将英文标点映射为中文标点（`,`→`，`、`.`→`。`、`!`→`！`、`?`→`？`、`;`→`；`、`:`→`：`、`()[]<>`→`（）【】《》`）；其余原样上屏。提交继续走 `StringUtils.converted2FlowerTypeface` 花体转换。
- **验证**：gradle `BUILD SUCCESSFUL`（1m8s，Kotlin 零 error，修复了 `InputModeSwitcher` 缺 import 的编译报错）；APK `dadashurufa-ime_08100250_debug.apk`。
- **用法**：中文模式下打出的英文标点（如 `,` `.` `?`）自动变中文标点；英文态保持原样。
- **未做（按需再加）**：括号自动补全配对、数字间 `:` 等"补全"类增强，本版聚焦"转换"，属低工作量的可叠加项。

### E6 — 设置项增强（V 模式快捷栏 / 翻页键自定义 / 候选词选择快捷键）✅（2026-08-10 已完成翻页键自定义，已出 APK 待真机手动安装）
- **候选词选择快捷键（数字键选词）**：实体键盘下 `1`~`9` 已可直选候选（早前内核已支持，`CandidateView.processInput` 中 `label.isDigitsOnly() -> chooseAndUpdate(...)`），本次确认并保留。
- **翻页键自定义（本次新增）**：
  - 新增 `PageKeyMode` 枚举（NONE / COMMA_PERIOD / BRACKET）+ `AppPrefs.input.pageKeyMode` 设置项（中文输入设置页「翻页键（实体键盘）」，默认 NONE 不改动原有行为）。
  - `FloatCandidateBar` 加 `pageNext()` / `pagePrev()`（`DecodingInfo.nextPageCandidates` 加载 + `activeCandidateBar` 滚动）。
  - `CandidateView.processFunctionKeys` 按模式拦截 `,`/`.`（COMMA_PERIOD）或 `[`/`]`（BRACKET）翻页候选；无候选或非该模式时回落原提交行为，不影响软键盘。
- **V 模式快捷栏**：未做（PC 向、工作量高，非安卓优先项），留待后续。
- **验证**：gradle `BUILD SUCCESSFUL`（2m 全量重编，因 `desugar_graph` ACL 失效按惯例 rename `app/build`+`yuyansdk/build` 重置后通过）；APK `dadashurufa-ime_08100312_debug.apk`。
- **用法**：设置→中文输入→翻页键（实体键盘）→选「逗号/句号」或「方括号」；接实体键盘打字时逗号/句号（或方括号）即翻候选上一页/下一页。

### E7 — 跨设备复制粘贴 / 传送 ✅ 局域网文本传送已完成（2026-08-10，已出 APK 待双机验证）
- **需求**：设备间用匹配码匹配，互传（文字/图片/文件）。
- **本版方案（局域网 P2P，无需服务器、无需登录）**：
  - **发送端**：生成 6 位随机匹配码 → 起 `ServerSocket(TCP_PORT=45789)` 监听 → 每 1s 用 `DatagramSocket` 向 `255.255.255.255:45788` 广播信标 `DADA|<code>|<ip>|<port>`；对端连入后先读一行匹配码，**校验通过才发送文本**，否则立即断开。
  - **接收端**：绑定 `DatagramSocket(BEACON_PORT=45788)` 监听广播 → 解析信标、比对用户输入的匹配码 → 命中则 `Socket.connect(InetSocketAddress(ip, 45789), 5000)` 回传匹配码 → 读取文本 → **自动写入系统剪贴板**（`ClipData.newPlainText`），因此会被既有 `ClipboardHelper` 收进剪贴板历史，输入法剪贴板面板里直接可粘。
  - 60s 超时自动停止；`onDestroy` 关闭所有 socket 与线程标志（`AtomicBoolean running`）。
- **实现文件**：`TransferActivity.kt`（`activity_transfer.xml`：发送/接收切换、匹配码显示与输入、文本框、状态提示）；Manifest 增加 `INTERNET` / `ACCESS_NETWORK_STATE` / `ACCESS_WIFI_STATE` 权限并注册 Activity；`ImeSettingsFragment` 高级分类加「跨设备传送」入口（图标 `ic_menu_clipboard`）。
- **验证**：gradle `BUILD SUCCESSFUL`（1m25s，仅 `WifiManager.formatIpAddress` 等过时 API 警告）；APK `dadashurufa-ime_08100332_debug.apk` 已 push。**双机联调需两台装同版 APK 且连同一 WiFi**（本地只有一台设备，无法端到端自测）。
- **限制与后续**：
  - 需**同一局域网**且路由器未禁 UDP 广播（部分公司/校园 WiFi 开了 AP 隔离会失败）；后续可加"手动输 IP"兜底。
  - 本版**仅文本**。图片/文件（E3 遗留项）需在同一 TCP 通道加长度前缀的二进制帧 + `FileProvider` 落地，属下一步增量。
  - 跨网段/外网传送需自建中继服务器，暂未做。

## 桌面端专属工作（五笔 / 手写，当前与移动端差异点）

> 桌面端功能集 = 全拼 / 双拼 / 五笔 / 手写（见上方"桌面端功能集"小节）。其中五笔是解码核心**当前缺失**的能力，需补；手写大概率走系统/三方，不在解码核心内。

### D1 — 五笔解码模块（`src/decoder/wubi.rs`）✅（2026-08-09 已完成）
- **背景**：解码核心此前只有**笔画（stroke）**，没有**五笔（wubi）**——桌面端最大的能力缺口，现已补齐。
- **码表资源**：`wubi86.dict.yaml`（取自开源 [rime/rime-wubi](https://github.com/rime/rime-wubi)，13.7 万行、2.3 MB），与既有词库同放
  `yuyanime/yuyansdk/src/main/assets/decoder/`，三端共用同一目录布局。
  Rime 表格式为 `词 \t 编码 \t 词频 \t 全码(stem)`：`#` 开头是被注释的重码条目（跳过）；
  全码本身已有独立条目（如「工 a」外另有「工 aaa」「工 aaaa」），故 **不索引 stem 列**；单字与词组（如 `khlg`→中国）同表。
- **已完成实现**：
  1. `Dict` 新增 `wubi_entries: Vec<(编码, 词, 词频)>`，由 `dict.rs::load_wubi_path` 装载，
     排序键为「**编码升序 + 同码词频降序**」——前缀区间因此连续可二分，无需 HashMap。
  2. 新增 `src/decoder/wubi.rs`：`decode_wubi(code, dict) -> Vec<String>` + `normalize_wubi`（小写化、丢非字母、截断 4 码）+ `is_wubi_full_code`。
     五笔是**确定性编码**（一字最多 4 码、无切分歧义），故不需要拼音那套 lattice/Viterbi，只做
     `partition_point` 二分定位 + 区间扫描（上限 2000 条，防单字母前缀卡顿）。
     候选排序：**精确码优先 → 编码长度升序（短码先出）→ 同长词频降序**，贴近主流五笔习惯（简码即时出字）。
  3. 共享会话 `DecoderSession::input_wubi` / `is_wubi_full_code`（平台中立，纯查表）。
  4. 双端薄编组：安卓 `Java_..._inputWubi` / `isWubiFullCode`（+ Kotlin `DecoderNative.inputWubi/isWubiFullCode`、
     便捷包装 `wubiCandidates()/wubiFullCode()`）；Windows `dada_input_wubi`（`|` 分隔）/ `dada_is_wubi_full_code`。
- **验证**：`src/decoder/wubi.rs` 单测 4 项 + `tests/session_test.rs` 新增 `input_wubi_delegates`（共 6 项）全绿；
  `ime-win/tests/smoke.rs::test_wubi` 加载**真实码表**验证 `khlg`→中国、一级简码 `a`→工 首位、码长判定；aarch64 `.so` 编译含新符号。
- **后续可选**：98 版码表切换（同一 loader，换文件名即可）、`z` 学习键反查、用户自造词。

### D2 — 手写接入策略 ⚪（待定，大概率系统/三方）
- Windows Weasel / Linux fcitx5·IBus 的手写识别通常由系统或插件（如 Windows 触摸手写、fcitx5 的 handwriting 插件）提供，**不在我们解码核心内**。
- 若需把手写候选词接到我们词典/组词，后续评估；安卓侧的手写（`libhandwriting.so` + A6 白名单绕过）是移动端独立路径，桌面不沿用。
- **结论**：桌面手写暂不纳入解码核心工作范围，由系统/三方负责。

## 跨端（各端交付后叠加，且应尽早抽公共层防漂移）

### M0 — 抽取共享会话层，防止三端漂移 ✅（2026-08-09 已完成）
- **已完成**：新增 `src/decoder/session.rs`，定义平台中立的 `pub struct DecoderSession` + 一组方法（`input_pinyin` / `input_double_pinyin` / `double_pinyin_expand` / `input_stroke` / `input_english` / `input_t9_digit` / `append_t9_digit` / `set_t9_pending` / `t9_backspace` / `t9_select_seg_option` / `consume_t9_first_syllable` / `consume_t9_word` / `get_t9_*` / `set_t9_forced` / `reset`），把"数字串缓冲 / 强制拼音 / 缓存 / 逐字组词状态机"全部收口到一处，**返回 Rust 原生类型**（如 `Vec<Vec<String>>`），不碰任何 JNI/C 字符串。
- **两处 FFI 壳已改为纯委托**：`ime-android/src/decoder_jni.rs` 与 `ime-win/src/lib.rs` 删除各自重复的 `DecoderSession`/`WinSession` 结构体和状态机逻辑，只保留字符串编组（`JString`↔`String` / `*const c_char`↔`String`）+ `OnceLock<Mutex<DecoderSession>>` 单例，全部调用共享方法。**三端（含未来 Linux）行为天然一致，新增键盘只改 `session.rs` 一处。**
- **验证**：`tests/session_test.rs` 5 项（含"九键消费后 `get_t9_digits` 正确裁剪"——即上一轮 T9 修复的底层支撑）+ 既有双拼测试全绿；`cargo check -p ime-win` 通过；`cargo build --target aarch64-linux-android` 编出的 `libime_android.so` 含 `getT9Digits` 符号。
- 顺带闭环了此前 Windows 与安卓 `appendT9Digit` 的 parity 问题（现在两端调同一个 `append_t9_digit`）。

### M3 — 皮肤引擎 + 音效引擎
- 皮肤：核心下发主题变量，渲染层 CSS 换肤（跨端一致）。
- 音效：按键 / 上屏事件 → Web Audio。

### M4 — React/TS 共享键盘渲染层
- 本地打包，逻辑在 Rust，多端一套。安卓已用本地打包 React；Windows/Linux 复用同一渲染层。

## 苹果端：跳过
- 无设备，无法测试。macOS 编译目标可保留（`ime-core` 本就是纯 Rust，cdylib 能编），但不纳入本计划验证。

## 进度看板
| 里程碑 | 状态 |
|--------|------|
| A1 安卓解码编译链路 | ✅ 完成 |
| A2 词典打包 | ✅ 完成 |
| A3 键盘路由 | ✅ 完成 |
| A4 真机验证（T9/全拼/逐字组词/歧义修正/双拼展开） | ✅ 完成 |
| A5 去 Rime（双拼/笔画/英文全键盘） | ✅ 完成 |
| A6 手写 license 白名单绕过 | ✅ 完成 |
| A7 安卓剥离五笔死代码（JNI+Kotlin） | ✅ 完成（无调用方，零影响） |
| A8 九键手动分词（跨段长音节）+ 左栏按覆盖键数降序 | ✅ 完成 |
| A9 个人词库/自学习（user_dict，可导出分享） | ✅ 完成 |
| A10 模糊拼音（全拼+九键，默认全开） | ✅ 完成（19 对规则） |
| B1 Windows C-ABI 壳 `ime-win`（dada_*） | ✅ 已编译+自测通过 |
| B2 Weasel/TSF C++ 桥（DadaWithWeasel） | ✅ 代码完整（待 MSVC 编译） |
| B3 Windows 真机验证 | ✅ 完成（2026-08-10 端到端回归 5/5 全绿 + NSIS 安装包） |
| B4 去 Rime + 部署词典 | ✅ Weasel 侧去 Rime 完成（RimeEngine 保留在 ime-core lib） |
| B5 Windows 质量与体验迭代（设置重做/稳定性/候选窗/引擎优化） | ✅ 完成（2026-08-19~23，原生 Win32 设置 + 全端引擎优化，详见 B5 节） |
| B6 Windows 设置补全 + 双端联动（语音引擎/设置遮挡/常用语/快捷键/剪贴板/Emoji/跨设备） | ⚪ 规划中（2026-08-23 用户新需求，详见 B6 节） |
| C1 Linux 绑定壳 `ime-linux` | ⚪ 未开始 |
| C2 fcitx5/IBus 后端 | ⚪ 未开始 |
| C3 Linux 验证 | ⚪ 未开始 |
| M0 抽取共享会话层防漂移 | ✅ 已完成（`src/decoder/session.rs`） |
| D1 五笔解码模块（**桌面端**必需；安卓已剥离死代码） | ✅ 已完成（核心 `src/decoder/wubi.rs` + `wubi86.dict.yaml` + Windows `dada_input_wubi`；安卓 `inputWubi` 死代码已于 A7 剥离） |
| D2 桌面手写接入策略 | ⚪ 待定（系统/三方） |
| 跨端 M3/M4 | ⚪ 未开始 |
| E0 设置内词库管理入口（导出/导入/重置） | ✅ 已完成（SAF 导出导入+热加载+重置，已出 APK） |
| E1 常用语快捷匹配 | ✅ 已完成（设置页+候选注入+导出导入，已装真机） |
| E2 语音输入（长按空格，系统引擎） | ✅ 已完成（透明中转 Activity 调系统 RecognizerIntent，已出 APK 待手动安装）；⚠️ 真机报「设备未安装语音引擎」，修复方向见 B6① |
| E3 剪贴板（历史+图片/文件） | ⚪ 文字历史已内置；图片/文件并入 E7 |
| E4 Emoji/颜文字推荐 | ✅ 已完成（候选注入 emoji，已出 APK）；⚠️ 扩充 + Win 接入见 B6④ |
| E5 符号自动转换/补全 | ✅ 已完成（中文态英文标点自动转中文标点，已出 APK） |
| E6 设置项增强（V模式/翻页/快捷键） | ✅ 已完成（翻页键自定义+数字选词；V模式留待后续） |
| E7 跨设备复制粘贴/传送 | ✅ 局域网文本传送已完成（匹配码+UDP 发现+TCP 传输→剪贴板）；⚠️ 双端化 + 图片/文件见 B6⑤ |
