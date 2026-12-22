//! The live stream (`/api/live`) over a real local WebSocket: what every
//! client (browser, projector, Android app) sees.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use messbar_core::{sim::SimDriver, AcquisitionConfig, Registry};
use messbar_server::{router, AppState, Mesh, Station};
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start() -> (Station, String) {
    let mut registry = Registry::new();
    registry.register(Arc::new(SimDriver));
    let station = Station::new(registry);
    let app = router(
        AppState {
            station: station.clone(),
            mesh: Mesh::new(station.clone(), None, Default::default()),
            remote_admin: false,
            access: None,
            addresses: Vec::new(),
            store: None,
        },
        None,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/api/live", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (station, url)
}

async fn next(ws: &mut Socket) -> Value {
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("Nachricht erwartet")
            .expect("Verbindung offen")
            .unwrap();
        if let Message::Text(t) = msg {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

/// Skip messages until one of type `kind` satisfies `ok`.
async fn until(ws: &mut Socket, kind: &str, ok: impl Fn(&Value) -> bool) -> Value {
    loop {
        let m = next(ws).await;
        if m["type"] == kind && ok(&m) {
            return m;
        }
    }
}

#[tokio::test]
async fn clients_get_status_and_samples() {
    let (station, url) = start().await;
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();

    // Greeting: current status, then everything recorded so far (nothing).
    let hello = next(&mut ws).await;
    assert_eq!(
        (hello["type"].as_str(), hello["running"].as_bool()),
        (Some("status"), Some(false))
    );
    let backlog = next(&mut ws).await;
    assert_eq!(backlog["type"], "samples");
    assert_eq!(backlog["data"], Value::Array(vec![]));

    station.connect("sim:demo".into()).await.unwrap();
    until(&mut ws, "status", |m| !m["device"].is_null()).await;

    station
        .start(AcquisitionConfig {
            period: Some(Duration::from_millis(10)),
            channels: vec![1],
        })
        .await
        .unwrap();
    until(&mut ws, "status", |m| m["running"] == true).await;

    // Samples arrive in batches as [channel, index, time, value].
    let batch = until(&mut ws, "samples", |m| {
        !m["data"].as_array().unwrap().is_empty()
    })
    .await;
    let first = &batch["data"][0];
    assert_eq!((first[0].as_u64(), first[1].as_u64()), (Some(1), Some(0)));
    assert_eq!(first[2].as_f64(), Some(0.0));
    assert!(first[3].as_f64().unwrap() > 0.0);

    // A client joining late first gets everything recorded so far.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (mut late, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    next(&mut late).await;
    let backlog = next(&mut late).await;
    let rows = backlog["data"].as_array().unwrap();
    assert!(rows.len() >= 5, "{} Werte", rows.len());
    let indices: Vec<u64> = rows.iter().map(|r| r[1].as_u64().unwrap()).collect();
    assert!(
        indices.windows(2).all(|w| w[1] == w[0] + 1),
        "lückenlos: {indices:?}"
    );

    station.stop().await.unwrap();
    until(&mut ws, "status", |m| m["running"] == false).await;
}
