use crate::util::{hex, lock, same_secret, unhex};
use super::wire::{self, Code, Frames, ToGuest, ToHost};
use eframe::egui;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, Connection, DigitallySignedStruct, ServerConfig, ServerConnection, SignatureScheme};
use serde::de::DeserializeOwned;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(500);
const STOP_WAIT: Duration = Duration::from_secs(1);
const ACCEPT: Duration = Duration::from_millis(100);
const HANDSHAKE: Duration = Duration::from_secs(10);
const NAME: &str = "halo-live-share";
const FLOOD: (u32, usize) = (2000, 32 << 20);
const PENDING: usize = 16;
const HELLO: usize = 4096;
const PING: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
const SILENT: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 25 });
const QUEUE: usize = 128 << 20;
const BUSY: usize = 16 << 20;

pub enum Event<M> {
    Joined(u32, String, Link),
    Msg(u32, M),
    Gone(u32, String),
    Note(String),
}

pub struct Link {
    tx: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    cap: usize,
}

impl Link {
    pub fn expect_pings(&self) {
        self.alive.store(true, Relaxed);
    }

    pub fn busy(&self) -> bool {
        self.queued.load(Relaxed) > BUSY
    }

    pub fn send(&self, msg: &impl serde::Serialize) -> bool {
        wire::frame(msg, self.cap).is_some_and(|bytes| self.raw(bytes))
    }

    pub fn raw(&self, bytes: Vec<u8>) -> bool {
        if self.queued.fetch_add(bytes.len(), Relaxed) + bytes.len() > QUEUE {
            self.stop.store(true, Relaxed);
            return false;
        }
        self.tx.send(bytes).is_ok()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[derive(Clone)]
struct Shared {
    threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
    stop: Arc<AtomicBool>,
    ctx: Option<egui::Context>,
}

impl Shared {
    fn new(ctx: Option<egui::Context>) -> Self {
        Self { threads: Default::default(), stop: Default::default(), ctx }
    }

    fn spawn(&self, f: impl FnOnce() + Send + 'static) {
        let handle = std::thread::spawn(f);
        let mut threads = lock(&self.threads);
        threads.retain(|h| !h.is_finished());
        threads.push(handle);
    }

    fn repaint(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn stop(&self) {
        self.stop.store(true, Relaxed);
        let end = Instant::now() + STOP_WAIT;
        while lock(&self.threads).iter().any(|h| !h.is_finished()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        lock(&self.threads).clear();
    }
}

fn timed_out(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
}

#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    if let Some(suite) = rustls::crypto::ring::cipher_suite::TLS13_AES_128_GCM_SHA256.tls13() {
        out.copy_from_slice(suite.common.hash_provider.hash(data).as_ref());
    }
    out
}

#[derive(Debug)]
struct Pinned {
    fingerprint: [u8; 32],
    schemes: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, rest: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        match rest.is_empty() && same_secret(&sha256(cert), &self.fingerprint) {
            true => Ok(ServerCertVerified::assertion()),
            false => Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure)),
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.schemes)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.schemes)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes.supported_schemes()
    }
}

fn handshake(conn: &mut Connection, sock: &mut TcpStream, stop: &AtomicBool, wait: Duration) -> io::Result<()> {
    let until = Instant::now() + wait;
    while conn.is_handshaking() {
        if Instant::now() > until || stop.load(Relaxed) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        flush(conn, sock)?;
        if !conn.is_handshaking() {
            break;
        }
        match conn.read_tls(sock) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(_) => {}
            Err(e) if timed_out(&e) => continue,
            Err(e) => return Err(e),
        }
        if let Err(e) = conn.process_new_packets() {
            let _ = flush(conn, sock);
            return Err(io::Error::new(io::ErrorKind::InvalidData, e));
        }
    }
    flush(conn, sock)
}

fn flush(conn: &mut Connection, sock: &mut TcpStream) -> io::Result<()> {
    let mut out = vec![];
    while conn.wants_write() {
        conn.write_tls(&mut out)?;
    }
    sock.write_all(&out)
}

fn deliver(sock: &mut TcpStream, mut out: &[u8], ending: impl Fn() -> bool) -> io::Result<()> {
    let mut until = None;
    while !out.is_empty() {
        if ending() && Instant::now() > *until.get_or_insert_with(|| Instant::now() + HANDSHAKE) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match sock.write(&out[..out.len().min(64 * 1024)]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => out = &out[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn pump(conn: &Mutex<Connection>, sock: &mut TcpStream, frames: &mut Frames) -> io::Result<Option<(bool, bool)>> {
    let mut early = vec![];
    let _ = lock(conn).reader().read_to_end(&mut early);
    if !early.is_empty() {
        frames.push(&early);
        return Ok(Some((false, false)));
    }
    let mut buf = [0u8; 16 * 1024];
    let n = match sock.read(&mut buf) {
        Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
        Ok(n) => n,
        Err(e) if timed_out(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut conn = lock(conn);
    let (mut slice, mut plain, mut closed) = (&buf[..n], vec![], false);
    while !slice.is_empty() && !closed {
        conn.read_tls(&mut slice)?;
        let state = conn.process_new_packets().map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let _ = conn.reader().read_to_end(&mut plain);
        closed = state.peer_has_closed();
    }
    frames.push(&plain);
    Ok(Some((conn.wants_write(), closed)))
}

fn describe(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted => "the connection closed".into(),
        _ => e.to_string(),
    }
}

struct Reader<M> {
    id: u32,
    cap: usize,
    flood: bool,
    events: Sender<Event<M>>,
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    queued: Arc<AtomicUsize>,
    wake: Sender<Vec<u8>>,
}

impl<M: DeserializeOwned> Reader<M> {
    fn new(id: u32, cap: usize, flood: bool, events: Sender<Event<M>>, link: &Link) -> Self {
        Self { id, cap, flood, events, stop: link.stop.clone(), alive: link.alive.clone(), queued: link.queued.clone(), wake: link.tx.clone() }
    }

    fn run(self, conn: Conn, mut sock: TcpStream, mut frames: Frames, shared: Shared) {
        let mut window = (Instant::now(), 0u32, 0usize);
        let (mut closed, mut heard) = (false, Instant::now());
        let mut reason = 'run: loop {
            let mut delivered = false;
            loop {
                let body = match frames.next(self.cap) {
                    Ok(Some(body)) => body,
                    Ok(None) => break,
                    Err(e) => break 'run format!("sent {e}"),
                };
                if self.flood {
                    if window.0.elapsed() >= Duration::from_secs(1) {
                        window = (Instant::now(), 0, 0);
                    }
                    (window.1, window.2) = (window.1 + 1, window.2 + body.len());
                    if window.1 > FLOOD.0 || window.2 > FLOOD.1 {
                        break 'run "sent too many messages".into();
                    }
                }
                if body == wire::PING {
                    continue;
                }
                let msg = match serde_json::from_slice::<M>(&body) {
                    Ok(msg) => msg,
                    Err(e) => break 'run format!("sent a message Halo does not understand ({e})"),
                };
                if self.events.send(Event::Msg(self.id, msg)).is_err() {
                    break 'run "closed".into();
                }
                delivered = true;
            }
            if delivered {
                shared.repaint();
            }
            if closed {
                break "the connection closed".into();
            }
            if shared.stop.load(Relaxed) || self.stop.load(Relaxed) {
                break "closed".into();
            }
            match pump(&conn, &mut sock, &mut frames) {
                Ok(None) if self.alive.load(Relaxed) && heard.elapsed() > SILENT => break "the other side stopped responding".into(),
                Ok(None) => {}
                Ok(Some((wants, done))) => {
                    (closed, heard) = (done, Instant::now());
                    if wants {
                        let _ = self.wake.send(vec![]);
                    }
                }
                Err(e) => break describe(&e),
            }
        };
        if self.queued.load(Relaxed) > QUEUE {
            reason = "could not keep up with the session".into();
            let _ = sock.shutdown(Shutdown::Both);
        }
        let _ = self.events.send(Event::Gone(self.id, reason));
        shared.repaint();
    }
}

fn write_loop(conn: Conn, mut sock: TcpStream, rx: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, alive: Arc<AtomicBool>, queued: Arc<AtomicUsize>, shared: Shared) {
    let ending = || stop.load(Relaxed) || shared.stop.load(Relaxed);
    let mut last = Instant::now();
    while queued.load(Relaxed) <= QUEUE {
        let msg = match rx.recv_timeout(TICK) {
            Ok(msg) => msg,
            Err(RecvTimeoutError::Timeout) if !ending() => {
                if !alive.load(Relaxed) || last.elapsed() < PING {
                    continue;
                }
                let ping = [&(wire::PING.len() as u32).to_be_bytes(), wire::PING].concat();
                queued.fetch_add(ping.len(), Relaxed);
                ping
            }
            Err(_) => break,
        };
        let mut out = vec![];
        {
            let mut conn = lock(&conn);
            if !msg.is_empty() && conn.writer().write_all(&msg).is_err() {
                break;
            }
            while conn.wants_write() && conn.write_tls(&mut out).is_ok() {}
        }
        if deliver(&mut sock, &out, ending).is_err() {
            break;
        }
        queued.fetch_sub(msg.len(), Relaxed);
        last = Instant::now();
    }
    let mut out = vec![];
    {
        let mut conn = lock(&conn);
        conn.send_close_notify();
        while conn.wants_write() && conn.write_tls(&mut out).is_ok() {}
    }
    let _ = deliver(&mut sock, &out, ending);
    let _ = sock.shutdown(Shutdown::Both);
}

type Conn = Arc<Mutex<Connection>>;

fn split(mut conn: Connection, sock: &TcpStream, cap: usize, shared: &Shared) -> io::Result<(Link, Conn)> {
    conn.set_buffer_limit(None);
    let conn = Arc::new(Mutex::new(conn));
    let (tx, rx) = channel();
    let link = Link { tx, stop: Default::default(), alive: Default::default(), queued: Default::default(), cap };
    let out = sock.try_clone()?;
    let (writer, stop, alive, queued, inner) = (conn.clone(), link.stop.clone(), link.alive.clone(), link.queued.clone(), shared.clone());
    shared.spawn(move || write_loop(writer, out, rx, stop, alive, queued, inner));
    Ok((link, conn))
}

pub struct Host {
    pub code: Code,
    pub events: Receiver<Event<ToHost>>,
    shared: Shared,
}

impl Host {
    pub fn start(bind: IpAddr, ctx: Option<egui::Context>) -> Result<Host, String> {
        let provider = provider();
        let key = rcgen::generate_simple_self_signed(vec![NAME.to_owned()]).map_err(|e| format!("Could not make a certificate: {e}"))?;
        let cert = key.cert.der().clone();
        let fingerprint = sha256(&cert);
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()));
        let mut secret = [0u8; 16];
        provider.secure_random.fill(&mut secret).map_err(|_| "Could not make a session secret.".to_owned())?;
        let config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .and_then(|b| b.with_no_client_auth().with_single_cert(vec![cert], der))
            .map_err(|e| format!("Could not set up TLS: {e}"))?;
        let listener = TcpListener::bind((bind, 0)).map_err(|e| format!("Could not listen on {bind}: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let (tx, events) = channel();
        let shared = Shared::new(ctx);
        let config = Arc::new(config);
        let inner = shared.clone();
        shared.spawn(move || accept_loop(listener, config, secret, tx, inner));
        Ok(Host { code: Code { host: addr.ip().to_string(), port: addr.port(), fingerprint, secret }, events, shared })
    }

    pub fn stop(&mut self) {
        while self.events.try_recv().is_ok() {}
        self.shared.stop();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, config: Arc<ServerConfig>, secret: [u8; 16], events: Sender<Event<ToHost>>, shared: Shared) {
    let (next, live) = (Arc::new(AtomicU32::new(1)), Arc::new(AtomicUsize::new(0)));
    while !shared.stop.load(Relaxed) {
        let Ok((sock, peer)) = listener.accept() else {
            std::thread::sleep(ACCEPT);
            continue;
        };
        if live.load(Relaxed) >= PENDING {
            let _ = events.send(Event::Note(format!("A connection from {peer} was refused because too many are open.")));
            continue;
        }
        live.fetch_add(1, Relaxed);
        let (config, events, inner, live, id) = (config.clone(), events.clone(), shared.clone(), live.clone(), next.fetch_add(1, Relaxed));
        shared.spawn(move || {
            serve(sock, peer, config, secret, id, events, inner);
            live.fetch_sub(1, Relaxed);
        });
    }
}

fn serve(sock: TcpStream, peer: SocketAddr, config: Arc<ServerConfig>, secret: [u8; 16], id: u32, events: Sender<Event<ToHost>>, shared: Shared) {
    let joined = greet(sock, config, secret, &shared).and_then(|(name, version, conn, sock, frames)| {
        let (link, conn) = split(conn, &sock, wire::HOST_CAP, &shared).map_err(|e| e.to_string())?;
        if version > 0 {
            link.expect_pings();
        }
        let read = Reader::new(id, wire::GUEST_CAP, true, events.clone(), &link);
        Ok((name, link, read, conn, sock, frames))
    });
    match joined {
        Ok((name, link, read, conn, sock, frames)) => {
            if events.send(Event::Joined(id, name, link)).is_ok() {
                shared.repaint();
                read.run(conn, sock, frames, shared);
            }
        }
        Err(e) => {
            let _ = events.send(Event::Note(format!("A connection from {peer} was refused: {e}")));
            shared.repaint();
        }
    }
}

type Greeted = (String, u32, Connection, TcpStream, Frames);

fn greet(mut sock: TcpStream, config: Arc<ServerConfig>, secret: [u8; 16], shared: &Shared) -> Result<Greeted, String> {
    sock.set_nonblocking(false).map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(TICK)).map_err(|e| e.to_string())?;
    sock.set_write_timeout(Some(HANDSHAKE)).map_err(|e| e.to_string())?;
    let _ = sock.set_nodelay(true);
    let mut conn = Connection::Server(ServerConnection::new(config).map_err(|e| e.to_string())?);
    handshake(&mut conn, &mut sock, &shared.stop, HANDSHAKE).map_err(|e| format!("the TLS handshake failed ({e})"))?;
    let conn = Mutex::new(conn);
    let (mut frames, until) = (Frames::default(), Instant::now() + HANDSHAKE);
    let hello = loop {
        if let Some(body) = frames.next(HELLO)? {
            break body;
        }
        if Instant::now() > until || shared.stop.load(Relaxed) {
            return Err("it did not say hello in time".into());
        }
        pump(&conn, &mut sock, &mut frames).map_err(|e| describe(&e))?;
    };
    let mut conn = conn.into_inner().unwrap_or_else(|e| e.into_inner());
    let Ok(ToHost::Hello { secret: given, name, version }) = serde_json::from_slice(&hello) else { return Err("it did not say hello".into()) };
    if !unhex::<16>(&given).is_some_and(|given| same_secret(&given, &secret)) {
        if let Some(bytes) = wire::frame(&ToGuest::Denied { reason: "The join code's secret is wrong. Ask the host for a new code.".into() }, HELLO) {
            let _ = conn.writer().write_all(&bytes);
            conn.send_close_notify();
            let _ = flush(&mut conn, &mut sock);
        }
        let _ = sock.shutdown(Shutdown::Both);
        return Err("the secret was wrong".into());
    }
    Ok((wire::clean_name(&name), version, conn, sock, frames))
}

fn client(code: &Code) -> Result<Connection, String> {
    let provider = provider();
    let verifier = Arc::new(Pinned { fingerprint: code.fingerprint, schemes: provider.signature_verification_algorithms });
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    let name = ServerName::try_from(NAME).map_err(|e| e.to_string())?;
    Ok(Connection::Client(ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?))
}

fn reach(addrs: impl Iterator<Item = SocketAddr>) -> io::Result<TcpStream> {
    let mut failed = io::ErrorKind::NotFound.into();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, HANDSHAKE) {
            Ok(sock) => return Ok(sock),
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

pub struct Guest {
    pub link: Option<Link>,
    pub events: Receiver<Event<ToGuest>>,
    shared: Shared,
}

impl Guest {
    pub fn connect(code: &Code, name: &str, ctx: Option<egui::Context>) -> Result<Guest, String> {
        let unreachable = |e: io::Error| format!("Could not reach {}:{}: {e}", code.host, code.port);
        let mut sock = reach((code.host.as_str(), code.port).to_socket_addrs().map_err(unreachable)?).map_err(unreachable)?;
        sock.set_read_timeout(Some(TICK)).map_err(unreachable)?;
        sock.set_write_timeout(Some(HANDSHAKE)).map_err(unreachable)?;
        let _ = sock.set_nodelay(true);
        let mut conn = client(code)?;
        let shared = Shared::new(ctx);
        if let Err(e) = handshake(&mut conn, &mut sock, &shared.stop, HANDSHAKE) {
            let pinned = e.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()).is_some_and(|inner| matches!(inner, rustls::Error::InvalidCertificate(_)));
            return Err(match pinned {
                true => "The host's certificate does not match the join code, so Halo did not connect. Check the code with the host.".into(),
                false => format!("The secure connection to the host failed: {e}"),
            });
        }
        let hello = wire::frame(&ToHost::Hello { secret: hex(&code.secret), name: name.to_owned(), version: wire::VERSION }, HELLO).ok_or("Your name is too long.")?;
        conn.writer().write_all(&hello).map_err(unreachable)?;
        flush(&mut conn, &mut sock).map_err(unreachable)?;
        let (tx, events) = channel();
        let (link, conn) = split(conn, &sock, wire::GUEST_CAP, &shared).map_err(unreachable)?;
        let read = Reader::new(0, wire::HOST_CAP, false, tx, &link);
        let inner = shared.clone();
        shared.spawn(move || read.run(conn, sock, Frames::default(), inner));
        Ok(Guest { link: Some(link), events, shared })
    }

    pub fn stop(&mut self) {
        self.link = None;
        self.shared.stop();
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_sent_with_the_handshake_finish_still_joins() {
        let host = Host::start(IpAddr::from([127, 0, 0, 1]), None).unwrap();
        let mut sock = TcpStream::connect((host.code.host.as_str(), host.code.port)).unwrap();
        let mut conn = client(&host.code).unwrap();
        while conn.is_handshaking() {
            if conn.wants_write() {
                conn.write_tls(&mut sock).unwrap();
            } else {
                conn.read_tls(&mut sock).unwrap();
                conn.process_new_packets().unwrap();
            }
        }
        let hello = wire::frame(&ToHost::Hello { secret: hex(&host.code.secret), name: "Ann".into(), version: 0 }, HELLO).unwrap();
        conn.writer().write_all(&hello).unwrap();
        flush(&mut conn, &mut sock).unwrap();
        let joined = host.events.recv_timeout(Duration::from_secs(5));
        assert!(matches!(joined, Ok(Event::Joined(_, name, _)) if name == "Ann"));
    }

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let far = listener.accept().unwrap().0;
        near.set_read_timeout(Some(TICK)).unwrap();
        near.set_write_timeout(Some(HANDSHAKE)).unwrap();
        (near, far)
    }

    fn trickle(mut far: TcpStream) {
        std::thread::spawn(move || {
            for byte in [0x16, 3, 1, 0x3f, 0xff].into_iter().chain(std::iter::repeat_n(0, 200)) {
                if far.write_all(&[byte]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    }

    #[test]
    fn a_trickling_peer_cannot_outlast_the_handshake_deadline_or_a_stop() {
        let code = Code { host: String::new(), port: 1, fingerprint: [0; 32], secret: [0; 16] };
        for stopped in [false, true] {
            let (mut near, far) = pair();
            trickle(far);
            let (start, stop) = (Instant::now(), AtomicBool::new(false));
            let wait = if stopped { HANDSHAKE } else { Duration::from_millis(600) };
            let result = std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_millis(600));
                    stop.store(stopped, Relaxed);
                });
                handshake(&mut client(&code).unwrap(), &mut near, &stop, wait)
            });
            assert!(result.is_err());
            assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
        }
    }

    #[test]
    fn a_queue_nobody_reads_is_bounded() {
        let (tx, _rx) = channel();
        let link = Link { tx, stop: Default::default(), alive: Default::default(), queued: Default::default(), cap: wire::HOST_CAP };
        assert!(link.raw(vec![0; BUSY + 1]) && link.busy());
        assert!(link.raw(vec![0; QUEUE - BUSY - 1]));
        assert!(!link.raw(vec![0]));
        assert!(link.stop.load(Relaxed));
    }

    #[test]
    fn a_silent_connection_ends_once_pings_are_expected() {
        let (near, _far) = pair();
        let (shared, (tx, events)) = (Shared::new(None), channel::<Event<ToGuest>>());
        let (link, conn) = split(client(&Code { host: String::new(), port: 1, fingerprint: [0; 32], secret: [0; 16] }).unwrap(), &near, wire::HOST_CAP, &shared).unwrap();
        link.expect_pings();
        let read = Reader::new(0, wire::HOST_CAP, false, tx, &link);
        std::thread::spawn(move || read.run(conn, near, Frames::default(), shared));
        let gone = events.recv_timeout(SILENT + Duration::from_secs(10));
        assert!(matches!(gone, Ok(Event::Gone(0, why)) if why.contains("stopped responding")));
    }

    #[test]
    fn the_next_address_is_tried_when_one_is_unreachable() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let closed = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap();
        assert!(reach([closed, listener.local_addr().unwrap()].into_iter()).is_ok());
        assert!(reach([closed].into_iter()).is_err());
    }
}
