# GPL / 闭源合规闸门（安卓 + Windows + Linux）

这些脚本是**发行包的最后一道断言**：解包产物、逐文件核对有没有混进
GPL / 闭源第三方数据。它们原先叫 `_verify_apk*.py`、`_remove_*.py`，躺在仓库根，
被 `.gitignore` 的 `_verify*` / `_rm*` 规则吃掉 ⇒ **合规证据本身没进版本库**。
挪到这里并去掉下划线前缀，是为了让它可追溯、可复跑。

## 怎么跑

路径多为**写死的绝对路径或相对仓库根**，所以从**仓库根**执行：

```bash
cd /f/work/vswin/dadashurufa          # 或 F:\work\vswin\dadashurufa
python scripts/gpl/verify_apk_v4.py   # 最新一版：A~G 七项断言
```

改词库、改 `build.gradle`、升级 AGP 之后**必须重跑** —— 2026-10-07 那次就是
`sourceSets...assets.exclude` 对 library 模块的 `packageOfflineDebugAssets`
**不生效**，5 个 GPL 文件照样进 APK，靠这个脚本才抓出来。

| 脚本 | 作用 |
|---|---|
| `verify_apk_v4.py` | 当前口径：APK 内 `lib/` 只剩自研 `.so`，`assets/` 只剩自研词库 |
| `verify_apk.py` / `_v2` / `_v3` | 历史版本，保留是为了看断言口径怎么演进来的 |
| `verify_dict_guard.py` | 用户词库 `user_dict.yaml` 升级/卸载不被覆盖的守卫 |
| `remove_librime_so.py` | 复现「移出 `libdadaime.so`（librime，BSD-3 死代码）」 |
| `remove_pinyin4j.py` | 复现「替换 pinyin4j（GPL-2）→ 自研 `pinyin_text.rs`」 |
| `remove_sogou_handwriting.py` | 复现「移出搜狗闭源手写 4 个 `.so` + `assets/hw`」 |
| `../package_exclude_gpl.ps1` | 打包时排除 GPL 目录 |
| `../strip_gpl_from_install.ps1` | 安装目录剥离 weasel/`rime.dll`/WinSparkle |

⚠️ **文件名不要再加下划线前缀**：仓库根的 `.gitignore` 里 `_verify*` / `_rm*` / `_diag*`
这类规则不带前导 `/`，在**任意层级**都生效，加回下划线就等于又把证据踢出版本库。

## 隔离区在哪、为什么不入库

移出物**只做了 `os.rename`，没删除**，方便随时挪回：

- `dadaime/reference-dicts-NOT-SHIPPED/` —— rime-ice 的 GPL-3 词库
  （`base` / `8105` / `en` / `en_ext` / `wubi86`）。原先只靠 Gradle `exclude`，
  实测挡不住，改为**物理移出** assets 路径。
- `dadaime/third-party-removed/` —— pinyin4j 源码与 `assets/pinyindb`（GPL-2）、
  搜狗手写 4 个 `.so` + 模型。
- `dadaime/dadaime-sdk/libs-removed/` —— `libdadaime.so`（librime 预编译，BSD-3）。

**这三处已写进 `.gitignore`**：`git clone` 本身就是一次分发，GPL 数据只要进了 HEAD，
"发行包不含 GPL" 就自相矛盾了。要长期保留这些对照副本，请自己备份到仓库之外。

⚠️ 已知残留：`dadaime/{app,dadaime-sdk}/build_bak*/` 里还有多份 GPL 词库的旧构建中间产物
（`mergeDebugAssets`/`packageOfflineDebugAssets` 的 out 目录）。它们被 `*build_bak*` 规则
挡着不会入库，但**手动拷源码目录发人时会跟着走** —— 打包只走 `package_exclude_gpl.ps1`，
别手抄目录。

## 许可边界：框架 ≠ 引擎（Linux 端尤其要分清）

- **IBus 框架本身 LGPL-2.1-or-later**（Fedora RPM 元数据实测：`ibus` / `ibus-libs` /
  `ibus-gtk3` / `ibus-panel`）。我们的 `dada-ibus` 是**独立进程**，纯 Rust + zbus 走
  D-Bus IPC，**不链接任何 LGPL 库** ⇒ 不继承 LGPL 义务（类比：写 HTTP 客户端不继承服务端许可）。
- 🔴 但 IBus「首选项」界面里能添加的**中文拼音引擎**（智能拼音 = `ibus-libpinyin`）是
  **GPL-3.0-or-later** —— 那是**别人的引擎**，不是框架。它既不是我们的依赖，也绝不能变成依赖：
  安装/打包脚本不许 `dnf install ibus-libpinyin`，文档不许写"装个拼音引擎就能用"。
  我们自带的 `dada` 引擎本身就是中文输入方案。
- 同理 `fcitx5` 路线是**退步**：addon 必须链接 `Fcitx5::AddonInstance`（C++ vtable，
  Rust 无稳定 ABI）⇒ 属于 LGPL 动态链接，义务立刻产生，还要引入 C++/CMake。

详见 `docs/COMPLIANCE.md`、`docs/THIRD_PARTY.md`。
