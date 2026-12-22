//! Finding stations in the local network: a question by UDP broadcast,
//! answered by every station that belongs to a group. The answers are not
//! authenticated and only serve to find addresses; who may take part is
//! decided by [`super::channel`].

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

#[derive(Debug, Serialize, Deserialize)]
struct Question {
    messbar_frage: String,
    /// Only members of this group shall answer.
    gruppe: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    messbar_antwort: String,
    pub id: String,
    pub name: String,
    pub gruppe: String,
    /// TCP port for connections of other stations.
    pub port: u16,
    /// A pairing code is active.
    pub offen: bool,
}

#[derive(Debug, Clone)]
pub struct Me {
    pub id: String,
    pub name: String,
    pub gruppe: String,
    pub port: u16,
    pub offen: bool,
}

/// Socket for [`answer`]. Several stations on one computer may share the port.
pub fn listen(port: u16) -> io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    s.set_reuse_port(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)).into())?;
    UdpSocket::from_std(s.into())
}

/// Answer questions, forever.
pub async fn answer(socket: UdpSocket, me: impl Fn() -> Option<Me>) {
    let mut buf = [0; 512];
    loop {
        let (n, from) = match socket.recv_from(&mut buf).await {
            Ok(x) => x,
            Err(_) => {
                // Windows reports unreachable receivers of earlier answers.
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(q) = serde_json::from_slice::<Question>(&buf[..n]) else {
            continue;
        };
        let Some(me) = me() else { continue };
        if q.messbar_frage.len() > 32 || q.gruppe.is_some_and(|g| g != me.gruppe) {
            continue;
        }
        let a = Answer {
            messbar_antwort: q.messbar_frage,
            id: me.id,
            name: me.name,
            gruppe: me.gruppe,
            port: me.port,
            offen: me.offen,
        };
        let _ = socket
            .send_to(&serde_json::to_vec(&a).unwrap_or_default(), from)
            .await;
    }
}

fn targets(port: u16) -> Vec<SocketAddr> {
    let mut ips = vec![Ipv4Addr::BROADCAST];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = i.addr {
            ips.extend(a.broadcast);
            if a.ip.is_loopback() {
                // Other stations on this computer.
                ips.push(Ipv4Addr::new(127, 255, 255, 255));
            }
        }
    }
    ips.sort();
    ips.dedup();
    ips.into_iter().map(|ip| (ip, port).into()).collect()
}

/// Ask all networks of this computer and collect answers for `wait`.
pub async fn ask(port: u16, gruppe: Option<String>, wait: Duration) -> Vec<(SocketAddr, Answer)> {
    let nonce = super::random_hex::<8>();
    let run = async {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        socket.set_broadcast(true)?;
        let q = serde_json::to_vec(&Question {
            messbar_frage: nonce.clone(),
            gruppe,
        })?;
        let mut found = BTreeMap::new();
        let end = tokio::time::Instant::now() + wait;
        let mut buf = [0; 1024];
        // Twice: single packets get lost in a busy WLAN.
        for round in 1..=2 {
            for t in targets(port) {
                let _ = socket.send_to(&q, t).await;
            }
            let until = if round == 1 { end - wait / 2 } else { end };
            while let Ok(r) = tokio::time::timeout_at(until, socket.recv_from(&mut buf)).await {
                let Ok((n, from)) = r else { continue };
                if let Ok(mut a) = serde_json::from_slice::<Answer>(&buf[..n]) {
                    if a.messbar_antwort == nonce && found.len() < 200 {
                        a.name = super::clean_name(&a.name);
                        let ip: IpAddr = from.ip();
                        // The first answer wins: it came the shortest way.
                        found
                            .entry(a.id.clone())
                            .or_insert((SocketAddr::new(ip, a.port), a));
                    }
                }
            }
        }
        io::Result::Ok(found.into_values().collect())
    };
    run.await.unwrap_or_else(|e| {
        tracing::warn!("Stationssuche: {e}");
        Vec::new()
    })
}
