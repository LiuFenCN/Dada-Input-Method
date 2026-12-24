# vault-core（内置副本）

`dadashurufa` 的 Windows「密码保险箱」与 DAA 联动功能（`--features daa`）所需的加密库，
原先以 `../Digital asset account/daa/crates/vault-core` 跨仓库 path 依赖引用，导致公共仓库
单独 clone 时 Cargo 解析 manifest 失败。现以源码副本内置于此，路径固定为 `third_party/vault-core`。

- 上游：DAA 项目 `daa/crates/vault-core`（MIT）
- 修改：仅把 `password_policy.rs` 单元测试里的一处口令样例换成中性测试串
- 同步：上游改动时整体覆盖本目录即可（保持 crate 名与版本 `vault-core 0.1.0`）