//! 本地 HTTP 服务：同端口同时提供前端静态资源与 JSON API。
//! 前端用相对路径 fetch("/api/...")，连接确定性、可 curl 单独验证。

use serde::{Deserialize, Serialize};
use std::io::Cursor;
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::config;

/// 输入统计接口端口。与 `dada_engine` 的 `STATS_ADDR` 必须一致（5558）。
const STATS_PORT: u16 = 5558;

#[derive(rust_embed::RustEmbed)]
#[folder = "frontend/dist/"]
struct Assets;

#[derive(Serialize)]
struct Health {
    ok: bool,
    app: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct Resp<T> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// 写接口返回值：写入是否成功 + 部署/重启后端结果
#[derive(Serialize)]
struct WriteOut {
    deployed: bool,
    restarted: bool,
}

#[derive(Deserialize)]
struct AppearanceReq {
    page_size: Option<i32>,
    color_scheme: Option<String>,
    horizontal: Option<bool>,
    font_face: Option<String>,
    font_point: Option<i32>,
}

#[derive(Deserialize)]
struct CommentsReq {
    show: Option<bool>,
    comment_on_top: Option<bool>,
    comment_position: Option<i32>,
}

#[derive(Deserialize)]
struct ThemeReq {
    mode: Option<i32>,
    #[serde(default)]
    auto_switch: Option<bool>,
}

#[derive(Deserialize)]
struct BgStyleReq {
    bg_style: Option<i32>,
}

#[derive(Deserialize)]
struct GlassAlphaReq {
    glass_alpha: Option<i32>,
}

#[derive(Deserialize)]
struct SchemaReq {
    double_pinyin_scheme: Option<i32>,
    /// 【v382】0 全拼 / 1 双拼 / 2 五笔86（只切大类，不动双拼方案号）
    schema: Option<i32>,
}

#[derive(Deserialize)]
struct PhrasesReq {
    phrases: Vec<config::Phrase>,
}

#[derive(Deserialize)]
struct ExtraReq {
    enter_selects: Option<bool>,
    association: Option<bool>,
    fuzzy_bits: Option<u32>,
    trad_mode: Option<bool>,
    quick_translate: Option<bool>,
    english_candidate: Option<bool>,
    pinyin_in_candidate: Option<bool>,
    /// 【v387】中英之间自动补空格（默认关）
    cn_en_space: Option<bool>,
    custom_background: Option<String>,
    corner_image: Option<String>,
    corner_position: Option<i32>,
    sound_enabled: Option<bool>,
    sound_wav: Option<String>,
    keyviz_enabled: Option<bool>,
    theme_auto_switch: Option<bool>,
    day_scheme: Option<String>,
    night_scheme: Option<String>,
    location_lat: Option<String>,
    location_lng: Option<String>,
    game_mode: Option<bool>,
    game_process_list: Option<String>,
    sensitive_input_protect: Option<bool>,
    keyviz_position: Option<i32>,
    keyviz_duration_ms: Option<i32>,
    keyviz_opacity: Option<i32>,
    keyviz_font_size: Option<i32>,
    keyviz_bg: Option<i32>,
    keyviz_text: Option<i32>,
    keyviz_mouse_track: Option<i32>,
    keyviz_anim: Option<i32>,
    keyviz_filter: Option<i32>,
    keyviz_filter_mode: Option<i32>,
    keyviz_keycap: Option<i32>,
    keyviz_mouse_follow: Option<i32>,
    keyviz_indicator_size: Option<i32>,
    candidate_follow: Option<i32>,
    translate_src_lang: Option<String>,
    translate_tgt_lang: Option<String>,
    input_lang: Option<String>,
}

#[derive(Deserialize)]
struct ShortcutsReq {
    cn_en: Option<bool>,
    full_half: Option<bool>,
    punct: Option<bool>,
    page: Option<bool>,
    remember_window_mode: Option<bool>,
    backspace_undo_commit: Option<bool>,
}

#[derive(Deserialize)]
struct ClipboardReq {
    enabled: Option<bool>,
    port: Option<i32>,
    receive_dir: Option<String>,
}

#[derive(Deserialize)]
struct ColorSchemeReq {
    id: String,
    colors: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct NewColorSchemeReq {
    name: String,
    colors: std::collections::BTreeMap<String, String>,
}

/// 【v195】生僻字词库开关请求
#[derive(Deserialize)]
struct RareDictReq {
    enabled: bool,
}

#[derive(Deserialize)]
struct EnabledDictsReq {
    ids: String,
}

#[derive(Deserialize)]
struct CustomDictsReq {
    dicts: Vec<config::CustomDict>,
}

#[derive(Deserialize)]
struct DictEntryDeleteReq {
    browse_id: String,
    index: usize,
    /// 【v195】条目内容。新版前端会带上，用于**按内容删除**，
    /// 避免「快照索引错位」删错词、并保留 daemon 在快照之后新学的条目。
    /// 旧前端不带时回退按索引删除。
    #[serde(default)]
    mode: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    word: String,
}

#[derive(Deserialize)]
struct DictImportReq {
    name: String,
    content: String,
}

#[derive(Deserialize)]
struct DictRemoveReq {
    id: String,
}

#[derive(Deserialize)]
struct PairActionReq {
    action: String,
    addr: Option<String>,
    port: Option<i32>,
    code: Option<String>,
    device_id: Option<String>,
    name: Option<String>,
    master: Option<bool>,
    pairing: Option<bool>,
}

fn json_resp<T: Serialize>(status: u16, body: &T) -> Response<Cursor<Vec<u8>>> {
    let data = serde_json::to_vec(body).unwrap_or_default();
    Response::from_data(data)
        .with_status_code(StatusCode(status))
        .with_header(
            Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..])
                .unwrap(),
        )
}

fn mime_for(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".jpg") || path.ends_with(".jpeg") {
        "image/jpeg"
    } else if path.ends_with(".gif") {
        "image/gif"
    } else if path.ends_with(".woff2") {
        "font/woff2"
    } else if path.ends_with(".woff") {
        "font/woff"
    } else if path.ends_with(".ttf") {
        "font/ttf"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else {
        "application/octet-stream"
    }
}

fn serve_static(req: &Request) -> Option<Response<Cursor<Vec<u8>>>> {
    let raw = req.url();
    let path = raw.split('?').next().unwrap_or("/");
    let rel = if path == "/" || path.is_empty() {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    if rel.contains("..") {
        return None;
    }
    let file = Assets::get(rel)?;
    let mime = mime_for(rel);
    Some(
        Response::from_data(file.data.into_owned())
            .with_status_code(StatusCode(200))
            .with_header(Header::from_bytes(&b"Content-Type"[..], mime.as_bytes()).unwrap()),
    )
}

fn read_body(req: &mut Request, limit: usize) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut total = 0usize;
    loop {
        let n = req.as_reader().read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        total += n;
        if total > limit {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8(buf).ok()
}

fn ok_resp<T: Serialize>(data: T) -> Response<Cursor<Vec<u8>>> {
    json_resp(
        200,
        &Resp {
            ok: true,
            data: Some(data),
            error: None::<String>,
        },
    )
}

fn fail_resp(status: u16, msg: &str) -> Response<Cursor<Vec<u8>>> {
    json_resp(
        status,
        &Resp::<()> {
            ok: false,
            data: None,
            error: Some(msg.to_string()),
        },
    )
}

/// 写入类接口：写配置 → 触发部署/重启后端 → 返回结果
fn write_and_apply(ok: bool) -> Response<Cursor<Vec<u8>>> {
    if !ok {
        return fail_resp(200, "写入失败");
    }
    let deployed = config::deploy();
    let restarted = config::restart_server();
    ok_resp(WriteOut { deployed, restarted })
}

fn handle_api(req: &mut Request) -> Response<Cursor<Vec<u8>>> {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let query = url.split('?').nth(1).unwrap_or("").to_string();
    let method = req.method().clone();

    match (method, path.as_str()) {
        (Method::Get, "/api/health") => {
            ok_resp(Health {
                ok: true,
                app: "dada-ime-settings",
                version: "1.0.0-full",
            })
        }
        (Method::Get, "/api/geolocate") => {
            match config::geo_locate() {
                Some((lat, lng)) => ok_resp(serde_json::json!({"lat": lat, "lng": lng})),
                None => fail_resp(502, "定位失败，请检查网络"),
            }
        }
        (Method::Get, "/api/state") => ok_resp(config::state()),
        // ---- 输入统计（引擎 5558；引擎没起来时退回读落盘文件）----
        (Method::Get, "/api/stats") => {
            let resp = config::core_http(STATS_PORT, "GET", "/stats", "");
            let payload = if resp.is_empty() {
                // 历史数据不依赖进程：引擎被关闭/升级期间照样能看昨天的数
                std::fs::read_to_string(config::data_dir().join("input_stats.json")).ok()
            } else {
                Some(resp)
            };
            match payload.and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
                Some(v) => ok_resp(v),
                None => fail_resp(200, "暂无统计数据（输入法引擎未启动）"),
            }
        }
        (Method::Put, "/api/stats/enabled") => {
            let Some(b) = read_body(req, 1 << 16) else {
                return fail_resp(400, "JSON 解析失败");
            };
            let enabled = serde_json::from_str::<serde_json::Value>(&b)
                .ok()
                .and_then(|v| v.get("enabled").and_then(|x| x.as_bool()));
            let Some(enabled) = enabled else {
                return fail_resp(400, "缺少 enabled");
            };
            let resp = config::core_http(
                STATS_PORT,
                "POST",
                "/stats/enabled",
                &format!("{{\"enabled\":{enabled}}}"),
            );
            if resp.is_empty() {
                return fail_resp(200, "输入法引擎未启动，无法修改统计开关");
            }
            ok_resp(serde_json::json!({ "enabled": enabled }))
        }
        (Method::Post, "/api/stats/clear") => {
            let resp = config::core_http(STATS_PORT, "POST", "/stats/clear", "{}");
            if resp.is_empty() {
                // 引擎没跑：直接删文件，下次启动重新计数
                let path = config::data_dir().join("input_stats.json");
                let _ = std::fs::remove_file(&path);
            }
            ok_resp(serde_json::json!({ "cleared": true }))
        }
        (Method::Put, "/api/appearance") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<AppearanceReq>(&b).ok()) {
                Some(a) => {
                    let st = config::state();
                    let ps = a.page_size.unwrap_or(st.page_size);
                    let cs = a.color_scheme.unwrap_or(st.color_scheme);
                    let hz = a.horizontal.unwrap_or(st.horizontal);
                    let ff = a.font_face.unwrap_or(st.font_face);
                    let fp = a.font_point.unwrap_or(st.font_point);
                    write_and_apply(config::apply_appearance(ps, &cs, hz, &ff, fp))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/comments") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<CommentsReq>(&b).ok()) {
                Some(c) => {
                    let st = config::state();
                    write_and_apply(config::apply_comments(
                        c.show.unwrap_or(st.show_comments),
                        c.comment_on_top.unwrap_or(st.comment_on_top),
                        c.comment_position,
                    ))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/theme") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ThemeReq>(&b).ok()) {
                Some(t) => {
                    let _ = t.auto_switch.map(|a| config::apply_theme_auto_switch(a));
                    if config::apply_theme_mode(t.mode.unwrap_or(2)) {
                        ok_resp(WriteOut { deployed: false, restarted: false })
                    } else {
                        fail_resp(200, "写入失败")
                    }
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        // 【v293】主题 token：设置程序 UI 与候选窗共用同一份主题配置
        (Method::Get, "/api/theme") => ok_resp(config::theme_tokens()),
        // 【v293】玻璃浓度可编辑：候选窗和设置程序读的是同一个注册表值
        (Method::Put, "/api/glassalpha") => {
            let body = read_body(req, 1 << 12);
            match body.and_then(|b| serde_json::from_str::<GlassAlphaReq>(&b).ok()) {
                Some(x) => {
                    if config::apply_glass_alpha(x.glass_alpha.unwrap_or(210)) {
                        ok_resp(WriteOut { deployed: false, restarted: false })
                    } else {
                        fail_resp(200, "写入失败")
                    }
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/bgstyle") => {
            let body = read_body(req, 1 << 12);
            match body.and_then(|b| serde_json::from_str::<BgStyleReq>(&b).ok()) {
                Some(x) => {
                    if config::apply_bg_style(x.bg_style.unwrap_or(0)) {
                        ok_resp(WriteOut { deployed: false, restarted: false })
                    } else {
                        fail_resp(200, "写入失败")
                    }
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/schema") => {
            let body = read_body(req, 1 << 12);
            match body.and_then(|b| serde_json::from_str::<SchemaReq>(&b).ok()) {
                Some(x) => {
                    // 【v400】写注册表后立刻通知引擎切方案（不等下一次 ReloadConfig/重启），
                    // 语言栏右键与设置页共用同一份注册表状态。
                    let (r, target) = if let Some(m) = x.schema {
                        let t = match m { 1 => 1u8, 2 => 2u8, _ => 0u8 };
                        (config::apply_schema_mode(m), t)
                    } else {
                        let v = x.double_pinyin_scheme.unwrap_or(0);
                        (config::apply_double_pinyin_scheme(v), if v < 0 { 0u8 } else { 1u8 })
                    };
                    if r {
                        let _ = config::engine_set_schema(target);
                    }
                    write_and_apply(r)
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        // 【v400】轻量方案状态：设置页轮询它做实时同步（语言栏右键/托盘切方案后不用重开设置）
        (Method::Get, "/api/schema_state") => ok_resp(serde_json::json!({
            "schema": config::schema_mode(),
            "double_pinyin_scheme": config::double_pinyin_scheme(),
        })),
        (Method::Put, "/api/phrases") => {
            let body = read_body(req, 1 << 20);
            match body.and_then(|b| serde_json::from_str::<PhrasesReq>(&b).ok()) {
                Some(p) => write_and_apply(config::apply_custom_phrases(&p.phrases)),
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/extra") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ExtraReq>(&b).ok()) {
                Some(x) => {
                    let st = config::state();
                    write_and_apply(config::apply_extra(
                        x.enter_selects.unwrap_or(st.enter_selects),
                        x.association.unwrap_or(st.association),
                        x.fuzzy_bits.unwrap_or(st.fuzzy_bits),
                        x.trad_mode.unwrap_or(st.trad_mode),
                        x.quick_translate.unwrap_or(st.quick_translate),
                        x.english_candidate.unwrap_or(st.english_candidate),
                        x.pinyin_in_candidate.unwrap_or(st.pinyin_in_candidate),
                        x.cn_en_space.unwrap_or(st.cn_en_space),
                        x.custom_background
                            .as_deref()
                            .unwrap_or(&st.custom_background),
                        x.corner_image.as_deref().unwrap_or(&st.corner_image),
                        x.corner_position.unwrap_or(st.corner_position),
                        x.sound_enabled.unwrap_or(st.sound_enabled),
                        x.sound_wav.as_deref().unwrap_or(&st.sound_wav),
                        x.keyviz_enabled.unwrap_or(st.keyviz_enabled),
                        x.theme_auto_switch.unwrap_or(st.theme_auto_switch),
                        x.day_scheme.as_deref().unwrap_or(&st.day_scheme),
                        x.night_scheme.as_deref().unwrap_or(&st.night_scheme),
                        x.location_lat.as_deref().unwrap_or(&st.location_lat),
                        x.location_lng.as_deref().unwrap_or(&st.location_lng),
                        x.game_mode.unwrap_or(st.game_mode),
                        x.game_process_list
                            .as_deref()
                            .unwrap_or(&st.game_process_list),
                        x.sensitive_input_protect
                            .unwrap_or(st.sensitive_input_protect),
                    ));
                    if let Some(cf) = x.candidate_follow {
                        config::apply_candidate_follow(cf);
                    }
                    config::apply_translate_langs(
                        x.translate_src_lang.as_deref().unwrap_or(&st.translate_src_lang),
                        x.translate_tgt_lang.as_deref().unwrap_or(&st.translate_tgt_lang),
                    );
                    if let Some(il) = x.input_lang.as_deref() {
                        config::apply_input_lang(il);
                    }
                    ok_resp(serde_json::json!({"ok": true}))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/keyviz") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ExtraReq>(&b).ok()) {
                Some(x) => {
                    let st = config::state();
                    let cfg = config::KeyvizConfig {
                        enabled: x.keyviz_enabled.unwrap_or(st.keyviz_enabled),
                        position: x.keyviz_position.unwrap_or(st.keyviz_position),
                        duration_ms: x.keyviz_duration_ms.unwrap_or(st.keyviz_duration_ms),
                        opacity: x.keyviz_opacity.unwrap_or(st.keyviz_opacity),
                        font_size: x.keyviz_font_size.unwrap_or(st.keyviz_font_size),
                        bg: x.keyviz_bg.unwrap_or(st.keyviz_bg),
                        text: x.keyviz_text.unwrap_or(st.keyviz_text),
                        mouse_track: x
                            .keyviz_mouse_track
                            .unwrap_or(st.keyviz_mouse_track),
                        anim: x.keyviz_anim.unwrap_or(st.keyviz_anim),
                        filter: x.keyviz_filter.unwrap_or(st.keyviz_filter),
                        filter_mode: x.keyviz_filter_mode.unwrap_or(st.keyviz_filter_mode),
                        keycap: x.keyviz_keycap.unwrap_or(st.keyviz_keycap),
                        mouse_follow: x
                            .keyviz_mouse_follow
                            .unwrap_or(st.keyviz_mouse_follow),
                        indicator_size: x
                            .keyviz_indicator_size
                            .unwrap_or(st.keyviz_indicator_size),
                    };
                    write_and_apply(config::save_keyviz(&cfg))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/shortcuts") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ShortcutsReq>(&b).ok()) {
                Some(s) => {
                    let st = config::state();
                    write_and_apply(config::apply_shortcuts(
                        s.cn_en.unwrap_or(st.shortcut_cn_en),
                        s.full_half.unwrap_or(st.shortcut_full_half),
                        s.punct.unwrap_or(st.shortcut_punct),
                        s.page.unwrap_or(st.shortcut_page),
                        s.remember_window_mode.unwrap_or(st.remember_window_mode),
                        s.backspace_undo_commit
                            .unwrap_or(st.backspace_undo_commit),
                    ))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/clipboard") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ClipboardReq>(&b).ok()) {
                Some(c) => {
                    let st = config::state();
                    write_and_apply(config::apply_clipboard(
                        c.enabled.unwrap_or(st.clipboard_enabled),
                        c.port.unwrap_or(st.clipboard_port),
                        c.receive_dir
                            .as_deref()
                            .unwrap_or(&st.clipboard_receive_dir),
                    ))
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        // ---- 配色方案 ----
        (Method::Get, "/api/fonts") => ok_resp(config::installed_fonts()),
        (Method::Get, "/api/schemes") => ok_resp(config::color_scheme_data()),
        (Method::Put, "/api/schemes") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<ColorSchemeReq>(&b).ok()) {
                Some(s) => {
                    if config::save_color_scheme(&s.id, &s.colors) {
                        // 保存后触发重新部署，让候选窗立即使用新配色
                        ok_resp(WriteOut {
                            deployed: config::deploy(),
                            restarted: config::restart_server(),
                        })
                    } else {
                        fail_resp(200, "配色方案不存在或写入失败")
                    }
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Post, "/api/schemes") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<NewColorSchemeReq>(&b).ok()) {
                Some(s) => match config::create_color_scheme(&s.name, &s.colors) {
                    Some(id) => ok_resp(serde_json::json!({ "id": id })),
                    None => fail_resp(200, "配色名称不能为空或写入失败"),
                },
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        // ---- 词库管理 ----
        (Method::Get, "/api/dict/browse") => {
            let browse_id = query
                .split('&')
                .find(|q| q.starts_with("browse_id="))
                .map(|q| q[10..].to_string())
                .unwrap_or_default();
            ok_resp(config::browse_dict(&browse_id))
        }
        (Method::Post, "/api/dict/entry_delete") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<DictEntryDeleteReq>(&b).ok()) {
                Some(d) => {
                    if d.browse_id.is_empty() {
                        // 【v195】按内容定位；旧前端只给索引时，按**当前文件**解析出内容
                        //（索引本身不可信：快照之后 daemon 可能又学了词）。
                        let target = if !d.mode.is_empty()
                            && !d.key.is_empty()
                            && !d.word.is_empty()
                        {
                            Some((d.mode.clone(), d.key.clone(), d.word.clone()))
                        } else {
                            let entries = config::user_dict_entries();
                            entries
                                .get(d.index)
                                .cloned()
                                .map(|e| (e.mode, e.key, e.word))
                        };
                        let Some((mode, key, word)) = target else {
                            return fail_resp(200, "词条不存在");
                        };
                        // 【#30】先命令**在跑的**引擎删（它内存里有唯一一份 user_dict，
                        // 删完自己落盘）。旧做法是 stop_engine → 改文件 → start_engine，
                        // 但引擎由 LocalSystem 的 DadaIME_GuardSvc 拉起，杀不掉 ⇒
                        // 内存态下次 flush 就把词写回来了。引擎没在跑时才直接改文件
                        //（那时内存里没有词库，改文件就是正确口径）。
                        let ok = match config::engine_delete_user_dict_entry(&mode, &key, &word) {
                            Some(ok) => ok,
                            None => config::delete_user_dict_entry(&mode, &key, &word),
                        };
                        write_and_apply(ok)
                    } else {
                        match config::delete_custom_dict_entry(&d.browse_id, d.index) {
                            Ok(()) => write_and_apply(true),
                            Err(e) => fail_resp(200, &e),
                        }
                    }
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Post, "/api/dict/clear") => {
            // 清空自学习词库。【#30】同 entry_delete：优先让引擎自己清（内存 + 磁盘），
            // 连不上引擎才写空文件。
            let ok = match config::engine_clear_user_dict() {
                Some(ok) => ok,
                None => config::write_user_dict_entries(&[]),
            };
            write_and_apply(ok)
        }
        (Method::Post, "/api/dict/compact") => {
            // 【v399】合并重复词条：必须由引擎在内存态完成（要借用词典做读音对齐），
            // 再统一落盘；连不上引擎就明确报错，避免只改文件后被内存态覆盖。
            match config::engine_compact_user_dict() {
                Some(ok) => write_and_apply(ok),
                None => fail_resp(503, "引擎未运行，暂时无法合并词库"),
            }
        }
        (Method::Post, "/api/dict/import") => {
            let body = read_body(req, 1 << 24);
            match body.and_then(|b| serde_json::from_str::<DictImportReq>(&b).ok()) {
                Some(d) => match config::add_custom_dict(&d.name, &d.content) {
                    Ok(_) => write_and_apply(true),
                    Err(e) => fail_resp(200, &e),
                },
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Post, "/api/dict/remove") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<DictRemoveReq>(&b).ok()) {
                Some(d) => write_and_apply(config::remove_custom_dict(&d.id)),
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/dict/rare") => {
            // 【v195】切换生僻字词库（core_rare.dict）。
            // daemon 只在**启动时**读注册表 LoadRareDict（src/bin/dada_engine.rs），
            // 所以这里必须重启引擎，否则用户点了开关但行为不变。
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<RareDictReq>(&b).ok()) {
                Some(d) => {
                    let ok = config::set_rare_dict(d.enabled);
                    if ok {
                        let _ = config::stop_engine();
                        let _ = config::start_engine();
                    }
                    write_and_apply(ok)
                }
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/dict/enabled") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<EnabledDictsReq>(&b).ok()) {
                Some(d) => write_and_apply(config::apply_enabled_dicts(&d.ids)),
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        (Method::Put, "/api/dict/custom") => {
            let body = read_body(req, 1 << 16);
            match body.and_then(|b| serde_json::from_str::<CustomDictsReq>(&b).ok()) {
                Some(d) => write_and_apply(config::apply_custom_dicts(&d.dicts)),
                None => fail_resp(400, "JSON 解析失败"),
            }
        }
        // ---- 设备配对（代理 ime-core /sync/*）----
        (Method::Get, "/api/pair/status") => {
            let port = config::clipboard_port() as u16;
            let resp = config::core_http(port, "GET", "/sync/status", "");
            if resp.is_empty() {
                return fail_resp(200, "无法连接同步服务，请确认 dada_sync 正在运行");
            }
            match serde_json::from_str::<serde_json::Value>(&resp) {
                Ok(v) => ok_resp(v),
                Err(_) => fail_resp(200, "同步服务返回异常"),
            }
        }
        (Method::Post, "/api/pair/action") => {
            let body = read_body(req, 1 << 16);
            let Some(b) = body else {
                return fail_resp(400, "JSON 解析失败");
            };
            let Some(a) = serde_json::from_str::<PairActionReq>(&b).ok() else {
                return fail_resp(400, "JSON 解析失败");
            };
            let port = config::clipboard_port() as u16;
            let resp = match a.action.as_str() {
                "pair_to" => {
                    let addr = a.addr.unwrap_or_default();
                    let p = a.port.unwrap_or(9877);
                    let code = a.code.unwrap_or_default();
                    let body = format!(
                        "{{\"addr\":\"{}\",\"port\":{},\"code\":\"{}\"}}",
                        esc_json(&addr),
                        p,
                        esc_json(&code)
                    );
                    config::core_http(port, "POST", "/sync/pair_to", &body)
                }
                "pair_accept" => {
                    let id = a.device_id.unwrap_or_default();
                    config::core_http(
                        port,
                        "POST",
                        "/sync/pair_accept",
                        &format!("{{\"device_id\":\"{}\"}}", esc_json(&id)),
                    )
                }
                "pair_reject" => {
                    let id = a.device_id.unwrap_or_default();
                    config::core_http(
                        port,
                        "POST",
                        "/sync/pair_reject",
                        &format!("{{\"device_id\":\"{}\"}}", esc_json(&id)),
                    )
                }
                "reset_code" => config::core_http(port, "POST", "/sync/reset_pairing_code", "{}"),
                "toggle_mode" => {
                    if a.pairing.unwrap_or(false) {
                        config::core_http(port, "POST", "/sync/pair_request", r#"{"code":""}"#)
                    } else {
                        config::core_http(port, "POST", "/sync/pair_with_own", "{}")
                    }
                }
                "remove_paired" => {
                    let id = a.device_id.unwrap_or_default();
                    config::core_http(
                        port,
                        "POST",
                        "/sync/remove_paired",
                        &format!("{{\"device_id\":\"{}\"}}", esc_json(&id)),
                    )
                }
                "set_name" => {
                    let name = a.name.unwrap_or_default();
                    config::core_http(
                        port,
                        "POST",
                        "/sync/set_name",
                        &format!("{{\"name\":\"{}\"}}", esc_json(&name)),
                    )
                }
                "set_master" => {
                    let m = a.master.unwrap_or(false);
                    config::core_http(
                        port,
                        "POST",
                        "/sync/set_master",
                        &format!("{{\"master\":{}}}", m),
                    )
                }
                _ => String::new(),
            };
            if resp.is_empty() {
                return fail_resp(200, "无法连接同步服务，请确认 dada_sync 正在运行");
            }
            match serde_json::from_str::<serde_json::Value>(&resp) {
                Ok(v) => ok_resp(v),
                Err(_) => fail_resp(200, "同步服务返回异常"),
            }
        }
        // ---- 密码保险箱（代理 ime-core /vault/*）----
        (Method::Get, "/api/vault/status") => proxy_vault(req, "GET", "/vault/status"),
        (Method::Post, "/api/vault/create") => proxy_vault(req, "POST", "/vault/create"),
        (Method::Post, "/api/vault/unlock") => proxy_vault(req, "POST", "/vault/unlock"),
        (Method::Post, "/api/vault/lock") => proxy_vault(req, "POST", "/vault/lock"),
        (Method::Get, "/api/vault/entries") => proxy_vault(req, "GET", "/vault/entries"),
        (Method::Get, "/api/vault/entry") => {
            // 浏览器 fetch 禁止 GET 带 body（会直接抛 TypeError），所以参数走 query：
            // group_path 是 JSON 数组字符串，title 是条目名。这里重新序列化一次，
            // 保证转给 ime-core 的 body 一定是合法 JSON。
            let gp = query_param(&query, "group_path")
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .unwrap_or_else(|| serde_json::json!([]));
            let gp = serde_json::to_string(&gp).unwrap_or_else(|_| "[]".to_string());
            let title = query_param(&query, "title").unwrap_or_default();
            let body = format!(
                "{{\"group_path\":{},\"title\":\"{}\"}}",
                gp,
                esc_json(&title)
            );
            proxy_vault_raw("GET", "/vault/entry", &body)
        }
        (Method::Post, "/api/vault/entry") => proxy_vault(req, "POST", "/vault/entry"),
        (Method::Put, "/api/vault/entry") => proxy_vault(req, "PUT", "/vault/entry"),
        (Method::Delete, "/api/vault/entry") => proxy_vault(req, "DELETE", "/vault/entry"),
        (Method::Get, "/api/vault/groups") => proxy_vault(req, "GET", "/vault/groups"),
        (Method::Post, "/api/vault/group") => proxy_vault(req, "POST", "/vault/group"),
        (Method::Delete, "/api/vault/group") => proxy_vault(req, "DELETE", "/vault/group"),
        (Method::Post, "/api/vault/save") => proxy_vault(req, "POST", "/vault/save"),
        // ---- 数字身份（DAA）联动：保险箱条目与 DAA 加密库互导 ----
        (Method::Get, "/api/vault/daa/status") => proxy_vault(req, "GET", "/vault/daa/status"),
        (Method::Post, "/api/vault/daa/export") => proxy_vault(req, "POST", "/vault/daa/export"),
        (Method::Post, "/api/vault/daa/import") => proxy_vault(req, "POST", "/vault/daa/import"),
        (Method::Post, "/api/vault/daa/request") => proxy_vault_long(req, "POST", "/vault/daa/request"),
        (Method::Post, "/api/clipboard/sensitive") => proxy_vault(req, "POST", "/clipboard/sensitive"),
        (Method::Post, "/api/clipboard/clear") => proxy_vault(req, "POST", "/clipboard/clear"),
        _ => {
            if path.starts_with("/api/") {
                fail_resp(404, "接口不存在")
            } else {
                serve_static(req).unwrap_or_else(|| {
                    Response::from_data(Vec::new()).with_status_code(StatusCode(404))
                })
            }
        }
    }
}

/// 代理密码保险箱请求到 ime-core（透传 body，转换响应为前端 {ok,data|error} 格式）
fn proxy_vault(req: &mut Request, method: &str, path: &str) -> Response<Cursor<Vec<u8>>> {
    let body = read_body(req, 1 << 20).unwrap_or_default();
    proxy_vault_raw(method, path, &body)
}

/// DAA 授权请求会一直挂到用户点“允许”，不能套 3 秒的普通超时。
fn proxy_vault_long(req: &mut Request, method: &str, path: &str) -> Response<Cursor<Vec<u8>>> {
    let body = read_body(req, 1 << 20).unwrap_or_default();
    let port = config::clipboard_port() as u16;
    let resp = config::core_http_long(port, method, path, &body);
    if resp.is_empty() {
        return fail_resp(200, "无法连接 ime-core，请确认输入法已启动");
    }
    match serde_json::from_str::<serde_json::Value>(&resp) {
        Ok(v) => {
            if let Some(e) = v.get("error") {
                fail_resp(200, e.as_str().unwrap_or("操作失败"))
            } else {
                ok_resp(v)
            }
        }
        Err(_) => fail_resp(200, "ime-core 返回异常"),
    }
}

/// 同上，但 body 由调用方给出（GET 请求没有 body，参数要从 query 转出来）
fn proxy_vault_raw(method: &str, path: &str, body: &str) -> Response<Cursor<Vec<u8>>> {
    let port = config::clipboard_port() as u16;
    let resp = config::core_http(port, method, path, body);
    if resp.is_empty() {
        return fail_resp(200, "无法连接 ime-core，请确认输入法已启动");
    }
    match serde_json::from_str::<serde_json::Value>(&resp) {
        Ok(v) => {
            if let Some(e) = v.get("error") {
                let msg = e.as_str().unwrap_or("操作失败").to_string();
                fail_resp(200, &msg)
            } else {
                ok_resp(v)
            }
        }
        Err(_) => fail_resp(200, "ime-core 返回异常"),
    }
}

/// 百分比解码（按 UTF-8 解码，`+` 视作空格）。query 里的分组名/标题是中文，
/// 浏览器会先 encodeURIComponent，转发给 ime-core 之前必须还原成原文。
fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push((h << 4) | l);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// 从 query string 取单个参数（已解码）
fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            Some(url_decode(v))
        } else {
            None
        }
    })
}

/// JSON 字符串转义（设备名/配对码等只含常见字符，简单转义即可）
fn esc_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

/// 启动 HTTP 服务，返回实际绑定端口（port=0 时随机端口）
pub fn start_with_port(requested: u16) -> u16 {
    let addr = format!("127.0.0.1:{requested}");
    let server = Server::http(addr.as_str()).expect("无法绑定本地端口");
    let port = match server.server_addr() {
        tiny_http::ListenAddr::IP(addr) => addr.port(),
    };
    thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let method = req.method().clone();
            let is_api = req.url().starts_with("/api/");
            if is_api {
                let resp = handle_api(&mut req);
                let _ = req.respond(resp);
            } else {
                if method == Method::Post {
                    let r = Response::from_data(Vec::new()).with_status_code(StatusCode(404));
                    let _ = req.respond(r);
                    continue;
                }
                let resp = serve_static(&req).unwrap_or_else(|| {
                    Response::from_data(Vec::new()).with_status_code(StatusCode(404))
                });
                let _ = req.respond(resp);
            }
        }
    });
    port
}
