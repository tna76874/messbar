//! Static files of the web UI.

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{header, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use tower_http::services::{ServeDir, ServeFile};

/// Serve from `dir` if given, else the embedded copy (feature `embed`),
/// else a hint page.
pub fn service(dir: Option<PathBuf>) -> axum::routing::MethodRouter<()> {
    if let Some(dir) = dir {
        let index = dir.join("index.html");
        return axum::routing::get_service(ServeDir::new(dir).fallback(ServeFile::new(index)));
    }
    axum::routing::get(embedded)
}

#[cfg(feature = "embed")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../web/dist"]
struct Ui;

#[cfg(feature = "embed")]
async fn embedded(uri: Uri, _req: Request<Body>) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let (file, path) = match Ui::get(path) {
        Some(f) => (f, path),
        // Single page app: unknown paths get the index.
        None => match Ui::get("index.html") {
            Some(f) => (f, "index.html"),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
    };
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    (
        [(header::CONTENT_TYPE, mime.as_ref().to_string())],
        file.data.into_owned(),
    )
        .into_response()
}

#[cfg(not(feature = "embed"))]
async fn embedded(_uri: Uri, _req: Request<Body>) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        "<!doctype html><meta charset=utf-8><title>Messbar</title>\
         <p>Die Oberfläche ist nicht eingebaut. Mit <code>make build</code> bauen \
         oder den Server mit <code>--web web/dist</code> starten. \
         Die Schnittstelle liegt unter <a href=/api/status>/api/status</a>.</p>",
    )
        .into_response()
}
