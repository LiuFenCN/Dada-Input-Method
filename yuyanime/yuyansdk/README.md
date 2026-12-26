# 哒哒输入法 Android SDK（yuyansdk）

哒哒输入法 Android 端的输入视图、键盘容器、主题与设置壳所在模块。
核心输入能力由仓库内的自研解码器与 JNI 层提供，不包含预编译闭源动态库。

- 输入方案：全拼、双拼（小鹤 / 自然码 / 智能ABC / 微软 / 搜狗 / 紫光 / 首道）、中文 9 键、五笔 86、笔画、手写
- 键盘外观：哒哒自有键盘皮肤，跟随主题取色
- 设置页面：`assets/settings/index.html` 自包含 Web 设置壳，经 `WebSettingsActivity` 加载
- 词库：`assets/decoder/` 下的 `core.dict`（单字 + 常用词）、`core_rare.dict`（中低频扩展词）及分类词库

## 构建

```sh
./gradlew :yuyansdk:assembleRelease
```

或直接运行宿主应用的 `:app:assembleRelease` 生成 APK。

## 第三方声明

词库数据来源、框架中开源代码的 BSD 3-Clause 许可原文等，见
`src/main/res/raw/third_party_license.txt` 与仓库根目录 `docs/THIRD_PARTY.md`。