//! Encrypted connection between two stations.
//!
//! Members of a group prove to each other that they know the group key
//! (Noise `NNpsk0`: the key as pre-shared key, fresh Diffie-Hellman keys per
//! connection). A new station only has the short pairing code. SPAKE2 turns
//! it into a strong key, so listening in or answering in place of the other
//! station does not allow trying out codes: every guess costs an attempt.
//!
//! On the wire: a preface in plain text, the handshake, then encrypted
//! messages, each split into parts of at most 64 KiB.

use std::io;
use std::sync::Arc;

use snow::StatelessTransportState;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

const MAGIC: &[u8; 8] = b"MBVERB01";
const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
const MEMBER: u8 = 0;
const JOIN: u8 = 1;
const TAG: usize = 16;
const PART: usize = 65535 - TAG - 1;
/// Largest message. Files travel in small pieces, lists stay far below.
const MAX_MESSAGE: usize = 16 << 20;

pub type Key = [u8; 32];
pub type GroupId = [u8; 16];

fn bad(what: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

pub struct Sender {
    stream: OwnedWriteHalf,
    noise: Arc<StatelessTransportState>,
    nonce: u64,
}

pub struct Receiver {
    stream: OwnedReadHalf,
    noise: Arc<StatelessTransportState>,
    nonce: u64,
}

impl Sender {
    pub fn local_addr(&self) -> io::Result<std::net::SocketAddr> {
        self.stream.local_addr()
    }

    pub async fn send(&mut self, message: &[u8]) -> io::Result<()> {
        let mut parts = message.chunks(PART).peekable();
        let mut plain = Vec::with_capacity(PART.min(message.len()) + 1);
        let mut wire = vec![0; 2 + 65535];
        loop {
            let part = parts.next().unwrap_or_default();
            let last = parts.peek().is_none();
            plain.clear();
            plain.push(last as u8);
            plain.extend_from_slice(part);
            let n = self
                .noise
                .write_message(self.nonce, &plain, &mut wire[2..])
                .map_err(bad)?;
            self.nonce += 1;
            wire[..2].copy_from_slice(&(n as u16).to_be_bytes());
            self.stream.write_all(&wire[..2 + n]).await?;
            if last {
                return Ok(());
            }
        }
    }
}

impl Receiver {
    pub async fn recv(&mut self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut plain = vec![0; 65535];
        loop {
            let wire = read_part(&mut self.stream).await?;
            let n = self
                .noise
                .read_message(self.nonce, &wire, &mut plain)
                .map_err(bad)?;
            self.nonce += 1;
            let Some((&last, part)) = plain[..n].split_first() else {
                return Err(bad("leerer Teil"));
            };
            if out.len() + part.len() > MAX_MESSAGE {
                return Err(bad("Nachricht zu groß"));
            }
            out.extend_from_slice(part);
            if last != 0 {
                return Ok(out);
            }
        }
    }
}

async fn read_part(r: &mut (impl AsyncReadExt + Unpin)) -> io::Result<Vec<u8>> {
    let mut buf = vec![0; r.read_u16().await? as usize];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

async fn write_part(w: &mut (impl AsyncWriteExt + Unpin), data: &[u8]) -> io::Result<()> {
    let mut wire = (data.len() as u16).to_be_bytes().to_vec();
    wire.extend_from_slice(data);
    w.write_all(&wire).await
}

fn builder<'a>(key: &'a Key, prologue: &'a [u8]) -> Result<snow::Builder<'a>, snow::Error> {
    snow::Builder::new(NOISE.parse()?)
        .prologue(prologue)?
        .psk(0, key)
}

fn split(stream: TcpStream, state: snow::HandshakeState) -> io::Result<(Sender, Receiver)> {
    let noise = Arc::new(state.into_stateless_transport_mode().map_err(bad)?);
    let (r, w) = stream.into_split();
    Ok((
        Sender {
            stream: w,
            noise: Arc::clone(&noise),
            nonce: 0,
        },
        Receiver {
            stream: r,
            noise,
            nonce: 0,
        },
    ))
}

async fn initiate(
    mut stream: TcpStream,
    key: &Key,
    prologue: &[u8],
) -> io::Result<(Sender, Receiver)> {
    let mut noise = builder(key, prologue)
        .and_then(|b| b.build_initiator())
        .map_err(bad)?;
    let mut buf = [0; 256];
    let n = noise.write_message(&[], &mut buf).map_err(bad)?;
    write_part(&mut stream, &buf[..n]).await?;
    let answer = read_part(&mut stream).await?;
    noise.read_message(&answer, &mut buf).map_err(bad)?;
    split(stream, noise)
}

async fn respond(
    mut stream: TcpStream,
    key: &Key,
    prologue: &[u8],
) -> io::Result<(Sender, Receiver)> {
    let mut noise = builder(key, prologue)
        .and_then(|b| b.build_responder())
        .map_err(bad)?;
    let mut buf = [0; 256];
    let first = read_part(&mut stream).await?;
    // Fails unless the other side has the same key.
    noise.read_message(&first, &mut buf).map_err(bad)?;
    let n = noise.write_message(&[], &mut buf).map_err(bad)?;
    write_part(&mut stream, &buf[..n]).await?;
    split(stream, noise)
}

/// Connect as a member of the group.
pub async fn connect(
    mut stream: TcpStream,
    group: &GroupId,
    key: &Key,
) -> io::Result<(Sender, Receiver)> {
    let _ = stream.set_nodelay(true);
    let mut preface = MAGIC.to_vec();
    preface.push(MEMBER);
    preface.extend_from_slice(group);
    stream.write_all(&preface).await?;
    initiate(stream, key, &preface).await
}

fn pake(code: &str, initiator: bool) -> (Spake2<Ed25519Group>, Vec<u8>) {
    let (pw, a, b) = (
        Password::new(code.as_bytes()),
        Identity::new(b"messbar neu"),
        Identity::new(b"messbar verbund"),
    );
    if initiator {
        Spake2::start_a(&pw, &a, &b)
    } else {
        Spake2::start_b(&pw, &a, &b)
    }
}

fn pake_key(state: Spake2<Ed25519Group>, theirs: &[u8]) -> io::Result<Key> {
    let key = state
        .finish(theirs)
        .map_err(|e| bad(format!("Kopplung: {e:?}")))?;
    key.try_into().map_err(|_| bad("Kopplung: Schlüssellänge"))
}

/// Connect as a new station with the pairing code.
pub async fn join(mut stream: TcpStream, code: &str) -> io::Result<(Sender, Receiver)> {
    let mut prologue = MAGIC.to_vec();
    prologue.push(JOIN);
    stream.write_all(&prologue).await?;
    let (state, mine) = pake(code, true);
    write_part(&mut stream, &mine).await?;
    let theirs = read_part(&mut stream).await?;
    let key = pake_key(state, &theirs)?;
    initiate(stream, &key, &prologue).await
}

pub enum Accepted {
    Member(Sender, Receiver),
    /// A new station that knows the pairing code.
    Joining(Sender, Receiver),
}

/// Answer an incoming connection. `code` is asked only when someone wants to
/// join; it returns the current pairing code and counts the attempt.
pub async fn accept(
    mut stream: TcpStream,
    group: &GroupId,
    key: &Key,
    code: impl FnOnce() -> Option<String>,
) -> io::Result<Accepted> {
    let _ = stream.set_nodelay(true);
    let mut preface = vec![0; MAGIC.len() + 1];
    stream.read_exact(&mut preface).await?;
    if &preface[..MAGIC.len()] != MAGIC {
        return Err(bad("keine Messbar-Station"));
    }
    match preface[MAGIC.len()] {
        MEMBER => {
            let mut theirs = [0; 16];
            stream.read_exact(&mut theirs).await?;
            if &theirs != group {
                return Err(bad("anderer Verbund"));
            }
            preface.extend_from_slice(&theirs);
            let (s, r) = respond(stream, key, &preface).await?;
            Ok(Accepted::Member(s, r))
        }
        JOIN => {
            let theirs = read_part(&mut stream).await?;
            let code = code().ok_or_else(|| bad("Beitritt nicht offen"))?;
            let (state, mine) = pake(&code, false);
            write_part(&mut stream, &mine).await?;
            let key = pake_key(state, &theirs)?;
            let (s, r) = respond(stream, &key, &preface).await?;
            Ok(Accepted::Joining(s, r))
        }
        _ => Err(bad("unbekannte Anfrage")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).await.unwrap();
        (c, l.accept().await.unwrap().0)
    }

    #[tokio::test]
    async fn long_messages_both_ways() {
        let (c, s) = pair().await;
        let (group, key) = ([1; 16], [2; 32]);
        let (a, b) = tokio::join!(connect(c, &group, &key), accept(s, &group, &key, || None));
        let (mut a_tx, mut a_rx) = a.unwrap();
        let Accepted::Member(mut b_tx, mut b_rx) = b.unwrap() else {
            panic!("Mitglied erwartet")
        };
        for n in [0, 1, PART, PART + 1, 300_000] {
            let msg: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let (s, r) = tokio::join!(a_tx.send(&msg), b_rx.recv());
            s.unwrap();
            assert_eq!(r.unwrap(), msg);
        }
        b_tx.send(b"zurueck").await.unwrap();
        assert_eq!(a_rx.recv().await.unwrap(), b"zurueck");
    }

    #[tokio::test]
    async fn only_with_key_or_code() {
        let (group, key) = ([1; 16], [2; 32]);
        let (c, s) = pair().await;
        let (a, b) = tokio::join!(
            connect(c, &group, &[3; 32]),
            accept(s, &group, &key, || None)
        );
        assert!(a.is_err() && b.is_err());

        for (typed, ok) in [("123456", true), ("123457", false)] {
            let (c, s) = pair().await;
            let (a, b) = tokio::join!(
                join(c, typed),
                accept(s, &group, &key, || Some("123456".into()))
            );
            assert_eq!(a.is_ok(), ok);
            assert_eq!(matches!(b, Ok(Accepted::Joining(..))), ok);
        }

        let (c, s) = pair().await;
        let (a, b) = tokio::join!(join(c, "123456"), accept(s, &group, &key, || None));
        assert!(a.is_err() && b.is_err());
    }
}
