//! A small HTTP client for scanners. They are odd servers: wrong lengths, chunks without an end,
//! connections that break, answers that take a minute. Everything here can be cancelled at once.

use super::tls;
use crate::{Cancel, Trouble};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// How often a waiting read looks at the cancel switch.
pub(crate) const TICK: Duration = Duration::from_millis(60);

/// A connection, plain or encrypted. A read that has nothing yet returns `WouldBlock` or `TimedOut`
/// after about one [`TICK`].
pub(crate) trait Wire: Read + Write + Send {}
impl<T: Read + Write + Send> Wire for T {}

/// Where a scanner's pages are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Site {
    pub host: String,
    pub address: Option<IpAddr>,
    pub port: u16,
    pub secure: bool,
}

impl Site {
    fn host_header(&self) -> String {
        let h = self.host.trim_end_matches('.');
        let h = if h.contains(':') { format!("[{h}]") } else { h.to_string() };
        if self.port == if self.secure { 443 } else { 80 } { h } else { format!("{h}:{}", self.port) }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Head {
    pub status: u16,
    pub headers: Vec<(String, String)>,
}
impl Head {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }
    /// How long the scanner asks us to wait.
    pub fn retry_after(&self) -> Option<Duration> {
        self.get("retry-after")?.trim().parse::<u64>().ok().map(|s| Duration::from_secs(s.min(30)))
    }
}

/// Where the answer's bytes go, piece by piece.
pub(crate) type Sink<'a> = &'a mut dyn FnMut(&Head, &[u8]);

struct Line {
    wire: Box<dyn Wire>,
    buf: Vec<u8>,
    at: usize,
}

pub(crate) struct Client {
    pub site: Site,
    pub cancel: Cancel,
    /// Longest silence before giving up.
    pub patience: Duration,
    /// Kept open between requests, because greeting some scanners securely takes seconds.
    kept: Option<Line>,
}

enum Broken {
    /// Nothing came back at all: a kept connection had gone stale.
    Stale,
    Trouble(Trouble),
}
impl From<Trouble> for Broken {
    fn from(t: Trouble) -> Self {
        Broken::Trouble(t)
    }
}

impl Client {
    pub fn new(site: Site, cancel: &Cancel, patience: Duration) -> Self {
        Self { site, cancel: cancel.clone(), patience, kept: None }
    }

    /// Ask, and collect the whole answer.
    pub fn fetch(&mut self, method: &str, path: &str, body: Option<&str>) -> Result<(Head, Vec<u8>), Trouble> {
        let mut all = vec![];
        let head = self.call(method, path, body, &mut |_, b| {
            // An answer that is not a page is never this long.
            if all.len() < 4 << 20 {
                all.extend_from_slice(b);
            }
        })?;
        Ok((head, all))
    }

    /// Ask, and hand the answer over as it comes.
    pub fn call(&mut self, method: &str, path: &str, body: Option<&str>, sink: Sink) -> Result<Head, Trouble> {
        self.cancel.check()?;
        // A scan is only ever started on a fresh connection, so that it cannot start twice.
        if body.is_none()
            && let Some(line) = self.kept.take()
        {
            match self.exchange(line, method, path, body, sink) {
                Ok(h) => return Ok(h),
                Err(Broken::Trouble(t)) => return Err(t),
                Err(Broken::Stale) => {}
            }
        }
        self.kept = None;
        let line = Line { wire: self.connect()?, buf: Vec::with_capacity(1 << 16), at: 0 };
        self.exchange(line, method, path, body, sink).map_err(|b| match b {
            Broken::Stale => Trouble::Dropped,
            Broken::Trouble(t) => t,
        })
    }

    fn connect(&self) -> Result<Box<dyn Wire>, Trouble> {
        let tcp = dial(&self.site, &self.cancel, self.patience.min(Duration::from_secs(6)))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(TICK));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(10)));
        if self.site.secure { tls::wrap(tcp, self.site.host.trim_end_matches('.'), &self.cancel) } else { Ok(Box::new(tcp)) }
    }

    fn exchange(&mut self, mut line: Line, method: &str, path: &str, body: Option<&str>, sink: Sink) -> Result<Head, Broken> {
        let mut ask = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Platen/1\r\nAccept: */*\r\nConnection: {}\r\n",
            self.site.host_header(),
            if self.site.secure { "keep-alive" } else { "close" }
        );
        if let Some(b) = body {
            ask += &format!("Content-Type: text/xml\r\nContent-Length: {}\r\n", b.len());
        }
        ask += "\r\n";
        ask += body.unwrap_or("");
        if line.wire.write_all(ask.as_bytes()).and_then(|_| line.wire.flush()).is_err() {
            return Err(Broken::Stale);
        }
        let head = loop {
            let h = self.head(&mut line)?;
            // "Carry on" and other notes come before the real answer.
            if h.status >= 200 {
                break h;
            }
        };
        let clean_end = self.body(&mut line, method, &head, sink)?;
        let close = head.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        if self.site.secure && clean_end && !close && line.at == line.buf.len() {
            line.buf.clear();
            line.at = 0;
            self.kept = Some(line);
        }
        Ok(head)
    }

    /// Get more bytes. `Ok(false)` at the end of the connection.
    fn more(&self, line: &mut Line, patience: Duration) -> Result<bool, Trouble> {
        if line.at > 0 {
            line.buf.drain(..line.at);
            line.at = 0;
        }
        let start = Instant::now();
        let old = line.buf.len();
        line.buf.resize(old + (1 << 16), 0);
        let got = loop {
            if let Err(t) = self.cancel.check() {
                break Err(t);
            }
            match line.wire.read(&mut line.buf[old..]) {
                Ok(n) => break Ok(n),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                    if start.elapsed() > patience {
                        break Err(Trouble::Asleep);
                    }
                }
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break Ok(0),
                Err(_) => break Err(Trouble::Dropped),
            }
        };
        line.buf.truncate(old + *got.as_ref().unwrap_or(&0));
        got.map(|n| n > 0)
    }

    /// One line of text without its end. `None` when the connection ended first.
    fn text(&self, line: &mut Line) -> Result<Option<String>, Trouble> {
        loop {
            if let Some(n) = line.buf[line.at..].iter().position(|b| *b == b'\n') {
                let s = String::from_utf8_lossy(&line.buf[line.at..line.at + n]).trim_end_matches('\r').to_string();
                line.at += n + 1;
                return Ok(Some(s));
            }
            if line.buf.len() - line.at > 1 << 16 {
                return Err(Trouble::Strange("a line without an end".into()));
            }
            if !self.more(line, self.patience)? {
                return Ok(None);
            }
        }
    }

    fn head(&self, line: &mut Line) -> Result<Head, Broken> {
        // Some servers send an empty line first.
        let mut first = String::new();
        for _ in 0..4 {
            match self.text(line) {
                Ok(Some(s)) => first = s,
                Ok(None) => return Err(Broken::Stale),
                // Reset before a single byte: the same as a connection that has ended.
                Err(Trouble::Dropped) if line.buf.is_empty() => return Err(Broken::Stale),
                Err(t) => return Err(t.into()),
            }
            if !first.trim().is_empty() {
                break;
            }
        }
        let status = first
            .strip_prefix("HTTP/")
            .and_then(|s| s.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Trouble::Strange(first.chars().take(60).collect()))?;
        let mut head = Head { status, headers: vec![] };
        while let Some(s) = self.text(line)? {
            if s.is_empty() {
                return Ok(head);
            }
            if s.starts_with([' ', '\t']) {
                if let Some(h) = head.headers.last_mut() {
                    h.1.push(' ');
                    h.1.push_str(s.trim());
                }
            } else if let Some((n, v)) = s.split_once(':') {
                head.headers.push((n.trim().into(), v.trim().into()));
            }
        }
        // Ended inside the headers: use what is there.
        Ok(head)
    }

    /// Read the answer itself. `true` when its end was clear, so the connection can be used again.
    fn body(&self, line: &mut Line, method: &str, head: &Head, sink: Sink) -> Result<bool, Trouble> {
        if method == "HEAD" || matches!(head.status, 204 | 304) {
            return Ok(true);
        }
        let chunked = head.get("transfer-encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked"));
        if chunked {
            return self.chunks(line, head, sink);
        }
        let Some(length) = head.get("content-length").and_then(|l| l.trim().parse::<u64>().ok()) else {
            // Until the connection ends.
            loop {
                if line.at < line.buf.len() {
                    sink(head, &line.buf[line.at..]);
                    line.at = line.buf.len();
                }
                match self.more(line, self.patience) {
                    Ok(true) => {}
                    Ok(false) | Err(Trouble::Dropped) => return Ok(false),
                    Err(t) => return Err(t),
                }
            }
        };
        let mut left = length;
        while left > 0 {
            if line.at == line.buf.len() {
                match self.more(line, self.patience) {
                    Ok(true) => {}
                    // Shorter than announced. Whether that matters is seen from the page itself.
                    Ok(false) | Err(Trouble::Dropped) => return Ok(false),
                    Err(t) => return Err(t),
                }
            }
            let n = (line.buf.len() - line.at).min(left as usize);
            sink(head, &line.buf[line.at..line.at + n]);
            line.at += n;
            left -= n as u64;
        }
        // Longer than announced: some scanners send the length of the page before it was packed. The
        // rest, if there is one, follows at once.
        if head.get("content-type").is_some_and(|t| t.starts_with("image/")) && head.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close")) {
            loop {
                if line.at < line.buf.len() {
                    sink(head, &line.buf[line.at..]);
                    line.at = line.buf.len();
                }
                match self.more(line, Duration::from_millis(400)) {
                    Ok(true) => {}
                    Err(Trouble::Cancelled) => return Err(Trouble::Cancelled),
                    _ => return Ok(false),
                }
            }
        }
        Ok(true)
    }

    fn chunks(&self, line: &mut Line, head: &Head, sink: Sink) -> Result<bool, Trouble> {
        let gone = |t: Trouble| if t == Trouble::Dropped { Ok(false) } else { Err(t) };
        loop {
            let size = match self.text(line) {
                Ok(Some(s)) if s.trim().is_empty() => continue,
                Ok(Some(s)) => s,
                Ok(None) => return Ok(false),
                Err(t) => return gone(t),
            };
            let digits = size.split(';').next().unwrap_or("").trim().trim_start_matches("0x");
            let Ok(mut left) = usize::from_str_radix(digits, 16) else {
                return Err(Trouble::Strange(format!("chunk {}", size.chars().take(20).collect::<String>())));
            };
            if left == 0 {
                // Notes after the last chunk, up to an empty line. Do not wait long for it.
                loop {
                    match self.text(line) {
                        Ok(Some(s)) if s.is_empty() => return Ok(true),
                        Ok(Some(_)) => {}
                        Ok(None) => return Ok(false),
                        Err(t) => return gone(t),
                    }
                }
            }
            while left > 0 {
                if line.at == line.buf.len() {
                    match self.more(line, self.patience) {
                        Ok(true) => {}
                        Ok(false) => return Ok(false),
                        Err(t) => return gone(t),
                    }
                }
                let n = (line.buf.len() - line.at).min(left);
                sink(head, &line.buf[line.at..line.at + n]);
                line.at += n;
                left -= n;
            }
        }
    }
}

/// Connect to the first address that answers. The address known from last time goes first; when it does
/// not answer at once, the scanner's name is looked up meanwhile.
fn dial(site: &Site, cancel: &Cancel, patience: Duration) -> Result<TcpStream, Trouble> {
    enum News {
        Names(Vec<SocketAddr>),
        Wire(io::Result<TcpStream>),
    }
    let (tx, rx) = channel();
    // Looking up a name and connecting cannot be interrupted, so they happen on threads that are left
    // behind when somebody cancels or another address answers first.
    let connect = |a: SocketAddr| {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send(News::Wire(TcpStream::connect_timeout(&a, patience))));
    };
    let mut tried: Vec<SocketAddr> = vec![];
    if let Some(a) = site.address {
        tried.push(SocketAddr::new(a, site.port));
        connect(tried[0]);
    }
    let mut waiting = tried.len();
    let mut trouble = Trouble::OutOfReach;
    let (start, mut asked, mut named) = (Instant::now(), None, false);
    loop {
        cancel.check()?;
        if asked.is_none() && (waiting == 0 || start.elapsed() > Duration::from_millis(200)) {
            asked = Some(Instant::now());
            let (tx, host, port) = (tx.clone(), site.host.trim_end_matches('.').to_string(), site.port);
            std::thread::spawn(move || {
                let list = (host.as_str(), port).to_socket_addrs().map(|l| l.collect()).unwrap_or_default();
                tx.send(News::Names(list))
            });
        }
        // A name that nobody knows takes the system five seconds.
        named |= asked.is_some_and(|a| a.elapsed() > Duration::from_secs(2));
        if waiting == 0 && named {
            return Err(trouble);
        }
        match rx.recv_timeout(TICK) {
            Ok(News::Wire(Ok(s))) => return Ok(s),
            Ok(News::Wire(Err(e))) => {
                waiting -= 1;
                if e.kind() == ErrorKind::PermissionDenied {
                    trouble = Trouble::NotAllowed;
                }
            }
            Ok(News::Names(list)) => {
                named = true;
                for a in list {
                    if !tried.contains(&a) {
                        tried.push(a);
                        connect(a);
                        waiting += 1;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(trouble),
        }
    }
}
