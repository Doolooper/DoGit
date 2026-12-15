//! One DoGit at a time. The first copy listens on a localhost TCP port and
//! writes `port token` to `instance.txt` in the settings folder. A later
//! launch reads that file, sends the repository it was started with (or
//! nothing: just show the window), waits for "ok" and exits.
//!
//! TCP because the standard library has it on every system, so no new
//! dependency; the token, in a file only this user can read, keeps other
//! programs from talking to DoGit. A stale file (DoGit crashed, or the port
//! now belongs to something else) costs at most the timeouts below, after
//! which the new launch becomes the first copy and rewrites the file.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const FILE: &str = "instance.txt";
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const REPLY_TIMEOUT: Duration = Duration::from_secs(1);
/// A request is two short lines; anything longer is not DoGit.
const MAX_REQUEST: u64 = 64 * 1024;

/// What a later launch asks the running copy to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Show,
    Open(PathBuf),
}

pub enum Start {
    /// Another copy is running and took the request: exit.
    Handed,
    /// This is the only copy. `None` if it could not listen (no settings
    /// folder, no port); it then runs on its own as before.
    First(Option<Listener>),
}

/// Hand `request` to a running copy, or become the one that listens.
pub fn start(dir: &Path, request: &Request) -> Start {
    if hand_off(dir, request).is_some() {
        return Start::Handed;
    }
    Start::First(Listener::new(dir))
}

fn hand_off(dir: &Path, request: &Request) -> Option<()> {
    let text = fs::read_to_string(dir.join(FILE)).ok()?;
    let (port, token) = parse_file(&text)?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(REPLY_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(REPLY_TIMEOUT)).ok()?;
    stream.write_all(encode(&token, request).as_bytes()).ok()?;
    stream.shutdown(std::net::Shutdown::Write).ok()?; // end of request
    let mut reply = String::new();
    BufReader::new(stream.take(16)).read_line(&mut reply).ok()?;
    (reply.trim_end() == "ok").then_some(())
}

/// The running copy's socket. Dropping it removes `instance.txt` if the
/// file is still ours.
pub struct Listener {
    socket: TcpListener,
    token: String,
    file: PathBuf,
}

impl Listener {
    fn new(dir: &Path) -> Option<Listener> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = socket.local_addr().ok()?.port();
        let token = new_token();
        fs::create_dir_all(dir).ok()?;
        let file = dir.join(FILE);
        write_private(&file, &format!("{port} {token}\n")).ok()?;
        Some(Listener { socket, token, file })
    }

    /// Answer later launches on a thread. Each request is sent to the
    /// returned channel, then `wake` is called (the app passes egui's
    /// `request_repaint`, which also reaches `App::logic` while hidden).
    pub fn serve(&self, wake: impl Fn() + Send + 'static) -> Option<Receiver<Request>> {
        let socket = self.socket.try_clone().ok()?;
        let token = self.token.clone();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("dogit-instance".into())
            .spawn(move || {
                for stream in socket.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
                    let mut text = String::new();
                    if (&mut stream).take(MAX_REQUEST).read_to_string(&mut text).is_err() {
                        continue;
                    }
                    let Some(request) = decode(&token, &text) else { continue };
                    if tx.send(request).is_err() {
                        break; // the app is gone
                    }
                    wake();
                    let _ = stream.write_all(b"ok\n");
                }
            })
            .ok()?;
        Some(rx)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let ours = fs::read_to_string(&self.file).ok().and_then(|t| parse_file(&t)).is_some_and(|(_, token)| token == self.token);
        if ours {
            let _ = fs::remove_file(&self.file);
        }
    }
}

fn parse_file(text: &str) -> Option<(u16, String)> {
    let mut parts = text.split_whitespace();
    let port = parts.next()?.parse().ok()?;
    let token = parts.next()?.to_string();
    Some((port, token))
}

/// `DoGit <token>` then the repository path (empty to just show), one per line.
fn encode(token: &str, request: &Request) -> String {
    let path = match request {
        Request::Show => String::new(),
        Request::Open(path) => path.to_string_lossy().into_owned(),
    };
    format!("DoGit {token}\n{path}\n")
}

fn decode(token: &str, text: &str) -> Option<Request> {
    let mut lines = text.lines();
    if lines.next()? != format!("DoGit {token}") {
        return None;
    }
    let path = lines.next().unwrap_or("");
    Some(if path.is_empty() { Request::Show } else { Request::Open(PathBuf::from(path)) })
}

/// 128 random bits from the standard library's per-process hash keys
/// (seeded by the system), mixed with the time and process id.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let half = |salt: u64| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// Write a file only this user can read (Unix; on Windows the settings
/// folder under %APPDATA% is already private to the user).
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dogit-instance-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn requests_round_trip_and_need_the_token() {
        let open = Request::Open(PathBuf::from("/work/my repo"));
        assert_eq!(decode("abc", &encode("abc", &open)), Some(open.clone()));
        assert_eq!(decode("abc", &encode("abc", &Request::Show)), Some(Request::Show));
        assert_eq!(decode("abc", &encode("xyz", &open)), None);
        assert_eq!(decode("abc", "GET / HTTP/1.1\r\n"), None);
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().len(), 32);
    }

    #[test]
    fn a_second_launch_hands_over_and_the_first_gets_it() {
        let dir = temp_dir("handoff");
        let Start::First(Some(listener)) = start(&dir, &Request::Show) else { panic!("first launch should listen") };
        let (woke_tx, woke_rx) = channel();
        let requests = listener.serve(move || woke_tx.send(()).unwrap()).unwrap();

        let open = Request::Open(PathBuf::from("/work/api"));
        assert!(matches!(start(&dir, &open), Start::Handed));
        assert_eq!(requests.recv_timeout(Duration::from_secs(5)), Ok(open));
        woke_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(start(&dir, &Request::Show), Start::Handed));
        assert_eq!(requests.recv_timeout(Duration::from_secs(5)), Ok(Request::Show));

        // A wrong token is ignored, and the sender is not told "ok".
        let (port, _) = parse_file(&fs::read_to_string(dir.join(FILE)).unwrap()).unwrap();
        fs::write(dir.join(FILE), format!("{port} wrong\n")).unwrap();
        assert!(matches!(start(&dir, &Request::Show), Start::First(Some(_))));
        assert!(requests.try_recv().is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_file_is_replaced_and_removed_on_exit() {
        let dir = temp_dir("stale");
        fs::create_dir_all(&dir).unwrap();
        // A port nothing listens on: bind one, then let it go.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap().local_addr().unwrap().port();
        fs::write(dir.join(FILE), format!("{port} old\n")).unwrap();
        let Start::First(Some(listener)) = start(&dir, &Request::Show) else { panic!("stale file should not stop the launch") };
        assert!(fs::read_to_string(dir.join(FILE)).unwrap().contains(&listener.token));
        drop(listener);
        assert!(!dir.join(FILE).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
