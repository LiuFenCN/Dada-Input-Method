//! PC 端 P1：4.5MB 纯 Rust 句子语言模型重排器（chinese-ime-lm 0.2，Apache-2.0）与选择轨迹日志。
//!
//! 与自学习词库的关系（串联而非替代）：
//!   1. 自学习词库（user_dict）负责「这个人习惯怎么写」——本模块把已学词首选视为可信命中，
//!      不让通用语言模型推翻个人化学习；
//!   2. chinese-ime-lm 负责「在当前上文语境下哪种组合更通顺」——只有引擎首选不是可信词典/已学命中、
//!      且至少有两个候选覆盖整个按键时才由 `best_where` 把更优项提到首位；
//!   3. 选择轨迹 `selection_trace.jsonl` 记录按键码、候选序列、选中下标、上屏文本与上文，
//!      为后续误选负反馈与离线评估提供数据（与安卓 P0 轨迹同格式语义）。
//!
//! 许可证与署名：crate 与 `sentence-model.safetensors` 权重均为 Apache-2.0；训练语料署名
//! 已随 `models/lm/NOTICE.chinese-ime-lm.txt` 与权重 `__metadata__` 内嵌 attribution 一同保留。

use chinese_ime_lm::{CandidateFacts, Reranker, SentenceModel};
use std::io::Write;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, OnceLock};

pub fn lm_enabled() -> bool {
    std::env::var("DADA_LM_DISABLE").map(|v| v != "1").unwrap_or(true)
}

fn model_path_candidates() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Ok(p) = std::env::var("DADA_LM_MODEL") {
        paths.push(std::path::PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            paths.push(dir.join("models").join("lm").join("sentence-model.safetensors"));
            paths.push(dir.join("data").join("lm").join("sentence-model.safetensors"));
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        paths.push(
            std::path::PathBuf::from(appdata)
                .join("DadaIME")
                .join("models")
                .join("sentence-model.safetensors"),
        );
    }
    // 开发/单测环境：仓库内 models/lm/sentence-model.safetensors
    paths.push(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("models")
            .join("lm")
            .join("sentence-model.safetensors"),
    );
    paths
}

/// 全进程共享一份只读模型权重（约 4.5MB），各 DesktopSession 持有自己的 Reranker（带前缀缓存）。
///
/// 注意不能把「没找到」缓存成 None：安卓端模型路径由 `lmSetModelPath` 在进程启动后
/// 才通过环境变量 `DADA_LM_MODEL` 传入，若首键输入早于该调用，会把失败永久缓存住。
pub fn shared_model() -> Option<Arc<SentenceModel>> {
    static MODEL: OnceLock<Arc<SentenceModel>> = OnceLock::new();
    if let Some(m) = MODEL.get() {
        return Some(m.clone());
    }
    if !lm_enabled() {
        return None;
    }
    for p in model_path_candidates() {
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        match SentenceModel::load(&bytes) {
            Ok(m) => {
                log::info!(
                    "[LM] loaded sentence model {} (license={}, context={})",
                    p.display(),
                    m.license(),
                    m.context_length()
                );
                let arc = Arc::new(m);
                let _ = MODEL.set(arc.clone());
                return Some(arc);
            }
            Err(e) => {
                log::warn!("[LM] model parse failed {}: {:?}", p.display(), e);
            }
        }
    }
    None
}

/// 给一组候选整句打分（逐字平均对数概率，越大越通顺）。
/// 模型尚未就绪（安卓首键早于 lmSetModelPath、或桌面未找到权重）返回 None，
/// 调用方保持引擎原顺序，不影响正常输入。
pub fn score_sentences(context: &str, candidates: &[&str]) -> Option<Vec<f32>> {
    if candidates.is_empty() {
        return None;
    }
    let model = shared_model()?;
    Some(model.score(context, candidates))
}

pub fn new_reranker() -> Option<Reranker> {
    shared_model().map(Reranker::new)
}

pub fn promote_best(
    reranker: &mut Reranker,
    context: &str,
    texts: &[&str],
    answers_key: &[bool],
    trusted_hit: &[bool],
) -> Option<usize> {
    reranker.best_where(context, texts, |i| CandidateFacts {
        answers_key: answers_key.get(i).copied().unwrap_or(false),
        trusted_dictionary_hit: trusted_hit.get(i).copied().unwrap_or(false),
    })
}

fn trace_path() -> std::path::PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return std::path::PathBuf::from(appdata)
            .join("DadaIME")
            .join("selection_trace.jsonl");
    }
    std::env::temp_dir().join("dada_selection_trace.jsonl")
}

fn trace_sender() -> &'static Option<SyncSender<String>> {
    static TX: OnceLock<Option<SyncSender<String>>> = OnceLock::new();
    TX.get_or_init(|| {
        let path = trace_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // 单文件上限 8MB：超过则滚动为 .old（只留一份历史），避免长期占盘
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta.len() > 8 * 1024 * 1024 {
                let old = path.with_extension("jsonl.old");
                let _ = std::fs::rename(&path, &old);
            }
        }
        let (tx, rx) = sync_channel::<String>(1024);
        std::thread::Builder::new()
            .name("dada-sel-trace".into())
            .spawn(move || {
                use std::io::BufWriter;
                let file = std::fs::OpenOptions::new().create(true).append(true).open(&path);
                let Ok(f) = file else {
                    return;
                };
                let mut w = BufWriter::new(f);
                let mut since_flush = 0usize;
                while let Ok(first) = rx.recv() {
                    let _ = w.write_all(first.as_bytes());
                    let _ = w.write_all(b"\n");
                    since_flush += 1;
                    while let Ok(more) = rx.try_recv() {
                        let _ = w.write_all(more.as_bytes());
                        let _ = w.write_all(b"\n");
                        since_flush += 1;
                        if since_flush >= 64 {
                            break;
                        }
                    }
                    if since_flush >= 1 {
                        let _ = w.flush();
                        since_flush = 0;
                    }
                }
            })
            .ok()?;
        Some(tx)
    })
}

/// 非阻塞写一条选择轨迹：队列满直接丢弃，绝不卡住打字主路径。
pub fn trace_event(mut v: serde_json::Value) {
    if let Some(tx) = trace_sender() {
        if let Some(obj) = v.as_object_mut() {
            if !obj.contains_key("ts") {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                obj.insert("ts".to_string(), serde_json::json!(now));
            }
        }
        if let Ok(s) = serde_json::to_string(&v) {
            let _ = tx.try_send(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_model_loads_and_scores_with_context() {
        std::env::remove_var("DADA_LM_DISABLE");
        let model = shared_model().expect("models/lm/sentence-model.safetensors 应可加载");
        assert!(!model.license().is_empty(), "权重应带许可证元数据");
        println!("license={} attribution_len={}", model.license(), model.attribution().len());
        let mut rr = Reranker::new(model);
        // 两个候选都覆盖整个按键 answers_key=true，首选不是可信词典命中 trusted=false：
        // 在不同上文里模型应能给出分数（并且调用本身完成、耗时在毫秒级）。
        let texts = ["的", "地", "得"];
        let answers = [true, true, true];
        let trusted = [false, false, false];
        let t0 = std::time::Instant::now();
        let a = promote_best(&mut rr, "他高兴", &texts, &answers, &trusted);
        let t1 = std::time::Instant::now();
        let b = promote_best(&mut rr, "土地", &texts, &answers, &trusted);
        let t2 = std::time::Instant::now();
        println!("ctx1 promote={:?} ({} us), ctx2 promote={:?} ({} us)", a, (t1 - t0).as_micros(), b, (t2 - t1).as_micros());
        // 已学/可信词典命中在首位时不改首位
        let keep = promote_best(&mut rr, "他高兴", &texts, &answers, &[true, false, false]);
        assert_eq!(keep, None);
    }
}

