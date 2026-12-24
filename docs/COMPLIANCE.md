# 合规说明（AGPL-3.0 / GPL 隔离）

> 最后实测：2026-10-13 换约 AGPL-3.0（此前为自定义"禁商用"许可，2026-08-01 ~ 2026-10-13）

## 许可证

- **主许可证：仓库根目录 `LICENSE` = GNU AGPL-3.0 官方全文**（2026-10-13 换约，
  由原"哒哒自定义许可证 v1.0（禁商用）"整体替换，用户拍板）。
  - 允许任何使用（含商用），条件是衍生作品与**网络服务**（AGPL §13）同样以 AGPL-3.0 开源。
  - 三份全文同步：根 `LICENSE`、安卓模块 `yuyanime/LICENSE`、APK 随包
    `yuyansdk/src/main/res/raw/dada_license.txt`。
- 安装包内应只含 `LICENSE.txt`（同一文本），不得附带 GPL 的 `LICENSE_DADA.txt`。
- **换约合法性**：上游语燕输入法为 **BSD-3**（宽松许可，非 copyleft），衍生作品可以换许可；
  原 BSD-3 授权对**语燕继承的那部分代码**不可撤回（他人仍可按 BSD-3 使用该部分），
  其版权与免责声明保留在随包第三方声明中。项目不再含任何"商用需授权"条款，
  广州知产法院 (2019)粤73知民初207号（开源项目中不得叠加商用限制）的冲突随之消除。
- **商标**（待办）：品牌"哒哒"未注册商标；"他人 fork 后不得叫哒哒"目前无法律抓手，
  靠 AGPL 的署名条款与仓库声明，注册商标（中国 9 类/42 类）是唯一正解。

## 发行组件（适用本许可证）

| 组件 | 说明 |
|------|------|
| `dada-tsf` | 自研 TSF 壳 |
| `dada_engine` / `ime_core` | 自研解码与引擎 |
| `ime-settings` / `dada_keyviz` | 自研工具 |
| `tools/dictgen` 生成的 `*.dict` | 由 MIT 数据源编译 |
| 自研样式/图标/翻译词表 | 本仓库 |
| **安卓 `libime_android.so`** | 自研 Rust JNI+解码核（APK 内 6,402,432 B） |
| **安卓 `assets/decoder/*`** | 自研词库（core.dict / core_rare.dict / 分类库，20,920,635 B） |

## 🔴 安卓 APK 原生库 / 资源实测清单

| 文件 | 大小(APK内) | 许可 | 状态 |
|------|------------|------|------|
| `lib/arm64-v8a/libime_android.so` | 6,402,432 | 自研 | ✅ 自研，`com.dadashurufa.ime.DecoderNative` 加载 |
| ~~`lib/arm64-v8a/libyuyanime.so`~~ | ~~4,099,784~~ | ~~BSD-3（librime）~~ | ✅ **2026-10-07 已移出** → `yuyansdk/libs-removed/`（死代码，为零功能影响） |
| `lib/arm64-v8a/libhandwriting.so` | 913,776 | 闭源（搜狗） | ✅ **2026-10-08 已移出**（自研手写替代） |
| `lib/arm64-v8a/libSogouShell.so` | 7,629,352 | 闭源（搜狗） | ✅ **2026-10-08 已移出** |
| `lib/arm64-v8a/libgpen_handwriter.so` | 2,740,256 | 闭源（搜狗） | ✅ **2026-10-08 已移出** |
| `lib/arm64-v8a/libhwInterface.so` | 46,552 | 闭源（搜狗） | ✅ **2026-10-08 已移出** |
| ~~`assets/hw/**`~~ | ~~8,463,278~~ | ~~闭源（搜狗模型/授权）~~ | ✅ **2026-10-08 已移出**（含 `pubkey.pem`、`package-pathes*.xml`） |
| ~~`assets/pinyindb/*.txt`~~ | ~~603,967~~ | ~~**GPL-2**（pinyin4j 数据）~~ | ✅ **2026-10-07 已移出** → `yuyanime/third-party-removed/pinyindb-assets/` |
| `assets/decoder/**` | 20,920,635 | 自研/MIT 源 | ✅ |

### 结论

0. ✅ **APK 已无任何第三方原生库/数据**（2026-10-08 实测 `dadashurufa-ime_10080033_debug.apk`）：
   `lib/` 只剩自研 `libime_android.so`（6,441,640 B）；`assets/` 只剩自研 `assets/decoder/`（20,920,635 B）。
   体积 **34,159,022 → 22,140,299 B（−35%）**。断言脚本 `scripts/gpl/verify_apk_v4.py`（A~G 七项全绿）。
   校验脚本历史版本与复现脚本已全部收进 `scripts/gpl/`（原先在仓库根被 `.gitignore` 的
   `_verify*` / `_rm*` 吃掉 ⇒ 合规证据自己没进版本库；**新脚本别再取下划线前缀**）。
   **改词库/改 gradle/升 AGP 后必须重跑**，要从**仓库根**执行（脚本里路径写死或相对根）。

1. **JNI 层与解码 `.so` 已完全自研**：项目内无任何 `.cpp`/`.c`/`CMakeLists.txt` 原生源码，
   JNI 全部在 `ime-android/src/decoder_jni.rs`（Rust），逻辑委托 `ime-core::decoder::session`。
   ⚠️ 但 APK 里曾残留 `libyuyanime.so`——它是 **librime（Rime 引擎）的 Android 预编译库，许可 BSD-3**，
   不是"闭源需商业授权"（旧记录有误，已更正）。它**没有被任何代码加载**，属纯死重，**2026-10-07 已移到
   `yuyansdk/libs-removed/`**（`yuyansdk/libs/` 只剩搜狗 4 件）。验证：重建后 `libyuyanime` 不在 APK 内，
   APK 体积 34,159,022 → 32,635,792 B。
2. ~~**真正的第三方风险不是语燕，而是搜狗手写**…~~ ✅ **2026-10-08 已用自研替代并移出**：
   - 新增 `ime-core/src/decoder/handwriting.rs`（**字形模板匹配**：笔迹归一化 → 栅格化 →
     8 方向 HOG（双线性软分格 + 逐 cell 归一化）→ 余弦相似度 + 字频重排）。
   - 字集来自自研词库单字词频（`DecoderSession::hw_char_set`，前 3500 字），
     模板由**系统字体**在设备端现场渲染成 48×48 灰度图（**不打包任何字体文件**），
     结果缓存到 `filesDir/hw_tpl_*.bin` 供后续秒起。
   - Kotlin `HandWriting.kt` 重写为调用自研 JNI（`hwLoadTemplates`/`hwRecognize`/`hwCharSet`），
     **对外 8 个方法签名不变** ⇒ `HWEngine`/`HandwritingKeyboard` 零改动；
     同时删除 `ContextWrapper` 伪装包名绕过搜狗 license 校验的代码。
   - 4 个闭源 `.so` + `assets/hw`（合计约 19.8 MB）已移出到
     `yuyanime/third-party-removed/sogou-handwriting/`；`Launcher.kt` 的 assets/hw 拷贝也已删除。
3. ~~**`pinyin4j` 是 GPL-2.0**…~~ ✅ **2026-10-07 已替换**：
   `ime-core` 新增 `src/decoder/pinyin_text.rs`，暴露 JNI
   `DecoderNative.pinyinHead(text,max)` / `pinyinToned(text)`，等效复刻
   `PinyinHelper.getPinYinHeadChar` / `toHanYuPinyin(…, "'")`；数据取自
   `tone_pinyin.rs`（pypinyin，**MIT**，8216 字）。
   - 两个调用点已改：`EditPhrasesView.kt`（常用语简拼）、`HWEngine.kt`（手写候选注音）。
   - 9 个 GPL `.java` 与 604 KB `assets/pinyindb/` 已移到 `yuyanime/third-party-removed/`。
   - 语义对齐：pinyin4j 本身就是**逐字符**查表、不做词组多音字消歧，故本实现行为一致（非回归）。

## 不得随产品分发（GPL / 仅开发对照）

| 路径 | 许可 | 用途 |
|------|------|------|
| `weasel/`、`_ref/weasel/` | GPL-3 | TSF 对照实现 |
| `rime-ice/`、`rime_assets_backup/` | GPL-3 | 旧词库对照 |
| `_keyviz_ref*/` | GPL-3 | 按键显示参考 |
| `decoder_rime_ice_backup/`（安装目录） | 派生风险 | 已备份的旧词库 |
| `yuyanime/reference-dicts-NOT-SHIPPED/` | GPL-3 | 安卓已物理移出的 rime-ice 词库 |

🔴 上表这些隔离目录**已写进 `.gitignore`**（2026-10-12）：`git clone` 本身就是一次分发，
GPL/闭源数据只要进了 HEAD，"发行包不含 GPL" 就自相矛盾。它们只作本机对照，要长期留存请自行另设备份。
⚠️ 另有已知残留：`yuyanime/{app,yuyansdk}/build_bak*/**/decoder/*.dict.yaml` 里还有多份 GPL 词库的
旧构建中间产物（被 `*build_bak*` 挡着不入库，但**手抄目录发人会跟着走**）。

打包前执行：`scripts/package_exclude_gpl.ps1`
安装目录剥离：`scripts/strip_gpl_from_install.ps1`（已对 weasel/rime.dll/WinSparkle 执行）。
安卓打包校验：`scripts/gpl/verify_apk_v4.py`（最新口径）、`verify_apk_v3.py`（历史版本）。

## 🔴 Linux 端许可边界：框架 LGPL ≠ 列表里的中文引擎 GPL

（2026-10-12 用 Fedora RPM 元数据实测，不是记忆）

```bash
rpm -q --queryformat "%{NAME} | %{LICENSE}\n" ibus ibus-libs ibus-gtk3 ibus-libpinyin
```

| 组件 | 许可 | 和我们的关系 |
|---|---|---|
| `ibus` / `ibus-libs` / `ibus-gtk3` / `ibus-panel` | **LGPL-2.1-or-later** | **框架**。我们只跟它讲 D-Bus |
| `dada-ibus`（我们的引擎） | 自研 | 独立进程，纯 Rust + zbus，**不链接任何 LGPL 库** ⇒ 不继承 LGPL 义务 |
| `ibus-libpinyin`（智能拼音） | **GPL-3.0-or-later** | 🔴 **别的引擎，不是框架**。IBus「首选项」添加列表里的中文拼音就是它 |
| `ibus-typing-booster` | GPL-3.0-or-later AND Apache-2.0 | 同上，别的引擎 |

**结论与红线**：

1. IBus 框架本身没有风险；**但首选项界面里那个"中文拼音（智能拼音）"是单独协议的第三方引擎**，
   它今天能出现在列表里，只是因为系统预装了 `ibus-libpinyin`，**与我们无关**。
2. 安装脚本 / 打包 spec / README **一律不得**把 `ibus-libpinyin`（或任何第三方中文引擎）
   写成依赖或"先装它才能用"的前置步骤——我们自带的 `dada` 引擎本身就是中文输入方案。
   已核查（2026-10-12 全仓 grep `dnf|apt-get|yum`）：`install_dev.sh`、`install_kde_wayland.sh`
   与 README **零包管理器调用**，只装我们自己的产物与 desktop/systemd 条目；
   唯一一次 `sudo dnf install` 出现在 `ibus_doctor.sh:160` 的**诊断提示文本**里，
   且对象仅限 LGPL 框架包（`ibus` / `ibus-libs` / `ibus-gtk3`），不涉及任何中文引擎。
   规则：`ibus-libpinyin` 这类 GPL 引擎名**永远不得**进入脚本、spec、README 或提示语。
3. 诊断/测试时**不要**用 libpinyin 打出的中文当"我们的输入法可用"的证据。
   2026-10-10 就被这个骗过一次（截图里能打字，实际 `pgrep -c dada-ibus` = 0）。
   `ime-linux/tools/linux-verify/verify.py` 的 S4/S5 就是防这个：
   查 `ActiveEngines` 里有没有 `dada`，并查 `GlobalEngine` **是不是** `dada`。
4. `fcitx5` 路线在许可上是**退步**：addon 必须链接 `Fcitx5::AddonInstance`（C++ vtable，
   Rust 无稳定 ABI）⇒ LGPL 动态链接义务立刻产生，还要引入 C++/CMake。所以维持 IBus 纯 D-Bus 路线。
   `ime-linux/packaging/start_ibus_session.sh` 是误判期产物，当时会建议"改用 fcitx5"；
   2026-10-12 已在脚本顶部标注废弃并删掉该建议（它那句"IBus 不可用"也是假失败：
   ibus-1.5.34 根本没有 `GetVersion` 方法）。
5. 真正要盯的 GPL 风险从来不是框架，而是**词库数据**（见上表）。

## BSD-3 第 2 条（二进制分发义务）

**必须 "reproduce" 版权声明 + 条件 + 免责声明** —— **只给 GitHub 链接不算**（离线/失效即取不到）。
已把三份全文打进 APK：`yuyansdk/src/main/res/raw/{dada,upstream,third_party}_license.txt`，About 页 `showLicenseDialog` 直接读。

## 桌面端随包许可文本（2026-10-13 补齐）

同一条义务此前**桌面端整段漏了**：MIT/BSD 要求随包复现许可全文，而
`~/dadashurufa-install` 里只有我们自己的 `LICENSE`（Windows 安装目录有
`LICENSE.txt`，但没有任何第三方声明；Linux 安装目录**两份都没有**）。
词库是 MIT 数据编译出来的，不带声明就是违约。

现在的口径（两端一致，文本是同一份）：

| 随包文件 | 来源 | 装机位置 |
|---|---|---|
| `LICENSE.txt` | 仓库根 `LICENSE` | `$PREFIX/LICENSE.txt`；`D:\Program Files\DadaIME\LICENSE.txt` |
| `THIRD_PARTY.txt` | **新增** `licenses/THIRD_PARTY.txt` | 同上 |

`licenses/THIRD_PARTY.txt` 是**桌面端专用**的第三方声明：只列桌面端真的带的东西
（jieba / THUOCL / pinyin-data / phrase-pinyin-data / mapull 五个 MIT 数据源，
**五份 MIT 原文逐字附在文末**，版权行用 curl 从上游 `LICENSE` 取回，不是凭记忆写），
并说明 IBus 只走 D-Bus 不链接、GPL 引擎不随包分发。安卓那份
`third_party_license.txt` 保持独立（它还要讲 YuyanIME/AndroidX/CNS11643）。

卡口（不是只写文档）：
- Linux：`install_dev.sh` 缺任一文本就 **exit 1**；`verify.py` 新增 **SC** 组四项断言
  —— 两份文本存在且含标记字串、`decoder/` 无 `base/en_ext/en` 残留、
  脚本与文档里不得出现"包管理器 + GPL 引擎"同一行。
  2026-10-13 在 fedora66 实跑：`--build` 全绿（SC 4/4），并做过**反向验证**
  （藏掉 `LICENSE.txt`、塞进一个 `wubi86.dict` ⇒ 三项如实 FAIL，还原后回到 PASS）。
- Windows：`_deploy.py` 每次部署同步两份文本进安装目录（放在拷 DLL **之前**，
  免得被 ctfmon 文件锁挡住而漏掉）；实测已落到
  `D:\Program Files\DadaIME\{LICENSE.txt, THIRD_PARTY.txt}`。
- `licenses/*.txt` 已在 `.gitattributes` 强制 LF（随包文本要给 Linux 读）。

## 数据与用户数据

- **`user_dict.yaml`（自学习）**：用户数据，升级/卸载**禁止删除**；打包勿写入安装覆盖逻辑。
- 词库 `core.dict` 等：生成源见 `docs/THIRD_PARTY.md`。
- 生僻库 `core_rare.dict`：无第三方授权文本（若未来出现 `third_party` 字段需同步更新）。

## 文档口径

- 避免写「基于 Rime/Weasel」；可写「功能参考公开实现，代码自研」。
- About 页**要写**「GNU AGPL-3.0」（真开源，光明正大）；「基于语燕输入法」按 BSD-3
  署名要求**保留**（AboutFragment 已有上游许可入口，别删）。
- 致谢保留 MIT/BSD 来源链接（见 `THIRD_PARTY.md`）。

## 待决策清单

| # | 事项 | 状态 / 建议 |
|---|------|------|
| 1 | 移除 `libyuyanime.so`（librime，死代码） | ✅ **已完成** 2026-10-07，移至 `yuyansdk/libs-removed/`，重建验证不在 APK 内 |
| 2 | 搜狗手写（4 so + `assets/hw` ≈11.3 MB + 伪装包名） | ✅ **已完成** 2026-10-08：自研手写替代（`handwriting.rs` + `hw_nn.rs`），4 个 `.so` 与 `assets/hw` 已移至 `yuyanime/third-party-removed/sogou-handwriting/`；复现脚本 `scripts/gpl/remove_sogou_handwriting.py` |
| 4 | 英文联想候选（移除 rime-ice `en`/`en_ext` 的代价） | ⏳ **待做**：英文模式仍可输入（字母直通）但**无英文候选词**。补回要用宽松许可词表（SCOWL / dwyl-english-words 之类）生成同格式 `en.dict.yaml` 放回 `assets/decoder/` |
| 5 | 五笔码表 | ✅ **2026-12-09（v382）：三端都有五笔 86，码表换非 rime 源**。原 rime-wubi 是 LGPL-3.0 → 弃用；改用 `definite/ibus-table-chinese` 的 `tables/wubi-jidian/wubi-jidian86.txt`（极点五笔 86 · 极爽词库 6.0，头部 `LICENSE = Freely redistributable without restriction`），生成 `lib/dicts/wubi86.dict.yaml`（`词\t码\t词频`，带真实 Google 词频）随包分发。与旧表逐条比对：**131,916 共有词中 131,914 编码完全一致**（仅 `Χ` `zzxx→zzdx`、`㣺` `nhty→nyi` 两处生僻字差异）。Windows/Linux/安卓三端均已落地：Win `tsf_proto.rs` schema 2（含四码唯一自动上屏）、Linux `dada-ibus.rs` `Mode::Wubi`、安卓 `DecoderEngine.Mode.WUBI`。`verify_apk_v4.py` 的 GPL 名单**已摘掉 wubi86**，改为 `[H]`「五笔码表必须存在」断言；Linux `verify.py` SC 组同样改为"必须有 wubi86"。**九键仍仅安卓、笔画仍仅安卓**（桌面端这两项维持不做） |
| 3 | `pinyin4j`（GPL-2）替换 | ✅ **已完成** 2026-10-07，`ime-core/src/decoder/pinyin_text.rs` + 2 个 JNI；源码与数据移至 `yuyanime/third-party-removed/` |
| 6 | `mapull` 词表来源（`core.dict`/`core_rare.dict` 的补充词输入） | ⚠️ **已缓解，留一条存疑**：`tools/dictgen/scripts/fetch_raw.py` 只取该库的**词表**（`word` 字段），拼音由 MIT 的 pypinyin 重生成，库自带的释义/带调拼音从未使用。仓库自称 MIT；有第三方文章称其源自 CC-CEDICT（CC BY-SA），**分歧未证实**。触发条件：若将来要用它的释义或带调拼音，先解决此分歧 |
| 7 | `stroke.dict.yaml`（3.5 MB） | ⏸ **2026-10-12：暂保留 + 文档留证；且桌面端不装**。Windows 安装器早已 Delete 它，Linux `install_dev.sh` 同日对齐（跳过 + 清理旧安装残留）⇒ 该文件**现在只随安卓包发行**，故许可落定的必要性只针对**安卓对外发行**。主码表（CNS11643 全字库）为台湾政府开放数据可用（**署名已进随包 `third_party_license.txt` 第 4 条**）；附码表 / Rime stroke 方案整理 / Ext J 扩充三部分无许可声明，来源与**原文头部已照抄留档**在 `THIRD_PARTY.md`。**无替代品前不能删**（安卓笔画输入依赖） |
| 8 | `core_rare.dict` 来源 | ✅ **2026-10-12 已澄清**：不是独立数据源，就是 dictgen 把同一批词按词频阈值切出的低频分层，许可随 `core.dict` 的输入（见 `THIRD_PARTY.md`） |
| 9 | Windows **没有可用的打包脚本** | ⚠️ **2026-10-13 发现**：`DadaIME_setup.nsi` 还是 weasel 时代的架构（前端 `weaselx64.dll`、后端 `WeaselServer.exe` + `WinSparkle.dll`，`!define SRC .../weasel/output`），而当前前端是自研 `dada-tsf`。它引用的 `weasel/` 目录**本机已不存在**（`.gitignore` 隔离），所以照现在这样是**编不出包**（`File` 找不到就报错，属于"响亮地坏"，不会偷偷发 GPL）；安装目录里的 weasel 产物也已搬进 `_gpl_removed/`。**待决策**：要对外发 Windows 包，得先有一个装 `dada_tsf_vNNN.dll + dada_engine.exe + ime_settings.exe + data/ + LICENSE.txt/THIRD_PARTY.txt` 的新 nsi；顺带把 `_deploy.py` 的注册表逻辑收进安装包，别再靠散落的 `_reg_v*_admin.cmd`。在它有替代品之前，**不要**把这个 nsi 当成发行路径 |
| 10 | 整体许可路线 | ✅ **2026-10-13 决定：AGPL-3.0**（用户拍板）。同批决定：**自研候选面板替换 ibus-ui-gtk3 的 UI**（品牌化候选窗）；`dadashurufa-wayland.desktop` **保留**并改指自研面板。连带口径：Linux 发行包对 ibus 写 `Requires` 不 bundle；随包文本三处同步已换 AGPL 全文；"注册商标"列为本文件待办 |

移出物存放位置（**只 `os.rename`，未删除，可随时挪回**；三处均已 `.gitignore`）：
- `yuyanime/yuyansdk/libs-removed/{arm64-v8a,armeabi-v7a,x86,x86_64}/libyuyanime.so`
- `yuyanime/third-party-removed/pinyin4j-src/`、`yuyanime/third-party-removed/pinyindb-assets/`
- `yuyanime/reference-dicts-NOT-SHIPPED/`（含 rime 版 `wubi86.dict.yaml`；该目录 v382 已整体删除）
  —— 注意：**五笔在 v382 重新进包**，但不再用 rime 版：现用 `definite/ibus-table-chinese`
  的极点五笔 86 表（授权 `Freely redistributable without restriction`）转成
  `assets/decoder/wubi86.dict.yaml`，见 `docs/dict-gpl-replacement.md`。
- 复现脚本：`scripts/gpl/remove_librime_so.py`、`remove_pinyin4j.py`、`remove_sogou_handwriting.py`

Fedora 笔电上那份安卓镜像（手工同步、比仓库旧）同样清过：2026-10-12 把
`yuyansdk/src/main/assets/decoder/wubi86.dict.yaml` 移出。该目录内
`reference-dicts-NOT-SHIPPED/wubi86.dict.yaml` 已有同一份（md5 一致），故直接删掉重复副本。
仓库内该文件早已移除，APK 断言 `[E] GPL 词库` 亦为绿。
