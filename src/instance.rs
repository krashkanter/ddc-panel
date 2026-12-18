use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const PORT: u16 = 47_113;
const SHOW: &[u8] = b"show";

pub enum Claim {
    Primary(Option<Receiver<()>>),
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
                            let mut stream = stream;
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                            let mut buf = [0u8; 8];
                            let n = stream.read(&mut buf).unwrap_or(0);
                            if &buf[..n] == SHOW && tx.send(()).is_err() {
                                return;
                            }
                        }
                    })
                    .ok();
                return Claim::Primary(Some(rx));
            }
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(250)),
            Err(_) => {
                let sent = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
                    .and_then(|mut s| s.write_all(SHOW))
                    .is_ok();
                return if sent { Claim::Secondary } else { Claim::Primary(None) };
            }
        }
    }
}
