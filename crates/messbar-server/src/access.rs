//! Access code for clients in the network. The computer the station runs on
//! needs none.
//!
//! The code is short, so wrong attempts are limited for all clients together.
//! After the right one the browser keeps a cookie with a random token that is
//! valid until the program ends. The connection itself is plain HTTP: whoever
//! can listen in on the network can also see code and cookie.

use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::ConnectInfo;
use axum::http::request::Parts;
use axum::http::{header, uri::Authority};

const WRONG_PER_MINUTE: usize = 10;
const MINUTE: Duration = Duration::from_secs(60);

pub struct Access {
    code: String,
    token: String,
    /// Cookies do not distinguish ports, but stations do.
    cookie: String,
    wrong: Mutex<Vec<Instant>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    WrongCode,
    TooMany,
}

/// Spaces and case do not matter when typing.
fn normal(code: &str) -> String {
    let c = code.chars().filter(|c| c.is_alphanumeric());
    c.flat_map(char::to_lowercase).collect()
}

impl Access {
    /// `code`: chosen by the user, otherwise a random one.
    pub fn new(code: Option<&str>, port: u16) -> Result<Self, &'static str> {
        let code = match code {
            Some(c) => normal(c),
            None => crate::mesh::new_code(),
        };
        if code.chars().count() < 6 {
            return Err("Der Zugangscode braucht mindestens sechs Buchstaben oder Ziffern");
        }
        Ok(Self {
            code,
            token: crate::mesh::random_hex::<16>(),
            cookie: format!("messbar_{port}"),
            wrong: Mutex::default(),
        })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Check a typed code. Returns the value for `Set-Cookie`.
    pub fn enter(&self, typed: &str) -> Result<String, Refused> {
        self.enter_at(typed, Instant::now())
    }

    fn enter_at(&self, typed: &str, now: Instant) -> Result<String, Refused> {
        let mut wrong = self.wrong.lock().unwrap_or_else(|e| e.into_inner());
        wrong.retain(|t| now.duration_since(*t) < MINUTE);
        // Also the right code: otherwise guessing could simply go on.
        if wrong.len() >= WRONG_PER_MINUTE {
            return Err(Refused::TooMany);
        }
        if normal(typed) != self.code {
            wrong.push(now);
            return Err(Refused::WrongCode);
        }
        Ok(format!(
            "{}={}; Path=/; HttpOnly; SameSite=Strict",
            self.cookie, self.token
        ))
    }

    pub fn allows(&self, parts: &Parts) -> bool {
        is_local(parts) || self.has_cookie(parts)
    }

    fn has_cookie(&self, parts: &Parts) -> bool {
        parts
            .headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|c| c.trim().split_once('='))
            .any(|(name, value)| name == self.cookie && value == self.token)
    }
}

/// The request names the station by address or as `localhost`. A foreign web
/// page could point its own host name at this station.
pub fn plain_host(parts: &Parts) -> bool {
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse::<Authority>().ok());
    host.is_some_and(|h| {
        let h = h.host().trim_matches(['[', ']']);
        h == "localhost" || h.parse::<IpAddr>().is_ok()
    })
}

/// The request comes from the computer the station runs on.
pub fn is_local(parts: &Parts) -> bool {
    let from = parts.extensions.get::<ConnectInfo<SocketAddr>>();
    plain_host(parts) && from.is_some_and(|c| c.0.ip().to_canonical().is_loopback())
}

/// IPv4 addresses of this computer in the network, without those of
/// containers, virtual machines and the mobile network.
pub fn own_ips() -> Vec<IpAddr> {
    const NOT_LAN: [&str; 8] = [
        "docker", "podman", "br-", "veth", "virbr", "vmnet", "rmnet", "ccmni",
    ];
    let all = if_addrs::get_if_addrs().unwrap_or_default();
    all.into_iter()
        .filter(|i| !NOT_LAN.iter().any(|n| i.name.starts_with(n)))
        .map(|i| i.ip())
        .filter(|ip| matches!(ip, IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local()))
        .collect()
}

/// Addresses under which other devices reach the station.
pub fn addresses(listen: SocketAddr) -> Vec<String> {
    let ips = if listen.ip().is_unspecified() {
        own_ips()
    } else if listen.ip().is_loopback() {
        Vec::new()
    } else {
        vec![listen.ip()]
    };
    ips.into_iter()
        .map(|ip| format!("http://{}", SocketAddr::new(ip, listen.port())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_codes_are_limited() {
        let a = Access::new(Some("Physik 7b"), 8080).unwrap();
        let t = Instant::now();
        assert!(a.enter_at(" physik7B ", t).is_ok());
        for _ in 0..WRONG_PER_MINUTE {
            assert_eq!(a.enter_at("physik7c", t), Err(Refused::WrongCode));
        }
        assert_eq!(a.enter_at("physik7b", t), Err(Refused::TooMany));
        assert!(a.enter_at("physik7b", t + MINUTE).is_ok());
    }

    #[test]
    fn codes() {
        assert!(Access::new(Some("12 34-5"), 1).is_err());
        let a = Access::new(None, 1).unwrap();
        assert_eq!(a.code().len(), 6);
        assert_ne!(a.token, Access::new(None, 1).unwrap().token);
    }

    #[test]
    fn addresses_only_if_reachable() {
        assert!(addresses("127.0.0.1:80".parse().unwrap()).is_empty());
        let one = addresses("192.168.1.2:8080".parse().unwrap());
        assert_eq!(one, ["http://192.168.1.2:8080"]);
    }
}
