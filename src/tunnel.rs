use crate::remote::Kill;
use eframe::egui;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Cloudflared,
    Devtunnel,
}

pub const HELP: &str = "Halo shares a port through a tunnel client that is already installed: cloudflared (https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/, or winget install Cloudflare.cloudflared) or the Dev Tunnels CLI devtunnel (winget install Microsoft.devtunnel, then devtunnel user login). Halo downloads nothing.";

impl Client {
    pub const ALL: [Client; 2] = [Client::Cloudflared, Client::Devtunnel];

    pub fn program(self) -> &'static str {
        match self {
            Client::Cloudflared => "cloudflared",
            Client::Devtunnel => "devtunnel",
        }
    }

    pub fn args(self, port: u16) -> Vec<String> {
        match self {
            Client::Cloudflared => vec!["tunnel".into(), "--url".into(), format!("http://localhost:{port}")],
            Client::Devtunnel => vec!["host".into(), "-p".into(), port.to_string(), "--allow-anonymous".into()],
        }
    }

    pub fn line(self, port: u16) -> String {
        format!("{} {}", self.program(), self.args(port).join(" "))
    }

    fn suffix(self) -> &'static str {
        match self {
            Client::Cloudflared => ".trycloudflare.com",
            Client::Devtunnel => ".devtunnels.ms",
        }
    }
}

const GUARD: &str = "exec 3<&0; \"$0\" \"$@\" </dev/null 3<&- & p=$!; (cat <&3; kill $p) >/dev/null 2>&1 & w=$!; wait $p; kill $w";

fn command(client: Client, port: u16) -> Command {
    let mut command = crate::terminal::hidden_command(if cfg!(windows) { client.program() } else { "sh" });
    match cfg!(windows) {
        true => command.stdin(Stdio::null()),
        false => command.args(["-c", GUARD, client.program()]).stdin(Stdio::piped()),
    };
    command.args(client.args(port)).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

pub fn on_path(program: &str) -> bool {
    let Some(paths) = crate::login_path::get() else { return false };
    let names: Vec<String> = match cfg!(windows) {
        true => [".exe", ".cmd", ".bat", ".com"].iter().map(|e| format!("{program}{e}")).collect(),
        false => vec![program.to_owned()],
    };
    std::env::split_paths(&paths).any(|dir| names.iter().any(|n| dir.join(n).is_file()))
}

pub fn installed() -> Vec<Client> {
    Client::ALL.into_iter().filter(|c| on_path(c.program())).collect()
}

pub fn choose(installed: &[Client], setting: &str) -> Result<Client, String> {
    if installed.is_empty() {
        return Err(format!("No tunnel client was found on PATH. {HELP}"));
    }
    match Client::ALL.into_iter().find(|c| c.program() == setting) {
        Some(client) if installed.contains(&client) => Ok(client),
        Some(client) => Err(format!("The tunnel client setting names {0}, but {0} was not found on PATH. {HELP}", client.program())),
        None => Ok(installed[0]),
    }
}

pub fn parse_url(client: Client, line: &str) -> Option<String> {
    if client == Client::Devtunnel && !line.contains("Connect via browser") {
        return None;
    }
    let start = line.find("https://")?;
    let url = line[start..].split(|c: char| c.is_whitespace() || matches!(c, '|' | ',' | '"' | '\'' | '<' | '>')).next()?;
    let host = url.strip_prefix("https://")?.split(['/', ':']).next()?;
    let suffix = client.suffix();
    let named = host.len() > suffix.len() && host.ends_with(suffix) && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let public = !host.starts_with("api.") && !host.starts_with("www.");
    (named && public && url.chars().all(|c| c.is_ascii_graphic())).then(|| url.trim_end_matches(['.', ')']).to_owned())
}

enum Msg {
    Url(u64, String),
    Eof(u64, String),
}

pub enum Note {
    Up(u16, String),
    Down(String),
}

pub struct Tunnel {
    pub id: u64,
    pub port: u16,
    pub client: Client,
    pub url: Option<String>,
    ended: u8,
    last: String,
    _child: Kill,
    _job: crate::bisect::Job,
}

pub struct Tunnels {
    pub items: Vec<Tunnel>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    next: u64,
}

impl Default for Tunnels {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { items: vec![], tx, rx, next: 0 }
    }
}

fn watch(stream: impl Read + Send + 'static, id: u64, client: Client, tx: Sender<Msg>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let (mut reader, mut line, mut last, mut found) = (BufReader::new(stream), vec![], String::new(), false);
        while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            let text = String::from_utf8_lossy(&line).trim().to_owned();
            line.clear();
            if text.is_empty() {
                continue;
            }
            if let Some(url) = parse_url(client, &text).filter(|_| !found) {
                found = true;
                let _ = tx.send(Msg::Url(id, url));
                ctx.request_repaint();
            }
            last = text;
        }
        let _ = tx.send(Msg::Eof(id, last));
        ctx.request_repaint();
    });
}

impl Tunnels {
    pub fn start(&mut self, client: Client, port: u16, ctx: &egui::Context) -> Result<u64, String> {
        if port == 0 {
            return Err("Ports are numbers from 1 to 65535.".into());
        }
        if self.items.iter().any(|t| t.port == port) {
            return Err(format!("Port {port} is already shared."));
        }
        let mut child = command(client, port).spawn().map_err(|e| format!("Could not start {}: {e}", client.program()))?;
        self.next += 1;
        let id = self.next;
        if let Some(out) = child.stdout.take() {
            watch(out, id, client, self.tx.clone(), ctx.clone());
        }
        if let Some(err) = child.stderr.take() {
            watch(err, id, client, self.tx.clone(), ctx.clone());
        }
        self.items.push(Tunnel { id, port, client, url: None, ended: 0, last: String::new(), _job: crate::bisect::Job::new(&child, None), _child: Kill(child) });
        Ok(id)
    }

    pub fn stop(&mut self, id: u64) {
        self.items.retain(|t| t.id != id);
    }

    pub fn poll(&mut self) -> Vec<Note> {
        let mut notes = vec![];
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Url(id, url) => {
                    if let Some(t) = self.items.iter_mut().find(|t| t.id == id) {
                        t.url = Some(url.clone());
                        notes.push(Note::Up(t.port, url));
                    }
                }
                Msg::Eof(id, last) => {
                    let Some(at) = self.items.iter().position(|t| t.id == id) else { continue };
                    let t = &mut self.items[at];
                    t.ended += 1;
                    if !last.is_empty() {
                        t.last = last;
                    }
                    if t.ended >= 2 {
                        let t = self.items.remove(at);
                        let why = if t.last.is_empty() { format!("{} exited.", t.client.program()) } else { t.last };
                        notes.push(Note::Down(format!("The tunnel for port {} ended: {why}", t.port)));
                    }
                }
            }
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_public_address_out_of_client_output() {
        let cf = |line: &str| parse_url(Client::Cloudflared, line);
        assert_eq!(cf("2026-12-13T10:00:00Z INF |  https://quiet-river-fox-1234.trycloudflare.com                               |"), Some("https://quiet-river-fox-1234.trycloudflare.com".into()));
        assert_eq!(cf("https://a-b.trycloudflare.com/path)."), Some("https://a-b.trycloudflare.com/path".into()));
        for none in [
            "INF Requesting new quick Tunnel on trycloudflare.com...",
            "ERR Error unmarshaling QuickTunnel response error=x url=https://api.trycloudflare.com/tunnel",
            "INF Thank you for trying Cloudflare Tunnel. See https://www.cloudflare.com/website-terms/",
            "https://evil.example.com/x.trycloudflare.com",
            "https://trycloudflare.com",
            "https://x.trycloudflare.com.evil.com/",
            "",
        ] {
            assert_eq!(cf(none), None, "{none}");
        }
        let dt = |line: &str| parse_url(Client::Devtunnel, line);
        assert_eq!(dt("Connect via browser: https://abc123-3000.euw.devtunnels.ms, https://abc123.euw.devtunnels.ms:3000"), Some("https://abc123-3000.euw.devtunnels.ms".into()));
        assert_eq!(dt("Inspect network activity: https://abc123-3000-inspect.euw.devtunnels.ms, https://abc123-inspect.euw.devtunnels.ms:3000"), None);
        assert_eq!(dt("Connect via browser: https://abc.example.com"), None);
        assert_eq!(parse_url(Client::Devtunnel, "https://abc-3000.euw.devtunnels.ms"), None);
        assert_eq!(parse_url(Client::Cloudflared, "https://abc.euw.devtunnels.ms"), None);
    }

    #[test]
    fn builds_client_arguments_and_picks_a_client() {
        assert_eq!(Client::Cloudflared.args(3000), ["tunnel", "--url", "http://localhost:3000"]);
        assert_eq!(Client::Devtunnel.args(8080), ["host", "-p", "8080", "--allow-anonymous"]);
        assert_eq!(Client::Devtunnel.line(8080), "devtunnel host -p 8080 --allow-anonymous");
        let both = [Client::Cloudflared, Client::Devtunnel];
        assert_eq!(choose(&both, "auto"), Ok(Client::Cloudflared));
        assert_eq!(choose(&both, "devtunnel"), Ok(Client::Devtunnel));
        assert_eq!(choose(&[Client::Devtunnel], "auto"), Ok(Client::Devtunnel));
        assert!(choose(&[Client::Devtunnel], "cloudflared").unwrap_err().contains("cloudflared was not found"));
        let none = choose(&[], "auto").unwrap_err();
        assert!(none.contains("cloudflared") && none.contains("devtunnel") && none.contains("downloads nothing"), "{none}");
    }

    #[test]
    fn the_tunnel_client_ends_with_halo() {
        let Some(sh) = crate::remote::proto::tests::local_sh() else { return };
        let mut child = Command::new(&sh).args(["-c", GUARD]).arg(&sh).args(["-c", "echo up; exec sleep 60"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "up");
        let started = std::time::Instant::now();
        drop(child.stdin.take());
        let _ = child.wait();
        assert!(started.elapsed().as_secs() < 30, "the client outlived the pipe that Halo holds");
        if cfg!(windows) {
            let mut child = Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
            let started = std::time::Instant::now();
            drop(crate::bisect::Job::new(&child, None));
            let _ = child.wait();
            assert!(started.elapsed().as_secs() < 30, "the client outlived its job");
        }
    }

    #[test]
    fn refuses_a_port_that_is_zero_or_already_shared() {
        let mut tunnels = Tunnels::default();
        assert!(tunnels.start(Client::Cloudflared, 0, &egui::Context::default()).is_err());
        tunnels.stop(1);
        assert!(tunnels.items.is_empty() && tunnels.poll().is_empty());
    }
}
