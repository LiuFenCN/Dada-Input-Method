//! 输入引擎封装
//! 提供高层 API 用于驱动 RIME 输入法

use crate::RimeEngine;
use crate::ffi::{RimeContext, RimeCandidate};
use crate::ai::{AiService, AiRerankRequest};
use std::sync::Arc;

/// 输入引擎配置
pub struct EngineConfig {
    pub shared_data_dir: String,
    pub user_data_dir: String,
}

impl Default for EngineConfig {
    fn default() -> Self {
        // 查找 weasel output/data 目录
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let shared_data_dir = {
            let candidate = format!("{}\\weasel\\output\\data", manifest_dir);
            if std::path::Path::new(&candidate).exists() {
                candidate
            } else {
                r"C:\Program Files\Rime\weasel-0.17.4\data".to_string()
            }
        };
        let user_data_dir = format!(
            "{}\\Rime",
            std::env::var("APPDATA").unwrap_or_else(|_| {
                format!("{}\\AppData\\Roaming",
                    std::env::var("USERPROFILE").unwrap_or_default())
            })
        );
        Self {
            shared_data_dir,
            user_data_dir,
        }
    }
}

/// 输入引擎
pub struct InputEngine {
    rime: RimeEngine,
    ai_service: Option<Arc<dyn AiService>>,
    config: EngineConfig,
    session_id: Option<i64>,
    /// 上次提交的文字（用于 AI 上下文）
    last_committed: String,
}

impl InputEngine {
    pub fn new(config: EngineConfig) -> Result<Self, String> {
        let rime = RimeEngine::new()?;
        
        Ok(Self {
            rime,
            ai_service: None,
            config,
            session_id: None,
            last_committed: String::new(),
        })
    }
    
    pub fn with_ai_service(mut self, ai_service: Arc<dyn AiService>) -> Self {
        self.ai_service = Some(ai_service);
        self
    }

    /// 获取 RIME 引擎引用
    pub fn rime(&self) -> &crate::RimeEngine {
        &self.rime
    }

    /// 获取当前会话 ID
    pub fn session_id(&self) -> Option<i64> {
        self.session_id
    }

    /// 公共候选词提取方法
    pub fn extract_candidates_pub(&self, ctx: &RimeContext) -> Vec<String> {
        self.extract_candidates(ctx)
    }
    
    pub fn initialize(&mut self) -> Result<(), String> {
        self.rime.initialize(&self.config.shared_data_dir, &self.config.user_data_dir)?;
        
        self.session_id = Some(self.rime.create_session());
        Ok(())
    }
    
    pub fn destroy(&mut self) {
        if let Some(sid) = self.session_id {
            self.rime.destroy_session(sid);
            self.session_id = None;
        }
    }
    
    /// 获取版本
    pub fn version(&self) -> String {
        self.rime.get_version()
    }
    
    /// 输入按键
    pub fn input_key(&mut self, keycode: i32) -> Result<InputResult, String> {
        let session_id = self.session_id.ok_or("Engine not initialized")?;
        
        let processed = self.rime.process_key(session_id, keycode, 0);
        
        if processed == 0 {
            return Ok(InputResult::default());
        }
        
        // 获取上下文
        let context = self.rime.get_context(session_id);
        let commit = self.rime.get_commit(session_id);
        
        // 如果有上屏文本，返回
        if let Some(commit) = commit {
            let text = unsafe {
                if commit.text.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(commit.text)
                        .to_string_lossy()
                        .to_string()
                }
            };

            if !text.is_empty() {
                // 记录提交的文字用于 AI 上下文
                self.last_committed = text.clone();
                return Ok(InputResult {
                    committed: true,
                    text,
                    candidates: vec![],
                });
            }
        }

        // 获取候选列表
        let candidates = if let Some(ctx) = context {
            self.extract_candidates(&ctx)
        } else {
            vec![]
        };

        // AI 重排序（如果配置了 AI 服务）
        let final_candidates = if let Some(ai_service) = &self.ai_service {
            let input = self.get_input_string();
            if !input.is_empty() && !candidates.is_empty() {
                let request = AiRerankRequest {
                    input,
                    candidates: candidates.clone(),
                    context: Some(self.last_committed.clone()),
                };
                match ai_service.rerank(&request) {
                    Ok(response) => response.reranked_candidates,
                    Err(e) => {
                        log::warn!("AI rerank failed: {}, using original order", e);
                        candidates // 降级：使用原始候选
                    }
                }
            } else {
                candidates
            }
        } else {
            candidates
        };
        
        Ok(InputResult {
            committed: false,
            text: String::new(),
            candidates: final_candidates,
        })
    }
    
    /// 获取输入字符串
    fn get_input_string(&self) -> String {
        let session_id = match self.session_id {
            Some(id) => id,
            None => return String::new(),
        };
        
        let api = self.rime.api();
        let ptr = unsafe { (api.get_input)(session_id) };
        if ptr.is_null() {
            return String::new();
        }
        
        unsafe {
            std::ffi::CStr::from_ptr(ptr)
                .to_string_lossy()
                .to_string()
        }
    }
    
    /// 从 RimeContext 提取候选
    fn extract_candidates(&self, ctx: &RimeContext) -> Vec<String> {
        let mut candidates = Vec::new();
        
        let menu = &ctx.menu;
        let count = menu.num_candidates as usize;
        
        for i in 0..count {
            let candidate = unsafe {
                let base = menu.candidates as *const RimeCandidate;
                if base.is_null() {
                    break;
                }
                &*base.add(i)
            };
            
            if !candidate.text.is_null() {
                let text = unsafe {
                    std::ffi::CStr::from_ptr(candidate.text)
                        .to_string_lossy()
                        .to_string()
                };
                if !text.is_empty() {
                    candidates.push(text);
                }
            }
        }
        
        candidates
    }
    
    /// 选择候选
    pub fn select_candidate(&mut self, index: usize) -> Result<(), String> {
        let session_id = self.session_id.ok_or("Engine not initialized")?;
        self.rime.select_candidate(session_id, index);
        Ok(())
    }
    
    /// 清空输入
    pub fn clear(&mut self) {
        if let Some(sid) = self.session_id {
            self.rime.clear_composition(sid);
        }
    }
}

impl Drop for InputEngine {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// 输入结果
#[derive(Debug, Default, Clone)]
pub struct InputResult {
    pub committed: bool,
    pub text: String,
    pub candidates: Vec<String>,
}
