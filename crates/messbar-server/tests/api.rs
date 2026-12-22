//! The station's HTTP API, driven through the real router with the
//! simulated device (no network socket, no hardware).

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use messbar_core::{sim::SimDriver, Registry};
use messbar_server::{router, Access, AppState, Mesh, Station, Store};
use serde_json::{json, Value};
use tower::ServiceExt;

fn app() -> Router {
    app_with(None)
}

fn app_with(store: Option<Arc<Store>>) -> Router {
    app_full(store, None)
}

fn app_full(store: Option<Arc<Store>>, access: Option<Arc<Access>>) -> Router {
    let mut registry = Registry::new();
    registry.register(Arc::new(SimDriver));
    let station = Station::new(registry);
    router(
        AppState {
            mesh: Mesh::new(station.clone(), store.clone(), Default::default()),
            station,
            remote_admin: false,
            access,
            addresses: Vec::new(),
            store,
        },
        None,
    )
}

struct Reply {
    status: StatusCode,
    content_type: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("kein JSON ({e}): {}", String::from_utf8_lossy(&self.body)))
    }
    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

async fn call(app: &Router, method: &str, path: &str, body: Option<Value>) -> Reply {
    let mut req = Request::builder().method(method).uri(path);
    let body = match body {
        Some(b) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let res = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    Reply {
        status,
        content_type,
        body,
    }
}

async fn get(app: &Router, path: &str) -> Reply {
    call(app, "GET", path, None).await
}

async fn post(app: &Router, path: &str, body: Value) -> Reply {
    call(app, "POST", path, Some(body)).await
}

/// Poll the status until `ok` holds (the station works asynchronously).
async fn wait_status(app: &Router, ok: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let s = get(app, "/api/status").await.json();
        if ok(&s) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!(
        "Status nicht erreicht: {}",
        get(app, "/api/status").await.text()
    );
}

#[tokio::test]
async fn info_and_initial_status() {
    let app = app();
    let info = get(&app, "/api/info").await.json();
    assert_eq!(info["mode"], "station");
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));

    let s = get(&app, "/api/status").await.json();
    assert_eq!(s["device"], Value::Null);
    assert_eq!(s["running"], false);
    assert_eq!(s["rows"], 0);
}

#[tokio::test]
async fn measure_and_export() {
    let app = app();
    let list = get(&app, "/api/devices?timeout=0").await.json();
    assert_eq!(list[0]["id"], "sim:demo");

    let s = post(&app, "/api/connect", json!({ "id": "sim:demo" })).await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text());
    let s = s.json();
    assert_eq!(s["device"]["descriptor"]["id"], "sim:demo");
    let first = &s["device"]["channels"][0];
    assert_eq!(
        (first["name"].as_str(), first["unit"].as_str()),
        (Some("Temperatur"), Some("°C"))
    );

    let s = post(
        &app,
        "/api/start",
        json!({ "period": 0.01, "channels": [1] }),
    )
    .await;
    assert_eq!(s.status, StatusCode::OK, "{}", s.text());
    let s = s.json();
    assert_eq!(s["running"], true);
    assert_eq!(s["active_channels"], json!([1]));
    assert_eq!(s["period"], 0.01);

    wait_status(&app, |s| s["rows"].as_u64() >= Some(5)).await;
    let s = post(&app, "/api/stop", json!({})).await.json();
    assert_eq!(s["running"], false);

    let csv = get(&app, "/api/export.csv?format=de").await;
    assert_eq!(csv.content_type, "text/csv; charset=utf-8");
    let text = csv.text();
    let text = text
        .strip_prefix('\u{feff}')
        .expect("BOM für Tabellenprogramme");
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("Zeit (s);Temperatur (°C)"));
    let row: Vec<&str> = lines.nth(1).unwrap().split(';').collect();
    assert_eq!(row[0], "0,01", "zweite Zeile: t = 10 ms, Dezimalkomma");
    assert!(row[1].contains(','), "{row:?}");

    let intl = get(&app, "/api/export.csv").await.text();
    assert!(intl.contains("Zeit (s),Temperatur (°C)\n0,"), "{intl}");

    let s = post(&app, "/api/disconnect", json!({})).await.json();
    assert_eq!(s["device"], Value::Null);
}

#[tokio::test]
async fn errors_are_reported() {
    let app = app();
    let r = post(&app, "/api/connect", json!({ "id": "gibts:nicht" })).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.json()["error"].as_str().unwrap().contains("gibts:nicht"));
    // Errors also reach every client through the status.
    let s = get(&app, "/api/status").await.json();
    assert!(s["last_error"].as_str().unwrap().contains("gibts:nicht"));

    let r = post(&app, "/api/start", json!({ "period": 0.1 })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json()["error"]
        .as_str()
        .unwrap()
        .contains("kein Gerät verbunden"));

    // Invalid channel on a connected device.
    post(&app, "/api/connect", json!({ "id": "sim:demo" })).await;
    let r = post(&app, "/api/start", json!({ "channels": [99] })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.json()["error"].as_str().unwrap().contains("Kanal 99"));

    // Malformed request bodies are rejected before reaching the station.
    let r = post(&app, "/api/connect", json!({ "falsch": 1 })).await;
    assert!(r.status.is_client_error(), "{}", r.status);
}

#[tokio::test]
async fn diagnostic_recording() {
    // The only test in this file that switches the (process-wide) recording.
    let app = app();
    let s = post(&app, "/api/trace", json!({ "active": true }))
        .await
        .json();
    assert_eq!(s["trace"], true);
    get(&app, "/api/devices?timeout=0").await;
    let s = post(&app, "/api/trace", json!({ "active": false }))
        .await
        .json();
    assert_eq!(s["trace"], false);

    let r = get(&app, "/api/trace").await;
    assert_eq!(r.content_type, "text/plain; charset=utf-8");
    let text = r.text();
    assert!(text.starts_with("# Messbar-Diagnose"), "{text}");
    assert!(text.contains("Gerätesuche: 1 gefunden"), "{text}");
    assert!(
        text.trim_end().ends_with("# Ende der Aufzeichnung"),
        "{text}"
    );
}

#[tokio::test]
async fn library_round_trip() {
    let dir = std::env::temp_dir().join(format!("messbar-api-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let app = app_with(Some(Arc::new(Store::open(&dir).unwrap())));
    let post = |uri: &str, kind: &str, body: &'static [u8]| {
        let req = Request::post(uri)
            .header(header::CONTENT_TYPE, kind)
            .body(Body::from(body))
            .unwrap();
        let app = app.clone();
        async move { app.oneshot(req).await.unwrap() }
    };
    let uri = "/api/library?kind=messung&name=K%C3%BChlung&info=3%20Werte";
    // A foreign page can send this one without asking: refused.
    let r = post(uri, "text/plain", b"x").await;
    assert_eq!(r.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let r = post(uri, "application/octet-stream", b"inhalt").await;
    assert_eq!(r.status(), StatusCode::OK);

    let list = call(&app, "GET", "/api/library", None).await.json();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["name"], "Kühlung");
    assert_eq!(list[0]["info"], "3 Werte");
    let path = format!("/api/library/{}", list[0]["id"].as_str().unwrap());
    assert_eq!(call(&app, "GET", &path, None).await.body, b"inhalt");
    let r = call(&app, "PATCH", &path, Some(json!({ "name": "Neu" }))).await;
    assert_eq!(r.json()["name"], "Neu");
    assert_eq!(
        call(&app, "DELETE", &path, None).await.status,
        StatusCode::OK
    );
    let r = call(&app, "GET", &path, None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.json()["error"].as_str().unwrap().contains("nicht mehr"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn station_without_folder_says_so() {
    let r = call(&app(), "GET", "/api/library", None).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn other_devices_need_the_code() {
    let app = app_full(
        None,
        Some(Arc::new(Access::new(Some("geheim1"), 80).unwrap())),
    );
    let ask = |method: &str, path: &str, from: &str, host: &str, cookie: &str, body: &str| {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, host)
            .header(header::COOKIE, cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let from: std::net::SocketAddr = from.parse().unwrap();
        req.extensions_mut()
            .insert(axum::extract::ConnectInfo(from));
        let app = app.clone();
        async move { app.oneshot(req).await.unwrap() }
    };
    let (here, there, pi) = ("127.0.0.1:9", "192.168.1.7:9", "pi.local");
    let ok = StatusCode::OK;
    let no = StatusCode::UNAUTHORIZED;
    let get = |from, host, cookie| ask("GET", "/api/status", from, host, cookie, "");
    assert_eq!(get(here, "localhost", "").await.status(), ok);
    assert_eq!(get(here, "boese.example", "").await.status(), no);
    assert_eq!(get(there, pi, "").await.status(), no);
    assert_eq!(get(there, pi, "messbar_80=falsch").await.status(), no);
    for (method, path) in [
        ("GET", "/api/live"),
        ("GET", "/api/zugang"),
        ("GET", "/api/library"),
        ("GET", "/api/export.csv"),
        ("GET", "/api/trace"),
        ("GET", "/api/verbund"),
        ("POST", "/api/start"),
        ("DELETE", "/api/library/x"),
    ] {
        let r = ask(method, path, there, pi, "", "{}").await;
        assert_eq!(r.status(), no, "{method} {path}");
    }
    // Asking whether a code is needed, and the page itself, are open.
    assert_eq!(
        ask("GET", "/api/info", there, pi, "", "").await.status(),
        ok
    );
    assert_eq!(ask("GET", "/", there, pi, "", "").await.status(), ok);

    let enter = |code| ask("POST", "/api/zugang", there, pi, "", code);
    let r = enter(r#"{"code":"falsch1"}"#).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = enter(r#"{"code":"GEHEIM 1"}"#).await;
    assert_eq!(r.status(), ok);
    let set = r.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_string();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict"));
    let cookie = format!("a=b; {}", set.split(';').next().unwrap());
    assert_eq!(get(there, pi, &cookie).await.status(), ok);
}
