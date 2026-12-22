//! HTTP/WebSocket server of the measuring station.
//!
//! | Route                     | Purpose                                          |
//! |---------------------------|--------------------------------------------------|
//! | `GET  /api/info`          | program name, version, available drivers         |
//! | `GET  /api/devices?timeout=` | scan for devices                              |
//! | `GET  /api/status`        | station state                                    |
//! | `POST /api/connect`       | `{ "id": "…" }`                                  |
//! | `POST /api/disconnect`    |                                                  |
//! | `POST /api/start`         | `{ "period": 0.1, "channels": [1, 2] }`          |
//! | `POST /api/stop`          |                                                  |
//! | `GET  /api/export.csv?format=de` | current recording as CSV                  |
//! | `GET  /api/trace`         | diagnostic recording of the raw device traffic   |
//! | `POST /api/trace`         | `{ "active": true }` starts it, `false` ends it  |
//! | `GET  /api/library`       | saved recordings, project files and catalogues    |
//! | `POST /api/library?kind=&name=&info=` | store the body (`application/octet-stream`) |
//! | `GET, PATCH, DELETE /api/library/{id}` | content, `{ "name": "…" }`, delete  |
//! | `GET  /api/verbund`       | members of the group of stations ([`mesh::Overview`]) |
//! | `POST /api/verbund/{neu,code,beitreten,verlassen,name,vergessen}`, `GET /api/verbund/suche` | manage the group, see [`Admin`] |
//! | `GET  /api/live` (WebSocket) | status + live samples, see [`station::Event`] |
//!
//! Everything else is the web UI (embedded or from a directory).

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use messbar_core::{AcquisitionConfig, CsvOptions, Registry};
use serde::Deserialize;
use serde_json::json;

mod assets;
pub mod mesh;
pub mod station;
pub mod store;
mod trace_log;

pub use mesh::Mesh;
pub use station::Station;
pub use store::Store;
pub use trace_log::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub station: Station,
    /// The station together with others; the same as `station` without a group.
    pub mesh: Mesh,
    /// Allow managing the group from other computers.
    pub remote_admin: bool,
    /// `None`: no folder to write to, the station works without library.
    pub store: Option<Arc<Store>>,
}

pub struct Options {
    pub listen: SocketAddr,
    /// Serve the web UI from this directory instead of the embedded copy.
    pub web_dir: Option<PathBuf>,
    /// Folder for the library, `None` for the user's standard folder.
    pub data_dir: Option<PathBuf>,
    /// Allow managing the group from other computers.
    pub remote_admin: bool,
    /// Port, name and discovery for the group; `file` is filled in.
    pub mesh: mesh::Options,
}

pub fn router(state: AppState, web_dir: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/info", get(info))
        .route("/devices", get(devices))
        .route("/status", get(status))
        .route("/connect", post(connect))
        .route("/disconnect", post(disconnect))
        .route("/start", post(start))
        .route("/stop", post(stop))
        .route("/export.csv", get(export))
        .route("/library", get(library_list).post(library_add))
        .route(
            "/library/{id}",
            get(library_read)
                .patch(library_rename)
                .delete(library_delete),
        )
        .layer(DefaultBodyLimit::max(store::MAX_FILE))
        .route("/trace", get(trace_text).post(trace_set))
        .route("/verbund", get(mesh_overview))
        .route("/verbund/neu", post(mesh_create))
        .route("/verbund/code", post(mesh_invite))
        .route("/verbund/suche", get(mesh_find))
        .route("/verbund/beitreten", post(mesh_join))
        .route("/verbund/verlassen", post(mesh_leave))
        .route("/verbund/name", post(mesh_rename))
        .route("/verbund/vergessen", post(mesh_forget))
        .route("/live", get(live));
    Router::new()
        .nest("/api", api)
        .fallback_service(assets::service(web_dir))
        .with_state(state)
}

/// Bind and serve until Ctrl+C.
pub async fn serve(registry: Registry, opt: Options) -> anyhow::Result<SocketAddr> {
    let dir = opt.data_dir.or_else(store::default_dir);
    let store = match &dir {
        Some(dir) => Store::open(dir)
            .map_err(|e| tracing::warn!("Kein Speichern möglich, {}: {e}", dir.display()))
            .ok(),
        None => None,
    };
    if let Some(s) = &store {
        tracing::info!("Gespeichertes liegt in {}", s.dir().display());
    }
    let listener = tokio::net::TcpListener::bind(opt.listen).await?;
    let station = Station::new(registry);
    let store = store.map(Arc::new);
    let mesh = Mesh::new(
        station.clone(),
        store.clone(),
        mesh::Options {
            // Without a writable folder the membership ends with the program.
            file: dir
                .filter(|_| store.is_some())
                .map(|d| d.join("verbund.json")),
            ..opt.mesh
        },
    );
    let state = AppState {
        station,
        mesh,
        remote_admin: opt.remote_admin,
        store,
    };
    let addr = listener.local_addr()?;
    let app = router(state, opt.web_dir).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        let shutdown = async {
            let _ = tokio::signal::ctrl_c().await;
        };
        if let Err(e) = axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await
        {
            tracing::error!("Server beendet: {e}");
        }
    });
    Ok(addr)
}

// ------------------------------------------------------------------ handlers

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<messbar_core::Error> for ApiError {
    fn from(e: messbar_core::Error) -> Self {
        use messbar_core::Error::*;
        let code = match e {
            NotFound(_) => StatusCode::NOT_FOUND,
            Config(_) | Unsupported(_) => StatusCode::BAD_REQUEST,
            Timeout(..) => StatusCode::GATEWAY_TIMEOUT,
            _ => StatusCode::BAD_GATEWAY,
        };
        ApiError(code, e.to_string())
    }
}

type ApiResult<T> = Result<T, ApiError>;

async fn info() -> Json<serde_json::Value> {
    Json(json!({
        "name": "Messbar",
        "version": env!("CARGO_PKG_VERSION"),
        "mode": "station",
    }))
}

#[derive(Deserialize)]
struct ScanQuery {
    /// Seconds to listen for wireless devices.
    timeout: Option<f64>,
}

async fn devices(State(st): State<AppState>, Query(q): Query<ScanQuery>) -> impl IntoResponse {
    let secs = q
        .timeout
        .filter(|t| t.is_finite())
        .unwrap_or(3.0)
        .clamp(0.0, 30.0);
    let t = Duration::from_secs_f64(secs);
    Json(st.mesh.scan(t).await)
}

async fn status(State(st): State<AppState>) -> impl IntoResponse {
    Json(st.mesh.status())
}

#[derive(Deserialize)]
struct ConnectBody {
    id: String,
}

async fn connect(
    State(st): State<AppState>,
    Json(b): Json<ConnectBody>,
) -> ApiResult<impl IntoResponse> {
    st.mesh.connect(b.id).await?;
    Ok(Json(st.mesh.status()))
}

#[derive(Deserialize)]
struct DisconnectQuery {
    /// Member whose device is meant; the own one if missing.
    station: Option<String>,
}

async fn disconnect(
    State(st): State<AppState>,
    Query(q): Query<DisconnectQuery>,
) -> ApiResult<impl IntoResponse> {
    st.mesh.disconnect(q.station).await?;
    Ok(Json(st.mesh.status()))
}

async fn start(
    State(st): State<AppState>,
    Json(cfg): Json<AcquisitionConfig>,
) -> ApiResult<impl IntoResponse> {
    st.mesh.start(cfg).await?;
    Ok(Json(st.mesh.status()))
}

async fn stop(State(st): State<AppState>) -> ApiResult<impl IntoResponse> {
    st.mesh.stop().await?;
    Ok(Json(st.mesh.status()))
}

#[derive(Deserialize)]
struct ExportQuery {
    format: Option<String>,
}

async fn export(State(st): State<AppState>, Query(q): Query<ExportQuery>) -> impl IntoResponse {
    let opt = match q.format.as_deref() {
        Some("de") => CsvOptions::GERMAN,
        _ => CsvOptions::INTERNATIONAL,
    };
    let mut body = Vec::from("\u{feff}".as_bytes()); // BOM: spreadsheet apps detect UTF-8
    body.extend(st.mesh.csv(opt));
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"messung.csv\"",
            ),
        ],
        body,
    )
}

#[derive(Deserialize)]
struct TraceBody {
    active: bool,
}

async fn trace_set(
    State(st): State<AppState>,
    Json(b): Json<TraceBody>,
) -> ApiResult<impl IntoResponse> {
    st.station
        .set_trace(b.active)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(st.mesh.status()))
}

async fn trace_text() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"messbar-diagnose.txt\"",
            ),
        ],
        messbar_drivers::trace::text(),
    )
}

impl From<store::StoreError> for ApiError {
    fn from(e: store::StoreError) -> Self {
        use store::StoreError::*;
        let code = match e {
            NotFound => StatusCode::NOT_FOUND,
            Rejected(_) => StatusCode::BAD_REQUEST,
            Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError(code, e.to_string())
    }
}

/// Run a library operation outside the async threads.
async fn with_store<T: Send + 'static>(
    st: &AppState,
    f: impl FnOnce(&Store) -> Result<T, store::StoreError> + Send + 'static,
) -> ApiResult<T> {
    let store = st.store.clone().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Diese Station kann nichts speichern: kein Ordner verfügbar.".into(),
        )
    })?;
    let r = tokio::task::spawn_blocking(move || f(&store))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(r?)
}

async fn library_list(State(st): State<AppState>) -> ApiResult<impl IntoResponse> {
    Ok(Json(with_store(&st, |s| s.list()).await?))
}

#[derive(Deserialize)]
struct AddQuery {
    kind: store::Kind,
    name: String,
    #[serde(default)]
    info: String,
}

async fn library_add(
    State(st): State<AppState>,
    Query(q): Query<AddQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<impl IntoResponse> {
    // Foreign web pages can only send simple content types without asking.
    if headers.get(header::CONTENT_TYPE).map(|v| v.as_bytes()) != Some(b"application/octet-stream")
    {
        return Err(ApiError(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "application/octet-stream erwartet".into(),
        ));
    }
    let e = with_store(&st, move |s| s.add(q.kind, &q.name, &q.info, &body)).await?;
    st.station.library_changed();
    Ok(Json(e))
}

async fn library_read(
    State(st): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let (_, data) = with_store(&st, move |s| s.read(&id)).await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            // The id is the checksum: the content never changes.
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
        ],
        data,
    ))
}

#[derive(Deserialize)]
struct RenameBody {
    name: String,
}

async fn library_rename(
    State(st): State<AppState>,
    Path(id): Path<String>,
    Json(b): Json<RenameBody>,
) -> ApiResult<impl IntoResponse> {
    let e = with_store(&st, move |s| s.rename(&id, &b.name)).await?;
    st.station.library_changed();
    Ok(Json(e))
}

async fn library_delete(
    State(st): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    with_store(&st, move |s| s.delete(&id)).await?;
    st.station.library_changed();
    Ok(Json(json!({ "ok": true })))
}

/// Requests that manage the group. They reveal the pairing code and thereby
/// give access to all stations, so by default they are accepted only from the
/// computer itself.
struct Admin;

fn may_manage(parts: &Parts, st: &AppState) -> bool {
    // A foreign web page could point its own host name at this station.
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse::<axum::http::uri::Authority>().ok());
    let plain = host.is_some_and(|h| {
        let h = h.host().trim_matches(['[', ']']);
        h == "localhost" || h.parse::<IpAddr>().is_ok()
    });
    let from = parts.extensions.get::<ConnectInfo<SocketAddr>>();
    plain && (st.remote_admin || from.is_some_and(|c| c.0.ip().to_canonical().is_loopback()))
}

impl FromRequestParts<AppState> for Admin {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, st: &AppState) -> Result<Self, ApiError> {
        if may_manage(parts, st) {
            return Ok(Self);
        }
        Err(ApiError(
            StatusCode::FORBIDDEN,
            "Der Verbund lässt sich nur am Rechner der Station selbst ändern.".into(),
        ))
    }
}

async fn mesh_overview(State(st): State<AppState>, req: axum::extract::Request) -> Response {
    let (parts, _) = req.into_parts();
    let mut v = json!(st.mesh.overview());
    v["verwaltbar"] = may_manage(&parts, &st).into();
    Json(v).into_response()
}

async fn mesh_create(
    _: Admin,
    State(st): State<AppState>,
    Json(()): Json<()>,
) -> ApiResult<Response> {
    st.mesh.create().await?;
    Ok(Json(st.mesh.overview()).into_response())
}

async fn mesh_invite(
    _: Admin,
    State(st): State<AppState>,
    Json(()): Json<()>,
) -> ApiResult<Response> {
    let (code, valid) = st.mesh.invite()?;
    Ok(Json(json!({
        "code": code,
        "sekunden": valid.as_secs(),
        "port": st.mesh.port(),
    }))
    .into_response())
}

async fn mesh_find(_: Admin, State(st): State<AppState>) -> Response {
    Json(st.mesh.find().await).into_response()
}

#[derive(Deserialize)]
struct JoinBody {
    adresse: String,
    code: String,
}

async fn mesh_join(
    _: Admin,
    State(st): State<AppState>,
    Json(b): Json<JoinBody>,
) -> ApiResult<Response> {
    st.mesh.join(&b.adresse, &b.code).await?;
    Ok(Json(st.mesh.overview()).into_response())
}

async fn mesh_leave(
    _: Admin,
    State(st): State<AppState>,
    Json(()): Json<()>,
) -> ApiResult<Response> {
    st.mesh.leave().await?;
    Ok(Json(st.mesh.overview()).into_response())
}

#[derive(Deserialize)]
struct MemberName {
    name: String,
}

async fn mesh_rename(
    _: Admin,
    State(st): State<AppState>,
    Json(b): Json<MemberName>,
) -> ApiResult<Response> {
    st.mesh.rename(&b.name)?;
    Ok(Json(st.mesh.overview()).into_response())
}

#[derive(Deserialize)]
struct MemberId {
    id: String,
}

async fn mesh_forget(
    _: Admin,
    State(st): State<AppState>,
    Json(b): Json<MemberId>,
) -> ApiResult<Response> {
    st.mesh.forget(&b.id)?;
    Ok(Json(st.mesh.overview()).into_response())
}

async fn live(State(st): State<AppState>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| live_socket(st.mesh, socket))
}

async fn live_socket(station: Mesh, mut socket: WebSocket) {
    let mut events = station.subscribe();
    // Initial state: status and everything recorded so far.
    let hello = [
        station::Event::Status(Box::new(station.status())),
        station::Event::Samples {
            data: station.snapshot(),
        },
        station::Event::Verbund(Box::new(station.overview())),
    ];
    for e in hello {
        if send(&mut socket, &e).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Ok(e) => if send(&mut socket, &e).await.is_err() { return },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("Client zu langsam, {n} Nachrichten übersprungen");
                }
                Err(_) => return,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            },
        }
    }
}

async fn send(socket: &mut WebSocket, e: &station::Event) -> Result<(), axum::Error> {
    let text = serde_json::to_string(e).unwrap_or_default();
    socket.send(Message::Text(text.into())).await
}
