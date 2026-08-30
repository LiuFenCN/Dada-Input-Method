//! RIME 配置读写服务
//! 负责读写 default.custom.yaml / weasel.custom.yaml，并触发 WeaselDeployer 重新部署
//!
//! 配置文件位于用户数据目录（%APPDATA%\Rime）：
//!   - default.custom.yaml: 方案列表、每页候选数、快捷键等
//!   - weasel.custom.yaml:  外观（配色、字体、字号、横竖排等）

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct ConfigService {
    user_data_dir: PathBuf,
    deployer_path: PathBuf,
    /// 重新部署串行化，避免并发 deploy 冲突
    _deploy_lock: Mutex<()>,
}

impl ConfigService {
    pub fn new(user_data_dir: &str, deployer_path: &str) -> Self {
        Self {
            user_data_dir: PathBuf::from(user_data_dir),
            deployer_path: PathBuf::from(deployer_path),
            _deploy_lock: Mutex::new(()),
        }
    }

    fn default_custom_path(&self) -> PathBuf {
        self.user_data_dir.join("default.custom.yaml")
    }
    fn weasel_custom_path(&self) -> PathBuf {
        self.user_data_dir.join("weasel.custom.yaml")
    }

    /// 读取完整配置并返回结构化 JSON
    /// 返回格式：{ "default": {...patch...}, "weasel": {...patch...} }
    pub fn read_all(&self) -> Result<Value, String> {
        let default_patch = self.read_patch(&self.default_custom_path())?;
        let weasel_patch = self.read_patch(&self.weasel_custom_path())?;

        // 提取常用字段，方便前端直接使用
        let page_size = weasel_patch
            .get("menu/page_size")
            .or_else(|| default_patch.get("menu/page_size"))
            .and_then(|v| v.as_i64())
            .unwrap_or(5);
        let color_scheme = weasel_patch
            .get("style/color_scheme")
            .and_then(|v| v.as_str())
            .unwrap_or("lost_temple");
        let horizontal = weasel_patch
            .get("style/horizontal")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let font_face = weasel_patch
            .get("style/font_face")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let font_point = weasel_patch
            .get("style/font_point")
            .and_then(|v| v.as_i64())
            .unwrap_or(14);

        // 方案列表
        let schema_list: Vec<Value> = default_patch
            .get("schema_list")
            .and_then(|v| v.as_array())
            .map(|a| a.clone())
            .unwrap_or_default();

        Ok(json!({
            "default_patch": default_patch,
            "weasel_patch": weasel_patch,
            "summary": {
                "page_size": page_size,
                "color_scheme": color_scheme,
                "horizontal": horizontal,
                "font_face": font_face,
                "font_point": font_point,
                "schema_list": schema_list,
            }
        }))
    }

    /// 读取某个 .custom.yaml 的 patch 段
    fn read_patch(&self, path: &Path) -> Result<Value, String> {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        if content.trim().is_empty() {
            return Ok(json!({}));
        }
        // 用 serde_yaml 解析为 serde_json::Value（YAML 是 JSON 超集，可直接互转）
        let doc: Value = serde_yaml::from_str(&content)
            .map_err(|e| format!("parse {}: {}", path.display(), e))?;
        let patch = doc.get("patch").cloned().unwrap_or(json!({}));
        Ok(patch)
    }

    /// 读取完整文档（含 customization 段），用于合并后写回
    fn read_full(&self, path: &Path) -> Result<Value, String> {
        let content = std::fs::read_to_string(path).unwrap_or_default();
        if content.trim().is_empty() {
            return Ok(json!({
                "customization": {
                    "distribution_code_name": "Weasel",
                    "distribution_version": "0.17.4",
                    "generator": "Dadashurufa::ConfigService",
                    "rime_version": "1.17.0"
                },
                "patch": {}
            }));
        }
        serde_yaml::from_str(&content).map_err(|e| format!("parse {}: {}", path.display(), e))
    }

    /// 合并 patch 到指定文件并写回
    /// file: "default" | "weasel"
    /// patch: { "key.path": value, ... }
    /// deploy: 是否触发重新部署
    pub fn write_patch(
        &self,
        file: &str,
        patch: Value,
        deploy: bool,
    ) -> Result<(), String> {
        let patch_obj = match patch.as_object() {
            Some(o) => o.clone(),
            None => return Err("patch must be a JSON object".into()),
        };
        let patch_len = patch_obj.len();
        if patch_len == 0 {
            return Ok(());
        }

        let path = match file {
            "weasel" => self.weasel_custom_path(),
            _ => self.default_custom_path(),
        };

        // 读取现有文档
        let mut doc = self.read_full(&path)?;
        // 确保 doc 是对象且有 patch
        let patch_entry = doc
            .as_object_mut()
            .ok_or("config doc is not an object")?
            .entry("patch".to_string())
            .or_insert_with(|| json!({}));
        let patch_map = patch_entry
            .as_object_mut()
            .ok_or("patch section is not an object")?;

        // 合并：新 patch 覆盖旧值
        for (k, v) in patch_obj {
            patch_map.insert(k, v);
        }

        // 更新 modified_time
        if let Some(custom) = doc.get_mut("customization").and_then(|c| c.as_object_mut()) {
            custom.insert(
                "modified_time".to_string(),
                json!(format!("{}", current_time_str())),
            );
        }

        // 写回 YAML
        let yaml_str = serde_yaml::to_string(&doc)
            .map_err(|e| format!("serialize {}: {}", path.display(), e))?;
        std::fs::write(&path, yaml_str)
            .map_err(|e| format!("write {}: {}", path.display(), e))?;
        log::info!("Config patch written to {} ({} keys)", path.display(), patch_len);

        if deploy {
            self.deploy()?;
        }
        Ok(())
    }

    /// 触发 WeaselDeployer 重新部署（异步，不阻塞）
    /// 使用 CREATE_NO_WINDOW 标志，避免弹出任何窗口
    pub fn deploy(&self) -> Result<(), String> {
        let _g = self._deploy_lock.lock().map_err(|e| e.to_string())?;
        if !self.deployer_path.exists() {
            return Err(format!(
                "WeaselDeployer not found: {}",
                self.deployer_path.display()
            ));
        }
        log::info!("Triggering RIME redeploy via {}", self.deployer_path.display());
        // 延迟 500ms 再启动 deployer，避免与当前 IME 操作冲突
        let deployer = self.deployer_path.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(500));
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // CREATE_NO_WINDOW = 0x08000000，彻底隐藏窗口
                match std::process::Command::new(&deployer)
                    .arg("/deploy")
                    .creation_flags(0x08000000)
                    .spawn()
                {
                    Ok(_child) => log::info!("WeaselDeployer spawned (hidden)"),
                    Err(e) => log::error!("Failed to spawn WeaselDeployer: {}", e),
                }
            }
            #[cfg(not(windows))]
            {
                match std::process::Command::new(&deployer).arg("/deploy").spawn() {
                    Ok(_child) => log::info!("WeaselDeployer spawned"),
                    Err(e) => log::error!("Failed to spawn WeaselDeployer: {}", e),
                }
            }
        });
        Ok(())
    }
}

fn current_time_str() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 简易时间戳（部署器会自行刷新 modified_time，这里仅占位）
    format!("{}", secs)
}
