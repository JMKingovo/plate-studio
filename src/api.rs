//! 本机 HTTP API + WebSocket，供其他 AI / 脚本连接

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use anyhow::Context;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use chrono::Local;
use rand::rngs::StdRng;
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use tracing::{error, info};

use crate::generator::{PlateGenerator, COLOR_OPTIONS};
use crate::plate_number::{self, infer_bg_color};
use crate::state::{AppState, PlateRecord};

#[derive(Clone)]
pub(crate) struct ApiCtx {
    state: AppState,
    generator: Arc<PlateGenerator>,
}

#[derive(Deserialize)]
pub struct GenerateRequest {
    pub plate: Option<String>,
    pub color: Option<String>,
    pub random: Option<bool>,
    /// 是否在响应中附带 base64 图片，默认 true
    pub include_image: Option<bool>,
}

#[derive(Serialize)]
pub struct HealthResponse {
    pub ok: bool,
    pub service: &'static str,
    pub version: &'static str,
}

#[derive(Serialize)]
pub struct ColorInfo {
    pub key: &'static str,
    pub label: &'static str,
}

#[derive(Serialize)]
pub struct EndpointInfo {
    pub method: &'static str,
    pub path: &'static str,
    pub summary: &'static str,
}

/// `GET /api/v1` 自描述索引：Agent 只需拉一次就能知道全部接口与参数
#[derive(Serialize)]
pub struct ApiIndex {
    pub service: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub colors: Vec<ColorInfo>,
    pub endpoints: Vec<EndpointInfo>,
    pub examples: serde_json::Value,
    pub notes: Vec<&'static str>,
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct FullscreenRequest {
    /// true=进入全屏，false=退出；也可传 toggle=true 切换
    pub enabled: Option<bool>,
    pub toggle: Option<bool>,
}

#[derive(Deserialize)]
pub struct BatchGenerateRequest {
    /// 生成数量，默认 1
    pub count: Option<usize>,
    pub color: Option<String>,
    /// 批量默认不带图，附带时数量受限
    pub include_image: Option<bool>,
}

#[derive(Serialize)]
pub struct BatchGenerateResponse {
    pub plates: Vec<PlateRecord>,
}

/// 单次批量上限；附带 base64 时更小，避免响应体过大
pub const MAX_BATCH: usize = 50;
pub const MAX_BATCH_IMAGES: usize = 10;

fn validate_batch(count: usize, include_image: bool) -> Result<(), String> {
    if !(1..=MAX_BATCH).contains(&count) {
        return Err(format!("count 需在 1..={MAX_BATCH} 之间，当前 {count}"));
    }
    if include_image && count > MAX_BATCH_IMAGES {
        return Err(format!(
            "附带图片时 count 不能超过 {MAX_BATCH_IMAGES}；只要号码请设 include_image=false"
        ));
    }
    Ok(())
}

#[derive(Serialize)]
pub struct FullscreenResponse {
    pub enabled: bool,
}

/// 绑定监听端口：
/// - 若指定 `custom_port`，仅尝试绑定该端口，失败则返回错误；
/// - 若未指定，从 `DEFAULT_PORT` (18765) 开始递增尝试绑定（最多顺延 100 个端口），直到成功。
pub async fn bind_listener(
    custom_port: Option<u16>,
) -> anyhow::Result<(tokio::net::TcpListener, u16)> {
    if let Some(port) = custom_port {
        let addr = SocketAddr::from(([0, 0, 0, 0], port));
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("指定端口 {port} 绑定失败"))?;
        return Ok((listener, port));
    }

    let start_port = crate::state::DEFAULT_PORT;
    let max_port = start_port.saturating_add(100);

    for port in start_port..=max_port {
        let addr = SocketAddr::from(([0, 0, 0, 0], port));
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => {
                if port != start_port {
                    info!("默认端口 {start_port} 已被占用，已自动递增切换至可用端口 {port}");
                }
                return Ok((listener, port));
            }
            Err(e) => {
                let is_addr_in_use = e.kind() == std::io::ErrorKind::AddrInUse
                    || e.raw_os_error() == Some(10048) // Windows WSAEADDRINUSE
                    || e.raw_os_error() == Some(98); // Linux EADDRINUSE
                if is_addr_in_use {
                    tracing::debug!("端口 {port} 已被占用，尝试下一个端口...");
                    continue;
                }
                return Err(anyhow::anyhow!("绑定端口 {port} 失败: {e}"));
            }
        }
    }

    anyhow::bail!("无法在端口范围 {start_port}..={max_port} 内找到可用端口");
}

pub async fn start_api_server(
    state: AppState,
    generator: Arc<PlateGenerator>,
    listener: tokio::net::TcpListener,
    port: u16,
) -> anyhow::Result<()> {
    let ctx = ApiCtx {
        state: state.clone(),
        generator,
    };

    let app = Router::new()
        .route("/", get(api_index))
        .route("/api/v1", get(api_index))
        .route("/health", get(health))
        .route("/api/v1/plates/generate", post(generate))
        .route("/api/v1/plates/batch", post(generate_batch))
        .route("/api/v1/plates/latest", get(latest))
        .route("/api/v1/plates", get(history))
        .route("/api/v1/ui/fullscreen", get(get_fullscreen).post(set_fullscreen))
        .route("/api/v1/events", get(ws_events))
        .layer(CorsLayer::permissive())
        .with_state(ctx);

    let lan_urls = crate::netutil::lan_base_urls(port);
    {
        let mut data = state.inner.write().await;
        data.api_listening = true;
        data.api_error = None;
        data.api_port = port;
        data.lan_urls = lan_urls.clone();
        data.log(format!("API 已监听 0.0.0.0:{port}（局域网可访问）"));
        for u in &lan_urls {
            data.log(format!("局域网地址 {u}"));
        }
    }
    info!("API listening on http://0.0.0.0:{port}");
    for u in &lan_urls {
        info!("LAN URL: {u}");
    }

    axum::serve(listener, app).await?;
    Ok(())
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        service: "plate-studio",
        version: env!("CARGO_PKG_VERSION"),
    })
}

async fn api_index() -> Json<ApiIndex> {
    Json(ApiIndex {
        service: "plate-studio",
        version: env!("CARGO_PKG_VERSION"),
        description: "中国机动车号牌图像生成（本机/局域网 HTTP + WebSocket）",
        colors: COLOR_OPTIONS
            .iter()
            .copied()
            .map(|(key, label)| ColorInfo { key, label })
            .collect(),
        endpoints: vec![
            EndpointInfo { method: "GET", path: "/api/v1", summary: "本索引（接口与参数说明）" },
            EndpointInfo { method: "GET", path: "/", summary: "同 /api/v1，方便直接访问基址" },
            EndpointInfo { method: "GET", path: "/health", summary: "存活探测" },
            EndpointInfo { method: "POST", path: "/api/v1/plates/generate", summary: "生成一张号牌" },
            EndpointInfo { method: "POST", path: "/api/v1/plates/batch", summary: "批量生成（最多 50 张）" },
            EndpointInfo { method: "GET", path: "/api/v1/plates/latest", summary: "最近一次生成" },
            EndpointInfo { method: "GET", path: "/api/v1/plates?limit=N", summary: "历史记录（N ≤ 100）" },
            EndpointInfo { method: "GET", path: "/api/v1/ui/fullscreen", summary: "查询全屏状态" },
            EndpointInfo { method: "POST", path: "/api/v1/ui/fullscreen", summary: "设置/切换全屏（仅 GUI 实例）" },
            EndpointInfo { method: "WS", path: "/api/v1/events", summary: "事件推送：plate_generated / fullscreen_changed" },
        ],
        examples: serde_json::json!({
            "generate_random": {"random": true, "color": "green_car", "include_image": false},
            "generate_fixed": {"plate": "粤C12345", "color": "blue"},
            "batch": {"count": 5, "color": "blue", "include_image": false},
            "fullscreen": {"enabled": true}
        }),
        notes: vec![
            "random=true 时忽略 plate",
            "未指定 color 时按号码推断底色",
            "自动化建议 include_image=false；批量附带图片时 count 上限 10",
            "image_path 是服务端本地路径，跨机请用 include_image 或读取 latest 的 image_base64",
            "收藏库仅界面操作，没有 HTTP 接口",
        ],
    })
}

async fn generate_batch(
    State(ctx): State<ApiCtx>,
    Json(req): Json<BatchGenerateRequest>,
) -> Result<Json<BatchGenerateResponse>, ApiError> {
    let include_image = req.include_image.unwrap_or(false);
    let count = req.count.unwrap_or(1);
    validate_batch(count, include_image).map_err(ApiError::bad_request)?;

    let mut plates = Vec::with_capacity(count);
    for _ in 0..count {
        let record = do_generate(
            &ctx,
            GenerateRequest {
                plate: None,
                color: req.color.clone(),
                random: Some(true),
                include_image: Some(include_image),
            },
            "api",
            include_image,
        )
        .await?;
        plates.push(record);
    }

    {
        let mut data = ctx.state.inner.write().await;
        data.log(format!("API 批量生成 {count} 张号牌"));
    }
    Ok(Json(BatchGenerateResponse { plates }))
}

async fn get_fullscreen(State(ctx): State<ApiCtx>) -> Json<FullscreenResponse> {
    let enabled = ctx.state.inner.read().await.plate_fullscreen;
    Json(FullscreenResponse { enabled })
}

async fn set_fullscreen(
    State(ctx): State<ApiCtx>,
    Json(req): Json<FullscreenRequest>,
) -> Result<Json<FullscreenResponse>, ApiError> {
    let current = ctx.state.inner.read().await.plate_fullscreen;
    let enabled = if req.toggle.unwrap_or(false) {
        !current
    } else if let Some(v) = req.enabled {
        v
    } else {
        return Err(ApiError::bad_request(
            "请提供 enabled=true/false，或 toggle=true",
        ));
    };

    // 进全屏时至少要有一张图，否则提醒但不强制阻断（界面仍会切到全屏空状态）
    if enabled {
        let has_plate = ctx.state.inner.read().await.latest.is_some();
        if !has_plate {
            let mut data = ctx.state.inner.write().await;
            data.log("API 请求全屏，但尚无车牌图片");
        }
    }

    ctx.state.set_fullscreen(enabled, "api").await;
    Ok(Json(FullscreenResponse { enabled }))
}

async fn generate(
    State(ctx): State<ApiCtx>,
    Json(req): Json<GenerateRequest>,
) -> Result<Json<PlateRecord>, ApiError> {
    let include_image = req.include_image.unwrap_or(true);
    let record = do_generate(&ctx, req, "api", include_image).await?;
    {
        let mut data = ctx.state.inner.write().await;
        data.log(format!("API 生成车牌 {}", record.plate));
    }
    Ok(Json(record))
}

async fn latest(State(ctx): State<ApiCtx>) -> Result<Json<PlateRecord>, ApiError> {
    let mut out = {
        let data = ctx.state.inner.read().await;
        match &data.latest {
            Some(r) => r.clone(),
            None => return Err(ApiError::not_found("尚无生成记录")),
        }
    };
    // 锁外按需读盘补 base64，避免大文件 IO 阻塞其他请求
    if out.image_base64.is_none() {
        if let Ok(bytes) = std::fs::read(&out.image_path) {
            out.image_base64 = Some(B64.encode(bytes));
        }
    }
    Ok(Json(out))
}

async fn history(
    State(ctx): State<ApiCtx>,
    Query(q): Query<HistoryQuery>,
) -> Json<Vec<PlateRecord>> {
    let limit = q.limit.unwrap_or(20).min(100);
    let data = ctx.state.inner.read().await;
    Json(data.history.iter().take(limit).cloned().collect())
}

async fn ws_events(ws: WebSocketUpgrade, State(ctx): State<ApiCtx>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, ctx))
}

async fn handle_socket(mut socket: WebSocket, ctx: ApiCtx) {
    let mut rx = ctx.state.events.subscribe();
    {
        let mut data = ctx.state.inner.write().await;
        data.log("WebSocket 客户端已连接");
    }
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(event) => {
                        let text = match serde_json::to_string(&event) {
                            Ok(t) => t,
                            Err(_) => continue,
                        };
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        let _ = socket.send(Message::Pong(p)).await;
                    }
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
    let mut data = ctx.state.inner.write().await;
    data.log("WebSocket 客户端已断开");
}

/// 默认保留输出图片数量；设置环境变量 `PLATE_STUDIO_OUTPUT_KEEP=0` 可关闭清理。
const DEFAULT_OUTPUT_KEEP: usize = 500;

pub fn output_keep_limit() -> usize {
    std::env::var("PLATE_STUDIO_OUTPUT_KEEP")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_OUTPUT_KEEP)
}

/// 只识别本程序生成的 `{车牌}_{HHMMSS}_{mmm}_{端口}.png` 文件名，避免误删用户文件。
fn is_generated_output_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    let mut parts = stem.rsplitn(4, '_');
    let (Some(port), Some(ms), Some(hms), Some(plate)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    !plate.is_empty()
        && !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && ms.len() == 3
        && ms.bytes().all(|b| b.is_ascii_digit())
        && hms.len() == 6
        && hms.bytes().all(|b| b.is_ascii_digit())
}

/// 清理输出目录中超出保留数量的旧生成图，返回删除数量。
pub fn prune_old_outputs(dir: &Path, keep: usize) -> usize {
    if keep == 0 {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(std::time::SystemTime, String, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !is_generated_output_name(name) {
            continue;
        }
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        files.push((modified, name.to_string(), path));
    }
    if files.len() <= keep {
        return 0;
    }
    // 新的在前；mtime 相同按文件名倒序，行为确定
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut removed = 0;
    for (_, _, path) in files.into_iter().skip(keep) {
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 输出文件名：车牌 + 毫秒时间戳 + 端口，多开并发生成不会互相覆盖。
pub fn output_image_path(output_dir: &Path, plate: &str, port: u16) -> std::path::PathBuf {
    let safe_name: String = plate.chars().map(|c| if c == '/' { '_' } else { c }).collect();
    let filename = format!(
        "{safe_name}_{}_{port}.png",
        Local::now().format("%H%M%S_%3f")
    );
    output_dir.join(filename)
}

pub async fn do_generate(
    ctx: &ApiCtx,
    req: GenerateRequest,
    source: &str,
    include_image: bool,
) -> Result<PlateRecord, ApiError> {
    // 随机路径不会走 validate_plate_for_color，这里先校验颜色键，非法值返回 400
    if let Some(color) = req.color.as_deref() {
        plate_number::validate_color(color).map_err(ApiError::bad_request)?;
    }
    let mut rng = StdRng::from_os_rng();
    let random = req.random.unwrap_or(req.plate.is_none());

    let (plate, color) = if random {
        plate_number::generate_random(&mut rng, req.color.as_deref())
    } else {
        let plate = req
            .plate
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::bad_request("请提供 plate 或设置 random=true"))?
            .to_string();
        let color = req
            .color
            .clone()
            .unwrap_or_else(|| infer_bg_color(&plate));
        plate_number::validate_plate_for_color(&plate, &color).map_err(ApiError::bad_request)?;
        (plate, color)
    };

    let img = ctx
        .generator
        .generate(&plate, &color)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let port = ctx.state.inner.read().await.api_port;
    let path = output_image_path(&ctx.state.output_dir, &plate, port);
    ctx.generator
        .save_image(&img, &path)
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let image_base64 = if include_image {
        Some(
            PlateGenerator::encode_png_base64(&img)
                .map_err(|e| ApiError::internal(e.to_string()))?,
        )
    } else {
        None
    };

    let record = PlateRecord {
        plate,
        color,
        image_path: path.display().to_string(),
        image_base64,
        created_at: Local::now(),
        source: source.into(),
    };

    {
        let mut data = ctx.state.inner.write().await;
        data.push_record(record.clone());
    }
    ctx.state.publish_generated(&record).await;
    Ok(record)
}

/// GUI 侧调用的生成入口（不经 HTTP）
pub async fn generate_from_gui(
    state: &AppState,
    generator: Arc<PlateGenerator>,
    plate: Option<String>,
    color: Option<String>,
    random: bool,
) -> anyhow::Result<PlateRecord> {
    let ctx = ApiCtx { state: state.clone(), generator };
    do_generate(
        &ctx,
        GenerateRequest {
            plate,
            color,
            random: Some(random),
            // GUI 直接读取落盘图片做预览，不需要额外编码/传输 base64
            include_image: Some(false),
        },
        "gui",
        false,
    )
    .await
    .map_err(|e| anyhow::anyhow!(e.message))
}

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }
    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }
    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.status.is_server_error() {
            error!("API error: {}", self.message);
        }
        let body = Json(serde_json::json!({ "error": self.message }));
        (self.status, body).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_limits_are_enforced() {
        assert!(validate_batch(1, false).is_ok());
        assert!(validate_batch(MAX_BATCH, false).is_ok());
        assert!(validate_batch(0, false).is_err());
        assert!(validate_batch(MAX_BATCH + 1, false).is_err());

        assert!(validate_batch(MAX_BATCH_IMAGES, true).is_ok());
        assert!(validate_batch(MAX_BATCH_IMAGES + 1, true).is_err());
        assert!(validate_batch(MAX_BATCH, true).is_err());
    }

    #[test]
    fn output_retention_only_touches_generated_files() {
        assert!(is_generated_output_name("粤C12345_170947_202_19876.png"));
        assert!(is_generated_output_name(
            "粤AD12345_000000_000_18765.png"
        ));
        assert!(!is_generated_output_name("custom.png"));
        assert!(!is_generated_output_name(".gitkeep"));
        assert!(!is_generated_output_name("粤C12345.png"));
        assert!(!is_generated_output_name("a_b_c_d_e.png"));

        let dir = std::env::temp_dir().join(format!(
            "plate-studio-prune-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let names = [
            "粤A00001_000001_001_19999.png",
            "粤A00002_000002_002_19999.png",
            "粤A00003_000003_003_19999.png",
        ];
        for name in names {
            std::fs::write(dir.join(name), b"x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(dir.join("keep.txt"), b"x").unwrap();
        assert_eq!(prune_old_outputs(&dir, 2), 1);
        assert_eq!(prune_old_outputs(&dir, 2), 0);
        assert!(dir.join("keep.txt").exists());
        assert!(!dir.join(names[0]).exists());
        assert!(dir.join(names[1]).exists());
        assert!(dir.join(names[2]).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
