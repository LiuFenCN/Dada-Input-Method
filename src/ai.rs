//! AI 推理服务模块
//! 支持本地 ONNX 推理、上下文统计重排、远程 HTTP 推理

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

/// AI 候选重排序请求
#[derive(Debug, Serialize, Deserialize)]
pub struct AiRerankRequest {
    pub input: String,
    pub candidates: Vec<String>,
    /// 上下文：之前已提交的文字
    pub context: Option<String>,
}

/// AI 候选重排序响应
#[derive(Debug, Serialize, Deserialize)]
pub struct AiRerankResponse {
    pub reranked_candidates: Vec<String>,
    pub scores: Vec<f64>,
    /// 排列映射：order[display_position] = original_index
    /// 例如 candidates=[A,B,C,D] 重排为 [C,A,B,D]，则 order=[2,0,1,3]
    /// 用于前端按显示顺序重排候选后，仍能反查 RIME 内部真实索引以正确上屏
    #[serde(default)]
    pub order: Vec<usize>,
}

/// AI 服务特性
pub trait AiService: Send + Sync {
    fn rerank(&self, request: &AiRerankRequest) -> Result<AiRerankResponse, String>;
    /// 记录用户选择的候选词（用于学习）
    fn learn(&self, _context: &str, _selected: &str) {}
}

/// 上下文感知 AI 重排服务
/// 基于 bigram 统计进行候选词重排，纯本地运行
pub struct ContextAiService {
    /// 词频统计 word -> count
    word_freq: Arc<Mutex<HashMap<String, u32>>>,
    /// Bigram 统计 prev_word -> (word -> count)
    bigram_freq: Arc<Mutex<HashMap<String, HashMap<String, u32>>>>,
    /// 数据文件路径
    data_path: PathBuf,
}

impl ContextAiService {
    /// 创建新的上下文 AI 服务
    pub fn new(data_dir: &str) -> Self {
        let data_path = PathBuf::from(data_dir).join("ai_stats.json");
        let service = Self {
            word_freq: Arc::new(Mutex::new(HashMap::new())),
            bigram_freq: Arc::new(Mutex::new(HashMap::new())),
            data_path,
        };
        service.load();
        service
    }

    /// 从文件加载统计数据
    fn load(&self) {
        let data = std::fs::read_to_string(&self.data_path).unwrap_or_default();
        if data.is_empty() {
            return;
        }
        #[derive(Deserialize)]
        struct StatsData {
            word_freq: HashMap<String, u32>,
            bigram_freq: HashMap<String, HashMap<String, u32>>,
        }
        if let Ok(stats) = serde_json::from_str::<StatsData>(&data) {
            let wf = self.word_freq.clone();
            let bf = self.bigram_freq.clone();
            if let Ok(mut wf_guard) = wf.try_lock() {
                *wf_guard = stats.word_freq;
            }
            if let Ok(mut bf_guard) = bf.try_lock() {
                *bf_guard = stats.bigram_freq;
            }
            log::info!("AI stats loaded from {}", self.data_path.display());
        }
    }

    /// 保存统计数据到文件
    pub async fn save(&self) {
        let wf = self.word_freq.lock().await;
        let bf = self.bigram_freq.lock().await;

        let data = serde_json::json!({
            "word_freq": *wf,
            "bigram_freq": *bf,
        });

        if let Ok(json) = serde_json::to_string_pretty(&data) {
            let _ = std::fs::write(&self.data_path, json);
            log::debug!("AI stats saved to {}", self.data_path.display());
        }
    }

    /// 获取 bigram 分数
    async fn bigram_score(&self, prev: &str, word: &str) -> f64 {
        let bf = self.bigram_freq.lock().await;
        if let Some(next_words) = bf.get(prev) {
            let count = next_words.get(word).copied().unwrap_or(0) as f64;
            let total: f64 = next_words.values().map(|v| *v as f64).sum::<f64>();
            if total > 0.0 {
                return count / total;
            }
        }
        0.0
    }

    /// 获取词频分数
    async fn word_freq_score(&self, word: &str) -> f64 {
        let wf = self.word_freq.lock().await;
        let count = wf.get(word).copied().unwrap_or(0) as f64;
        let total: f64 = wf.values().map(|v| *v as f64).sum::<f64>().max(1.0);
        count / total
    }
}

impl AiService for ContextAiService {
    fn rerank(&self, request: &AiRerankRequest) -> Result<AiRerankResponse, String> {
        let candidates = &request.candidates;
        if candidates.len() <= 1 {
            return Ok(AiRerankResponse {
                reranked_candidates: candidates.clone(),
                scores: vec![0.5f64; candidates.len()],
                order: (0..candidates.len()).collect(),
            });
        }

        // 获取上下文的最后一个词
        let prev_word = request.context.as_deref().unwrap_or("").to_string();

        // 使用 try_lock 避免在同步函数中 await
        let wf = self.word_freq.try_lock().map_err(|e| e.to_string())?;
        let bf = self.bigram_freq.try_lock().map_err(|e| e.to_string())?;

        // 计算每个候选词的分数，同时保留原始索引
        let mut scored: Vec<(usize, String, f64)> = candidates
            .iter()
            .enumerate()
            .map(|(idx, word)| {
                let mut score = 0.0;

                // Bigram 分数（上下文搭配度）权重 0.6
                if !prev_word.is_empty() {
                    if let Some(next_words) = bf.get(&prev_word) {
                        let bigram_count = next_words.get(word).copied().unwrap_or(0) as f64;
                        let bigram_total: f64 = next_words.values().map(|v| *v as f64).sum::<f64>();
                        if bigram_total > 0.0 {
                            score += 0.6 * (bigram_count / bigram_total);
                        }
                    }
                }

                // 词频分数（常用度）权重 0.3
                let word_count = wf.get(word).copied().unwrap_or(0) as f64;
                let word_total: f64 = wf.values().map(|v| *v as f64).sum::<f64>().max(1.0);
                score += 0.3 * (word_count / word_total);

                // 拼音匹配度权重 0.1（完全匹配拼音的候选词加分）
                if word.contains(&request.input) {
                    score += 0.1;
                }

                // 默认分数（保证非零）
                score += 0.01;

                (idx, word.clone(), score)
            })
            .collect();

        // 按分数降序排序（稳定排序：同分保持原始顺序）
        scored.sort_by(|a, b| {
            b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });

        let reranked_candidates: Vec<String> = scored.iter().map(|(_, w, _)| w.clone()).collect();
        let scores: Vec<f64> = scored.iter().map(|(_, _, s)| *s).collect();
        // order[display_position] = original_index
        let order: Vec<usize> = scored.iter().map(|(idx, _, _)| *idx).collect();

        Ok(AiRerankResponse {
            reranked_candidates,
            scores,
            order,
        })
    }

    fn learn(&self, context: &str, selected: &str) {
        // 使用 try_lock 在同步上下文中更新
        if let Ok(mut wf) = self.word_freq.try_lock() {
            *wf.entry(selected.to_string()).or_insert(0) += 1;
        }

        if !context.is_empty() {
            if let Ok(mut bf) = self.bigram_freq.try_lock() {
                let entry = bf.entry(context.to_string()).or_insert_with(HashMap::new);
                *entry.entry(selected.to_string()).or_insert(0) += 1;
            }
        }

        // 同步保存（用 try_lock 避免阻塞）
        let data_path = self.data_path.clone();
        if let (Ok(wf), Ok(bf)) = (self.word_freq.try_lock(), self.bigram_freq.try_lock()) {
            let data = serde_json::json!({
                "word_freq": *wf,
                "bigram_freq": *bf,
            });
            if let Ok(json) = serde_json::to_string_pretty(&data) {
                let _ = std::fs::write(&data_path, json);
            }
        }
    }
}

/// 本地 ONNX 推理服务（框架，需用户提供模型）
/// 当前为占位实现：未加载模型时返回原始顺序。
/// 待接入真实 ONNX 模型时，按 ort 2.0 正式 API 实现 load_model 与 rerank。
pub struct LocalAiService {
    model_path: Option<String>,
}

impl LocalAiService {
    pub fn new() -> Self {
        Self { model_path: None }
    }

    /// 加载 ONNX 模型（待实现：需 ort 2.0 正式 API + 具体模型）
    pub fn load_model(&mut self, path: &str) -> Result<(), String> {
        if !std::path::Path::new(path).exists() {
            return Err(format!("model file not found: {}", path));
        }
        // TODO: ort 2.0 正式 API 加载模型
        // 目前仅记录路径，rerank 走占位逻辑
        self.model_path = Some(path.to_string());
        log::warn!(
            "LocalAiService.load_model: ONNX 推理未实现，当前仅记录路径 {}",
            path
        );
        Ok(())
    }

    pub fn is_loaded(&self) -> bool {
        self.model_path.is_some()
    }
}

impl Default for LocalAiService {
    fn default() -> Self {
        Self::new()
    }
}

impl AiService for LocalAiService {
    fn rerank(&self, request: &AiRerankRequest) -> Result<AiRerankResponse, String> {
        // TODO: 实现 ONNX 推理
        // 需要根据具体模型实现 tokenizer 和推理逻辑
        let n = request.candidates.len();
        if self.model_path.is_none() {
            // 没有加载模型，返回原始顺序
            let scores = vec![0.5f64; n];
            return Ok(AiRerankResponse {
                reranked_candidates: request.candidates.clone(),
                scores,
                order: (0..n).collect(),
            });
        }

        // ONNX 推理逻辑（需要根据具体模型实现）
        let scores = vec![0.5f64; n];
        Ok(AiRerankResponse {
            reranked_candidates: request.candidates.clone(),
            scores,
            order: (0..n).collect(),
        })
    }
}

/// 远程 AI 推理服务（通过 HTTP 调用局域网设备）
pub struct RemoteAiService {
    endpoint: String,
    client: reqwest::Client,
}

impl RemoteAiService {
    pub fn new(endpoint: &str) -> Result<Self, String> {
        Ok(Self {
            endpoint: endpoint.to_string(),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(2))
                .build()
                .map_err(|e| format!("Failed to create HTTP client: {}", e))?,
        })
    }
}

impl AiService for RemoteAiService {
    fn rerank(&self, request: &AiRerankRequest) -> Result<AiRerankResponse, String> {
        // 远程推理需要异步，但 trait 是同步的
        // 这里使用 block_on 实现（在后台线程中调用）
        let client = self.client.clone();
        let endpoint = self.endpoint.clone();
        // request 是 &AiRerankRequest，`&T` 本身是 Copy，`async move` 直接捕获引用即可。
        // （原来是 `request.clone()`：对引用调用 clone 只复制引用、不复制数据，是 no-op。）

        let rt = tokio::runtime::Handle::try_current()
            .map_err(|e| format!("No runtime: {}", e))?;

        rt.block_on(async move {
            let resp = client
                .post(&endpoint)
                .json(&request)
                .send()
                .await
                .map_err(|e| format!("HTTP request failed: {}", e))?;

            let result: AiRerankResponse = resp
                .json()
                .await
                .map_err(|e| format!("Failed to parse response: {}", e))?;

            Ok(result)
        })
    }
}
