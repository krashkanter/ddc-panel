use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const PORT: u16 = 47_113;
const SHOW: &str = "show";
const SET: &str = "set";
const MAX_MESSAGE: u64 = 4096;

/// What another process asks the running instance to do.
#[derive(Debug, PartialEq)]
pub enum Request {
    Show,
    /// The command line changed these values on the monitor with this key.
    Set { key: String, values: BTreeMap<u8, u16> },
}

fn encode_set(key: &str, values: &BTreeMap<u8, u16>) -> String {
    let mut message = format!("{SET}\n{key}");
    for (code, value) in values {
        message.push_str(&format!("\n{code}={value}"));
    }
    message
}

fn decode(message: &str) -> Option<Request> {
    if message == SHOW {
        return Some(Request::Show);
    }
    let mut lines = message.split('\n');
    if lines.next()? != SET {
        return None;
    }
    let key = lines.next()?.to_owned();
    let values = lines
        .map(|l| l.split_once('=').and_then(|(c, v)| Some((c.parse().ok()?, v.parse().ok()?))))
        .collect::<Option<_>>()?;
    Some(Request::Set { key, values })
}

fn send(message: &str) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], PORT));
    TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .and_then(|mut s| s.write_all(message.as_bytes()))
        .is_ok()
}

/// Tells the running app, if there is one, so its sliders and restore values keep up.
pub fn notify_set(key: &str, values: &BTreeMap<u8, u16>) {
    send(&encode_set(key, values));
}

pub enum Claim {
    Primary(Option<Receiver<Request>>),
    Secondary,
}

/// Keeps a single running instance; a second launch asks the first one to show itself.
pub fn claim(wait: Duration) -> Claim {
    let addr = SocketAddr::from(([127, 0, 0, 1], PORT));
    let deadline = Instant::now() + wait;
    loop {
        match TcpListener::bind(addr) {
            Ok(listener) => {
                let (tx, rx) = mpsc::channel();
                thread::Builder::new()
                    .name("instance".into())
                    .spawn(move || {
                        for stream in listener.incoming().flatten() {
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                            let mut message = String::new();
                            if stream.take(MAX_MESSAGE).read_to_string(&mut message).is_err() {
                                continue;
                            }
                            let Some(request) = decode(&message) else { continue };
                            if tx.send(request).is_err() {
                                return;
                            }
                        }
                    })
                    .ok();
                return Claim::Primary(Some(rx));
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(250)),
            Err(_) => {
                return if send(SHOW) { Claim::Secondary } else { Claim::Primary(None) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        let values = BTreeMap::from([(16, 40), (18, 50)]);
        let set = Request::Set { key: "BNQ-GW2291-1".into(), values: values.clone() };
        assert_eq!(decode(&encode_set("BNQ-GW2291-1", &values)), Some(set));
        assert_eq!(decode("show"), Some(Request::Show));
        assert_eq!(decode("set\nkey\n16=x"), None);
        assert_eq!(decode("GET / HTTP/1.1"), None);
    }
}
