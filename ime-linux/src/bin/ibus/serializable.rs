//! IBus 可序列化对象编码 + 引擎注册。
//!
//! IBus 的 `CommitText` / `UpdatePreeditText` / `UpdateLookupTable` 三个信号，
//! 载荷类型都是 `v`（variant），里面的值不是普通字符串，而是 IBus 自己的
//! **GObject Serializable** 编码 —— 形如：
//!
//! ```text
//! ("IBusText", <attachments>, <字段1>, <字段2>, ...)
//! ```
//!
//! 第一个成员是**类型名**，第二个是 `a{sv}` 属性表（我们全部传空表），
//! 之后按各类型的字段顺序排列。这个布局来自 IBus 源码
//! `src/serializable.c: serialize_object()`，不是猜测。
//!
//! ## 为什么必须用 `StructureBuilder` 而不是普通 tuple
//!
//! `OwnedValue::from(("IBusText", empty_map, "abc", attrs))` **编译不过** ——
//! D-Bus variant 的每个字段都要满足 `DynamicType`，而 `String`、`u32`、
//! `Vec<...>` 各自的具体类型不同，元组无法统一推断。`StructureBuilder`逐字段
//! `add_field`（内部把每项包成 `Value`）才是正确做法，这也是 zbus 自己的做法。

use std::collections::HashMap;

use zbus::zvariant::{OwnedValue, StructureBuilder, Value};
use zbus::Connection;

use super::super::{COMPONENT_NAME, ENGINE_LABEL, ENGINE_NAME, VERSION};

/// 把任意可编码的值转成 `OwnedValue`。
///
/// ⚠️ zbus 4 **没有** `impl From<Structure> for OwnedValue`（只有
/// `Value::try_to_owned()`），所以 `StructureBuilder` 造出来的结构必须走
/// `Value::new(..).try_to_owned()`。直接 `OwnedValue::from(structure)`
/// 编译不过（E0277）。这里封一层，全文件统一用 `own(..)`。
fn own<T>(value: T) -> OwnedValue
where
    T: Into<Value<'static>> + zbus::zvariant::DynamicType,
{
    Value::new(value)
        .try_to_owned()
        .expect("D-Bus 值应能转成 OwnedValue")
}

/// `a{sv}` 空属性表：所有 IBus 可序列化对象的第 2 个成员。
///
/// IBus 反序列化时会遍历属性表（我们一个属性都不给），所以空表是合法的。
///
/// ⚠️ **必须返回裸 `HashMap`（动态类型 `a{sv}`），绝不能包成 `OwnedValue`/`Value`！**
/// `OwnedValue` / `Value` 的动态类型永远是 `v`（variant）。一旦把这种 wrapper 当结构体
/// 字段塞进去，该字段在总线上的签名就变成 `v` 而非 `a{sv}`。而 IBus daemon 对
/// `attachments` 字段做的是 `g_variant_get(child, "a{sv}", &x)`，收到 `v` 会触发
/// `valid_format_string` 断言失败 → **daemon 直接 hard-abort 崩溃**（表现就是
/// `RegisterComponent` 时 "failed to read from socket"、daemon 进程消失）。
/// 顶层 payload 的 `v` 包裹（`RegisterComponent` / 信号载荷）由 `own()` 负责，
/// 内层字段一律用原生类型（attachments 用裸 `HashMap` 即 `a{sv}`）。
fn empty_attachments() -> HashMap<String, OwnedValue> {
    HashMap::new()
}

/// `IBusAttrList` 的空列表。**不能省略** —— GObject 反序列化要求该字段存在。
///
/// 🔴 **类型名必须是 `IBusAttrList`，不是 `IBusTextAttrList`（2026-10-10 实测）**。
/// `src/ibusattrlist.c` 里是 `G_DEFINE_TYPE (IBusAttrList, ibus_attr_list, IBUS_TYPE_SERIALIZABLE)`，
/// 而 `src/ibusserializable.c` 序列化时用
/// `g_variant_builder_add (&builder, "s", g_type_name (G_OBJECT_TYPE (object)))`，
/// 反序列化时再 `g_type_from_name(type_name)`。名字写错 ⇒ `g_type_from_name` 返回无效类型，
/// 每条 IBusText 都会刷：
/// ```text
/// IBUS-CRITICAL: ibus_serializable_deserialize_object:
///                assertion 'g_type_is_a (type, IBUS_TYPE_SERIALIZABLE)' failed
/// GLib-GObject-CRITICAL: g_object_ref_sink: assertion 'G_IS_OBJECT (object)' failed
/// ```
///
/// 列表字段是 `av`（每个元素一个可序列化 variant），空列表即可。
fn empty_attr_list() -> OwnedValue {
    own(
        StructureBuilder::new()
            .add_field("IBusAttrList")
            .add_field(empty_attachments())
            .add_field(Vec::<OwnedValue>::new())
            .build(),
    )
}

/// `IBusText` —— 组字区文本与上屏文本。
///
/// 字段顺序：`("IBusText", a{sv}, text: s, attrs: IBusAttrList)`
///
/// 我们不渲染属性（无下划线/高亮），传空 `IBusAttrList`。
pub fn ibus_text(s: &str) -> OwnedValue {
    own(
        StructureBuilder::new()
            .add_field("IBusText")
            .add_field(empty_attachments())
            .add_field(s.to_string())
            .add_field(empty_attr_list())
            .build(),
    )
}

/// `IBusLookupTable` —— 候选表。
///
/// 🔴 **字段顺序（2026-10-10 依 IBus 1.5.34 源码 `src/ibuslookuptable.c` 重写）**
///
/// 旧实现只有 `"IBusLookupTable", a{sv}, cursor_pos, number, candidates` 五个字段，
/// 与 daemon 的 `ibus_lookup_table_deserialize` 完全对不上，导致：
/// ```text
/// GLib-CRITICAL: format string 'b' has a type of 'b' but the given value has a type of 'av'
/// GLib-ERROR:    Attempt to access item 5 in a container with only 5 items
/// ```
/// （第 4 号槽位 daemon 期望 `cursor_visible: b`，我们塞的是 `candidates: av`；
/// 紧接着取第 5 号槽位 `round` 就越界 —— 容器只有 5 项。）
///
/// 真实布局（父类 `IBusSerializable` 先写入 0: 类型名、1: `a{sv}` 属性表）：
/// ```text
/// 0  s  "IBusLookupTable"
/// 1  a{sv} attachments
/// 2  u  page_size        每页候选数
/// 3  u  cursor_pos       高亮项下标
/// 4  b  cursor_visible   是否显示光标
/// 5  b  round            是否循环翻页
/// 6  i  orientation      0=横向，1=纵向
/// 7  av candidates       🔴 每项是 **IBusText**，不是 IBusCandidate
/// 8  av labels           序号提示（可空）
/// ```
///
/// 🔴 **`candidates` 的每一项必须是 `IBusText` 而不是 `IBusCandidate`**：
/// daemon 侧 `ibus_lookup_table_deserialize` 直接
/// `ibus_lookup_table_append_candidate (table, IBUS_TEXT (ibus_serializable_deserialize (var)))`，
/// 把每个候选**按 IBusText 解包**。塞 `IBusCandidate` 类型名会走错分支。
///
/// `cursor_pos` 是**高亮项在 `candidates` 里的下标**，不是页码。
pub fn lookup_table(candidates: &[String], cursor: usize) -> OwnedValue {
    let items: Vec<OwnedValue> = candidates.iter().map(|c| ibus_text(c)).collect();
    // labels 留空：IBus panel 会自己补 "1"/"2" 序号，给了反而可能重复。
    let labels: Vec<OwnedValue> = Vec::new();
    own(
        StructureBuilder::new()
            .add_field("IBusLookupTable")
            .add_field(empty_attachments())
            .add_field(candidates.len() as u32) // page_size
            .add_field(cursor as u32) // cursor_pos
            .add_field(true) // cursor_visible
            .add_field(false) // round：不循环翻页
            .add_field(0i32) // orientation：横向
            .add_field(items) // candidates: av[IBusText]
            .add_field(labels) // labels: av
            .build(),
    )
}

/// 引擎描述（`IBusEngineDesc`）—— 注册时随 component 一起发给 daemon。
///
/// ⚠️ 字段顺序/数量/类型**必须**对齐 IBus 1.5.34 的真实 D-Bus 结构。
/// 2026-10-13 直接拉上游 `src/ibusenginedesc.c: ibus_engine_desc_serialize`
/// 逐字段核对（注释里写明了"顺序不得改动，ibus-qt 之类也按这个顺序解"）：
///
/// ```text
/// ('IBusEngineDesc', a{sv},
///   name, longname, description, language, license, author, icon, layout,   1-8  s
///   rank,                                                                    9   u32
///   hotkeys, symbol, setup, layout_variant, layout_option,                   10-13 s
///   version, textdomain, icon_prop_key)                                      14-17 s
/// ```
///
/// 🔴 `language` 必须是 **`zh_CN`（下划线）**。之前写的 `zh-CN`：打字不受影响，
/// 但所有按语言分组展示引擎的界面（`IBus.get_language_name()` / 首选项的语言树）
/// 都归不进「中文」，等于自己把入口藏起来了。
fn engine_desc() -> OwnedValue {
    own(
        StructureBuilder::new()
            .add_field("IBusEngineDesc")       // 可序列化类型名（必须匹配 IBus GType）
            .add_field(empty_attachments())    // a{sv} 属性表
            .add_field(ENGINE_NAME.to_string()) // 1 name
            .add_field(ENGINE_LABEL.to_string()) // 2 longname
            .add_field("自研解码：全拼 / 双拼 / 英文，Shift+字母循环切换".to_string()) // 3 description
            .add_field("zh_CN".to_string())    // 4 language（下划线，见上方红字）
            .add_field("DadaIME Custom License".to_string()) // 5 license
            .add_field("LiuFenCN <792818521@qq.com>".to_string()) // 6 author
            .add_field(String::new())          // 7 icon（桌面端没有随包 png，用 symbol）
            .add_field("default".to_string())  // 8 layout（libpinyin 也是 default）
            // 9 rank：影响列表排序（libpinyin 99 / chewing 80），0 会垫底
            .add_field(90u32)
            // 10 hotkeys：故意留空。Super+Space 已被桌面占用，绑键容易和用户抢
            .add_field(String::new())
            .add_field("哒".to_string())       // 11 symbol：面板上显示的字
            .add_field(String::new())          // 12 setup（Linux 端设置程序还没有）
            .add_field(String::new())          // 13 layout_variant
            .add_field(String::new())          // 14 layout_option
            .add_field(VERSION.to_string())    // 15 version
            .add_field(String::new())          // 16 textdomain
            .add_field(String::new())          // 17 icon_prop_key
            .build(),
    )
}

/// `IBusComponent` —— 注册载荷，内含引擎描述数组。
///
/// ⚠️ 类型名必须是 `IBusComponent`（之前误写成 `IBusComponentDesc` 会被
/// IBus 拒绝并报 "The first argument should be an IBusComponent"）。
///
/// ⚠️ 字段顺序/数量**必须**严格对齐 IBus 1.5.34 源码 `ibuscomponent.c`
/// `ibus_component_serialize`（这是 2026-10-10 从 github 拉源码逐字段核对的，
/// 不是记忆）：
///
/// ```text
/// ("IBusComponent", a{sv},
///   name(s), description(s), version(s), license(s), author(s),
///   homepage(s), exec(s), textdomain(s),
///   observed_paths(av),            ← 我们无，传空 av
///   engines(av))                   ← 每个元素是 EngineDesc 的 v
/// ```
///
/// 共 **12 个 dbus 字段**（不含最外层类型名与属性表）。之前漏了 `textdomain`
/// 与 `observed_paths`，导致 `engines`(av) 落到 daemon 期望 `textdomain`(s)
/// 的位置，daemon 报 "expected 's' but got 'av'" 并直接崩。
fn component_desc() -> OwnedValue {
    let engines: Vec<OwnedValue> = vec![engine_desc()];
    // 观察到的路径（observed paths）：我们没有任何，传空 av。
    let observed_paths: Vec<OwnedValue> = Vec::new();
    own(
        StructureBuilder::new()
            .add_field("IBusComponent")                  // 0 可序列化类型名
            .add_field(empty_attachments())              // 1 a{sv} 属性表
            // 2 name：🔴 必须与 packaging/dada.xml 的 <name> 一字不差。
            //    组件表（首选项读的那张）来自 xml，运行时注册走的是这个名字；
            //    两边不一致就会被当成两个组件，界面上出现重复项、daemon 也不知道
            //    CreateEngine 该发给谁。libpinyin 就是这么对齐的。
            .add_field(COMPONENT_NAME.to_string())
            .add_field("哒哒输入法（全拼 / 双拼 / 英文）".to_string()) // 3 description
            .add_field(VERSION.to_string())              // 4 version
            .add_field("DadaIME Custom License".to_string()) // 5 license
            .add_field("LiuFenCN <792818521@qq.com>".to_string()) // 6 author
            .add_field("https://github.com/LiuFenCN/Dada-Input-Method".to_string()) // 7 homepage
            // 8 exec 故意留空：真正负责"由 IBus 拉起"的是 xml 里的 <exec>，它指向
            //   包装脚本（要导出 DADA_DICT_DIR）。这里填裸二进制路径的话，
            //   daemon 一旦按它重启引擎就会找不到用户前缀里的词库。
            .add_field(String::new())
            .add_field(String::new())                    // 9 textdomain
            .add_field(observed_paths)                    // 10 observed_paths (av)
            .add_field(engines)                           // 11 engines (av)
            .build(),
    )
}

/// 向 IBus 注册本引擎（`org.freedesktop.IBus.RegisterComponent`）。
///
/// 注册载荷是 variant，内含 `IBusComponentDesc` 的 GObject 序列化表示。
/// 引擎必须先在自己的对象路径上导出 `org.freedesktop.IBus.Engine` 接口，
/// daemon 之后才会通过 `org.freedesktop.IBus.Factory.CreateEngine` 来取它。
///
/// ⚠️ 这一步**需要图形会话**：IBus daemon 在纯 tty 下起不来完整功能
/// （实测报 `Not connected to the ibus bus`）。
pub async fn register_component(conn: &Connection) -> zbus::Result<()> {
    let component = component_desc();

    conn.call_method(
        Some("org.freedesktop.IBus"),
        "/org/freedesktop/IBus",
        Some("org.freedesktop.IBus"),
        "RegisterComponent",
        &(component,),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 回归：候选表必须能被编码成 variant。
    ///
    /// 锁住"结构与 D-Bus 类型匹配"这个基本性质 —— 如果把 `cursor_pos` 从
    /// `u32` 改成别的类型，这里会先炸。
    /// ⚠️ 它**不能**验证 IBus 是否接受（那是运行时的事）。
    #[test]
    fn lookup_table_encodes() {
        let cands = vec!["你好".to_string(), "尼豪".to_string()];
        let v = lookup_table(&cands, 0);
        assert!(encodes(&v), "候选表应能编码");
    }

    #[test]
    fn ibus_text_encodes() {
        assert!(encodes(&ibus_text("abc")));
    }

    /// 空候选表也要能编码（隐藏候选窗时虽不发，但边界要能过）。
    #[test]
    fn empty_lookup_table_encodes() {
        assert!(encodes(&lookup_table(&[], 0)));
    }

    /// 属性表空不空都能编码（IBus 反序列化时会遍历属性表）。
    #[test]
    fn attachments_encode() {
        assert!(encodes(&empty_attachments()));
    }

    /// 组件描述也要能编码（注册时整体作为 variant 发送）。
    #[test]
    fn component_encodes() {
        assert!(encodes(&component_desc()));
    }

    /// 能否编码成 D-Bus 字节流。
    ///
    /// ⚠️ zvariant 4 的 `to_bytes` 需要**两个**参数（`Context` + 值），
    /// 只传值会报 E0061；且 `Context` 在 **`serialized`** 子模块下
    /// （`zvariant::Context` 只保留了 deprecated 别名 `EncodingContext`），
    /// 构造是 `Context::new_dbus(endian, position)`。
    fn encodes<T>(value: &T) -> bool
    where
        T: serde::ser::Serialize + zbus::zvariant::DynamicType,
    {
        let ctxt = zbus::zvariant::serialized::Context::new_dbus(
            zbus::zvariant::Endian::Little,
            0,
        );
        zbus::zvariant::to_bytes(ctxt, value).is_ok()
    }
}