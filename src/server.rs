//! WebSocket API 服务器
//! 提供 IME 核心功能的本地 API（127.0.0.1）

use crate::engine::InputEngine;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::accept_async;

/// WebSocket 请求
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum WsRequest {
    /// 处理按键
    #[serde(rename = "process_key")]
    ProcessKey { keycode: i32 },

    /// 输入拼音字符串（模拟多个按键）
    #[serde(rename = "input")]
    Input { text: String },

    /// 获取当前候选列表
    #[serde(rename = "get_candidates")]
    GetCandidates,

    /// 选择候选词
    #[serde(rename = "select_candidate")]
    SelectCandidate { index: usize },

    /// 清空输入
    #[serde(rename = "clear")]
    Clear,

    /// 获取状态
    #[serde(rename = "get_status")]
    GetStatus,

    /// 获取版本
    #[serde(rename = "get_version")]
    GetVersion,

    /// 心跳
    #[serde(rename = "ping")]
    Ping,
}

/// WebSocket 响应
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WsResponse {
    /// 输入结果
    Result {
        committed: bool,
        text: String,
        candidates: Vec<String>,
        preedit: String,
    },
    /// 状态信息
    Status {
        schema_id: String,
        schema_name: String,
        is_composing: bool,
        is_ascii_mode: bool,
    },
    /// 版本信息
    Version {
        rime_version: String,
        core_version: String,
    },
    /// 错误
    Error { message: String },
    /// 心跳回复
    Pong,
}

/// 启动 WebSocket 服务器
pub async fn run_server(engine: Arc<Mutex<InputEngine>>, port: u16) -> Result<(), String> {
    let addr = format!("127.0.0.1:{}", port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("Failed to bind {}: {}", addr, e))?;

    log::info!("WebSocket server listening on ws://{}", addr);

    while let Ok((stream, addr)) = listener.accept().await {
        log::info!("Client connected: {}", addr);
        let engine = engine.clone();
        tokio::spawn(async move {
            match accept_async(stream).await {
                Ok(ws_stream) => handle_connection(ws_stream, engine).await,
                Err(e) => log::error!("WebSocket handshake failed: {}", e),
            }
        });
    }

    Ok(())
}

async fn handle_connection(
    ws_stream: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    engine: Arc<Mutex<InputEngine>>,
) {
    let (mut write, mut read) = ws_stream.split();

    while let Some(msg_result) = read.next().await {
        match msg_result {
            Ok(msg) => {
                if msg.is_text() || msg.is_binary() {
                    let text = msg.to_text().unwrap_or("");
                    let response = handle_request(text, &engine);
                    let json = serde_json::to_string(&response).unwrap_or_else(|_| {
                        r#"{"type":"Error","message":"Serialization failed"}"#.to_string()
                    });
                    if write.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
            }
            Err(e) => {
                log::error!("WebSocket error: {}", e);
                break;
            }
        }
    }

    log::info!("Client disconnected");
}

fn handle_request(text: &str, engine: &Arc<Mutex<InputEngine>>) -> WsResponse {
    let request: WsRequest = match serde_json::from_str(text) {
        Ok(req) => req,
        Err(e) => {
            return WsResponse::Error {
                message: format!("Invalid request: {}", e),
            }
        }
    };

    let mut engine = match engine.lock() {
        Ok(e) => e,
        Err(e) => {
            return WsResponse::Error {
                message: format!("Engine lock failed: {}", e),
            }
        }
    };

    match request {
        WsRequest::ProcessKey { keycode } => match engine.input_key(keycode) {
            Ok(result) => WsResponse::Result {
                committed: result.committed,
                text: result.text,
                candidates: result.candidates,
                preedit: String::new(),
            },
            Err(e) => WsResponse::Error {
                message: format!("process_key error: {}", e),
            },
        },

        WsRequest::Input { text } => {
            for ch in text.chars() {
                let keycode = ch as i32;
                if let Err(e) = engine.input_key(keycode) {
                    return WsResponse::Error {
                        message: format!("input error at '{}': {}", ch, e),
                    };
                }
            }
            // 返回最终候选列表
            let session_id = engine.session_id();
            if let Some(sid) = session_id {
                if let Some(ctx) = engine.rime().get_context(sid) {
                    let candidates = engine.extract_candidates_pub(&ctx);
                    let preedit = unsafe {
                        if ctx.composition.preedit.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(ctx.composition.preedit)
                                .to_string_lossy()
                                .to_string()
                        }
                    };
                    return WsResponse::Result {
                        committed: false,
                        text: String::new(),
                        candidates,
                        preedit,
                    };
                }
            }
            WsResponse::Result {
                committed: false,
                text: String::new(),
                candidates: vec![],
                preedit: String::new(),
            }
        }

        WsRequest::GetCandidates => {
            let session_id = engine.session_id();
            if let Some(sid) = session_id {
                if let Some(ctx) = engine.rime().get_context(sid) {
                    let candidates = engine.extract_candidates_pub(&ctx);
                    let preedit = unsafe {
                        if ctx.composition.preedit.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(ctx.composition.preedit)
                                .to_string_lossy()
                                .to_string()
                        }
                    };
                    return WsResponse::Result {
                        committed: false,
                        text: String::new(),
                        candidates,
                        preedit,
                    };
                }
            }
            WsResponse::Result {
                committed: false,
                text: String::new(),
                candidates: vec![],
                preedit: String::new(),
            }
        }

        WsRequest::SelectCandidate { index } => {
            match engine.select_candidate(index) {
                Ok(()) => {
                    // 选择后获取上屏文本
                    let session_id = engine.session_id();
                    if let Some(sid) = session_id {
                        if let Some(commit) = engine.rime().get_commit(sid) {
                            let text = unsafe {
                                if commit.text.is_null() {
                                    String::new()
                                } else {
                                    std::ffi::CStr::from_ptr(commit.text)
                                        .to_string_lossy()
                                        .to_string()
                                }
                            };
                            return WsResponse::Result {
                                committed: !text.is_empty(),
                                text,
                                candidates: vec![],
                                preedit: String::new(),
                            };
                        }
                    }
                    WsResponse::Result {
                        committed: false,
                        text: String::new(),
                        candidates: vec![],
                        preedit: String::new(),
                    }
                }
                Err(e) => WsResponse::Error {
                    message: format!("select_candidate error: {}", e),
                },
            }
        }

        WsRequest::Clear => {
            engine.clear();
            WsResponse::Result {
                committed: false,
                text: String::new(),
                candidates: vec![],
                preedit: String::new(),
            }
        }

        WsRequest::GetStatus => {
            let session_id = engine.session_id();
            let api = engine.rime().api();
            if let Some(sid) = session_id {
                let mut status = crate::ffi::RimeStatus::default();
                status.data_size = std::mem::size_of::<crate::ffi::RimeStatus>() as i32 - 4;
                if unsafe { (api.get_status)(sid, &mut status as *mut _) } != 0 {
                    let schema_id = unsafe {
                        if status.schema_id.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(status.schema_id)
                                .to_string_lossy()
                                .to_string()
                        }
                    };
                    let schema_name = unsafe {
                        if status.schema_name.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(status.schema_name)
                                .to_string_lossy()
                                .to_string()
                        }
                    };
                    let _ = unsafe { (api.free_status)(&mut status as *mut _) };
                    return WsResponse::Status {
                        schema_id,
                        schema_name,
                        is_composing: status.is_composing != 0,
                        is_ascii_mode: status.is_ascii_mode != 0,
                    };
                }
            }
            WsResponse::Error {
                message: "Failed to get status".into(),
            }
        }

        WsRequest::GetVersion => {
            let rime_version = engine.version();
            WsResponse::Version {
                rime_version,
                core_version: env!("CARGO_PKG_VERSION").to_string(),
            }
        }

        WsRequest::Ping => WsResponse::Pong,
    }
}
