//! Several stations in one process, connected over real local sockets.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use messbar_core::{sim::SimDriver, AcquisitionConfig, CsvOptions, Registry};
use messbar_server::mesh::Options;
use messbar_server::store::Kind;
use messbar_server::{router, AppState, Mesh, Station, Store};
use tower::ServiceExt;

struct Node {
    mesh: Mesh,
    station: Station,
    store: Arc<Store>,
    dir: PathBuf,
}

impl Node {
    fn open(dir: PathBuf, name: &str, discovery: Option<u16>) -> Self {
        let store = Arc::new(Store::open(&dir).unwrap());
        let station = Station::new(Registry::new().with(Arc::new(SimDriver)));
        let opt = Options {
            port: 0,
            discovery,
            name: Some(name.into()),
            file: Some(dir.join("verbund.json")),
        };
        Self {
            mesh: Mesh::new(station.clone(), Some(store.clone()), opt),
            station,
            store,
            dir,
        }
    }

    fn new(test: &str, name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("messbar-mesh-{test}-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self::open(dir, name, None)
    }

    async fn addr(&self) -> String {
        until("Port", || self.mesh.port().is_some()).await;
        format!("127.0.0.1:{}", self.mesh.port().unwrap())
    }

    fn online(&self) -> usize {
        let o = self.mesh.overview();
        o.mitglieder.iter().filter(|m| m.online).count()
    }

    fn names(&self) -> Vec<String> {
        self.store
            .list()
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect()
    }

    fn rows(&self) -> usize {
        self.mesh.status().rows
    }

    fn csv(&self) -> String {
        String::from_utf8(self.mesh.csv(CsvOptions::INTERNATIONAL)).unwrap()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn until(what: &str, ok: impl Fn() -> bool) {
    for _ in 0..600 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("nicht erreicht: {what}");
}

/// A group of stations named a, b, c, all connected with each other.
async fn group<const N: usize>(test: &str) -> [Node; N] {
    let nodes: [Node; N] = std::array::from_fn(|i| Node::new(test, ["a", "b", "c"][i]));
    nodes[0].mesh.create().await.unwrap();
    let addr = nodes[0].addr().await;
    let (code, _) = nodes[0].mesh.invite().unwrap();
    for n in &nodes[1..] {
        n.mesh.join(&addr, &code).await.unwrap();
    }
    until("alle verbunden", || nodes.iter().all(|n| n.online() == N)).await;
    nodes
}

fn cfg(channels: &[u8]) -> AcquisitionConfig {
    AcquisitionConfig {
        period: Some(Duration::from_millis(10)),
        channels: channels.to_vec(),
    }
}

/// Connect the simulated devices and wait until everyone sees all channels.
async fn devices(nodes: &[Node]) {
    for n in nodes {
        n.mesh.connect("sim:demo".into()).await.unwrap();
    }
    until("alle Kanäle überall", || {
        nodes.iter().all(|n| {
            let d = n.mesh.status().device;
            d.is_some_and(|d| d.channels.len() == 3 * nodes.len())
        })
    })
    .await;
}

fn channel(n: &Node, name: &str) -> u8 {
    let d = n.mesh.status().device.unwrap();
    let c = d.channels.iter().find(|c| c.name == name);
    c.unwrap_or_else(|| panic!("{name} fehlt: {:?}", d.channels))
        .number
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_needs_the_code() {
    let [a, b] = [Node::new("code", "a"), Node::new("code", "b")];
    assert!(a.mesh.invite().is_err(), "kein Verbund");
    a.mesh.create().await.unwrap();
    let addr = a.addr().await;
    assert!(
        b.mesh.join(&addr, "123456").await.is_err(),
        "kein Code aktiv"
    );

    let (code, _) = a.mesh.invite().unwrap();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    assert!(b.mesh.join(&addr, "12345").await.is_err());
    for _ in 0..5 {
        assert!(b.mesh.join(&addr, wrong).await.is_err());
    }
    // Five wrong attempts: the right code is no longer accepted either.
    assert!(b.mesh.join(&addr, &code).await.is_err());
    assert!(!b.mesh.overview().aktiv);

    let (code, _) = a.mesh.invite().unwrap();
    let spaced = format!(" {} {} ", &code[..3], &code[3..]);
    b.mesh.join(&addr, &spaced).await.unwrap();
    until("verbunden", || a.online() == 2 && b.online() == 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_measurement_on_all_stations() {
    let nodes = group::<3>("messen").await;
    let [a, b, c] = &nodes;
    devices(&nodes[..2]).await;
    // c has no device, starts all the same and sees everything.
    until("c sieht beide", || {
        c.mesh
            .status()
            .device
            .is_some_and(|d| d.channels.len() == 6)
    })
    .await;
    let chosen = [
        channel(c, "Spannung · a"),
        channel(c, "Spannung · b"),
        channel(c, "Kraft · b"),
    ];
    c.mesh.start(cfg(&chosen)).await.unwrap();
    assert!(a.mesh.start(cfg(&[])).await.is_err(), "läuft schon");
    until("Werte überall", || nodes.iter().all(|n| n.rows() >= 60)).await;
    assert!(nodes.iter().all(|n| n.mesh.status().running));

    b.mesh.stop().await.unwrap();
    until("überall gestoppt", || {
        nodes
            .iter()
            .all(|n| !n.mesh.status().running && !n.station.status().running)
    })
    .await;
    until("gleich viele Werte", || {
        nodes.iter().all(|n| n.rows() == a.rows())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // The same table everywhere, apart from the order of the stations.
    let text = a.csv();
    assert_eq!(text, b.csv());
    assert_eq!(text, c.csv());
    let head = text.lines().next().unwrap();
    assert_eq!(
        head,
        "Zeit (s),Spannung · a (V),Spannung · b (V),Kraft · b (N)"
    );
    // Both devices simulate the same sine: rows really belong together.
    for line in text.lines().skip(1).take(50) {
        let v: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        assert!((v[1] - v[2]).abs() < 0.6, "verschoben: {line}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_station_catches_up() {
    let mut nodes = group::<2>("ausfall").await.map(Some);
    let a = nodes[0].take().unwrap();
    let b = nodes[1].take().unwrap();
    devices(std::slice::from_ref(&a)).await;
    until("b sieht das Gerät", || b.mesh.status().device.is_some()).await;
    a.mesh.start(cfg(&[1])).await.unwrap();
    until("b bekommt Werte", || b.rows() > 5).await;

    // b goes away and a goes on; back again, b has everything.
    let dir = b.dir.with_extension("weg");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(b.dir.join("verbund.json"), dir.join("verbund.json")).unwrap();
    b.mesh.cut_for_test();
    until("a bemerkt es", || a.online() == 1).await;
    drop(b);
    let before = a.rows();
    until("a misst weiter", || a.rows() > before + 20).await;
    let b = Node::open(dir, "b", None);
    until("wieder da", || a.online() == 2 && b.online() == 2).await;
    until("b holt nach", || b.rows() > before + 20).await;
    assert!(b.mesh.status().running);
    b.mesh.stop().await.unwrap();
    until("gestoppt", || !a.station.status().running).await;
    until("vollständig", || a.csv() == b.csv()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_source_does_not_stop_the_others() {
    let nodes = group::<2>("quelle").await;
    let [a, b] = &nodes;
    devices(&nodes).await;
    a.mesh.start(cfg(&[])).await.unwrap();
    until("Werte", || b.rows() > 5).await;
    // a unplugs the device of b; that of a goes on.
    let id = b.mesh.overview().id;
    a.mesh.disconnect(Some(id)).await.unwrap();
    until("b ohne Gerät", || b.station.status().device.is_none()).await;
    let n = b.rows();
    until("weiter", || b.rows() > n + 20).await;
    assert!(b.mesh.status().running);
    a.mesh.disconnect(None).await.unwrap();
    until("Ende mit der letzten Quelle", || {
        nodes.iter().all(|n| !n.mesh.status().running)
    })
    .await;
    // Nothing recorded is lost with the devices.
    assert_eq!(b.mesh.status().recorded.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn devices_of_other_stations() {
    let nodes = group::<2>("geraete").await;
    let [a, b] = &nodes;
    let list = a.mesh.scan(Duration::ZERO).await;
    assert_eq!(list.len(), 2, "{list:?}");
    let remote = list.iter().find(|d| d["station"] == "b").unwrap();
    let id = remote["id"].as_str().unwrap().to_string();
    a.mesh.connect(id).await.unwrap();
    assert!(b.station.status().device.is_some() && a.station.status().device.is_none());
    until("a sieht es", || a.mesh.status().device.is_some()).await;
    // A single device needs no station in the channel names.
    let n = channel(a, "Temperatur");
    a.mesh.start(cfg(&[n])).await.unwrap();
    until("Werte bei a", || a.rows() > 5).await;
    assert!(a.mesh.leave().await.is_err(), "nicht während der Messung");
    a.mesh.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn libraries_become_equal() {
    let [a, b] = [Node::new("sammlung", "a"), Node::new("sammlung", "b")];
    // More than one part, and something on both sides before joining.
    let large: Vec<u8> = (0..700_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let k = a.store.add(Kind::Katalog, "groß", "", &large).unwrap();
    b.store.add(Kind::Messung, "von b", "", b"b").unwrap();
    a.mesh.create().await.unwrap();
    let (code, _) = a.mesh.invite().unwrap();
    b.mesh.join(&a.addr().await, &code).await.unwrap();
    until("beide haben beides", || {
        a.names().len() == 2 && b.names().len() == 2
    })
    .await;
    assert_eq!(b.store.read(&k.id).unwrap().1, large);
    until("nichts offen", || {
        a.mesh.overview().dateien_offen + b.mesh.overview().dateien_offen == 0
    })
    .await;

    b.store.rename(&k.id, "klein").unwrap();
    b.mesh.library_changed();
    until("Name", || a.names().contains(&"klein".into())).await;
    a.store.delete(&k.id).unwrap();
    a.mesh.library_changed();
    until("gelöscht", || b.names() == ["von b"]).await;

    // Leaving keeps the files and ends the exchange.
    b.mesh.leave().await.unwrap();
    until("a allein", || a.mesh.overview().mitglieder.len() == 1).await;
    a.store.add(Kind::Messung, "neu", "", b"neu").unwrap();
    a.mesh.library_changed();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b.names(), ["von b"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn found_only_while_open() {
    // A port of its own: a real station may run on this computer.
    let port = 40000 + (std::process::id() % 20000) as u16;
    let dir =
        |n: &str| std::env::temp_dir().join(format!("messbar-suche-{n}-{}", std::process::id()));
    let a = Node::open(dir("a"), "Fenster", Some(port));
    let b = Node::open(dir("b"), "Tafel", Some(port));
    a.mesh.create().await.unwrap();
    let addr = a.addr().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(b.mesh.find().await.is_empty(), "kein Code aktiv");
    a.mesh.invite().unwrap();
    let found = b.mesh.find().await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["name"], "Fenster");
    let port = addr.rsplit(':').next().unwrap();
    assert!(found[0]["adresse"].as_str().unwrap().ends_with(port));
}

#[tokio::test]
async fn managing_only_from_this_computer() {
    let a = Node::new("admin", "a");
    let app = |remote_admin| {
        router(
            AppState {
                station: a.station.clone(),
                mesh: a.mesh.clone(),
                remote_admin,
                access: None,
                addresses: Vec::new(),
                store: None,
            },
            None,
        )
    };
    let ask = |remote_admin, from: &str, host: &str| {
        let mut req = Request::post("/api/verbund/code")
            .header("host", host)
            .header("content-type", "application/json")
            .body(Body::from("null"))
            .unwrap();
        let from: SocketAddr = from.parse().unwrap();
        req.extensions_mut().insert(ConnectInfo(from));
        let app = app(remote_admin);
        async move { app.oneshot(req).await.unwrap().status() }
    };
    a.mesh.create().await.unwrap();
    let ok = StatusCode::OK;
    let no = StatusCode::FORBIDDEN;
    assert_eq!(ask(false, "127.0.0.1:5000", "localhost:8080").await, ok);
    assert_eq!(ask(false, "[::1]:5000", "[::1]:8080").await, ok);
    assert_eq!(ask(false, "192.168.1.7:5000", "192.168.1.2:8080").await, no);
    assert_eq!(ask(true, "192.168.1.7:5000", "192.168.1.2:8080").await, ok);
    // A web page whose name was pointed at this computer.
    assert_eq!(ask(false, "127.0.0.1:5000", "boese.example:8080").await, no);
    assert_eq!(ask(true, "127.0.0.1:5000", "boese.example:8080").await, no);
}
