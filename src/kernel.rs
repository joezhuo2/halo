use serde_json::{Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, channel};

pub const DRIVER: &str = r#"
import ast, base64, builtins, io, json, linecache, os, queue, signal, sys, threading, traceback, types, warnings, _thread
os.environ['MPLBACKEND'] = 'Agg'
warnings.filterwarnings('ignore', message='FigureCanvasAgg is non-interactive')
warnings.filterwarnings('ignore', message='Matplotlib is currently using agg')
_proto = os.fdopen(os.dup(1), 'w', encoding='utf-8', newline='\n')
_cmds = os.fdopen(os.dup(0), 'r', encoding='utf-8')
os.dup2(2, 1)
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
_lock = threading.Lock()
_running = [False]

def _send(**message):
    line = json.dumps(message) + '\n'
    with _lock:
        _proto.write(line)
        _proto.flush()

class _Out(io.TextIOBase):
    encoding = 'utf-8'
    def __init__(self, name):
        self.stream_name = name
    def writable(self):
        return True
    def write(self, text):
        if text:
            _send(t='stream', name=self.stream_name, text=str(text))
        return len(text)

sys.stdout, sys.stderr, sys.stdin = _Out('stdout'), _Out('stderr'), io.StringIO()

def _reprs(value):
    try:
        data = {'text/plain': repr(value)}
    except Exception as error:
        data = {'text/plain': '<repr failed: %s>' % error}
    if isinstance(value, type):
        return data
    for mime, method in (('image/png', '_repr_png_'), ('image/jpeg', '_repr_jpeg_'), ('text/markdown', '_repr_markdown_'), ('text/html', '_repr_html_')):
        method = getattr(value, method, None)
        if not callable(method):
            continue
        try:
            found = method()
        except Exception:
            continue
        if isinstance(found, tuple):
            found = found[0]
        if isinstance(found, bytes):
            found = base64.b64encode(found).decode('ascii')
        if isinstance(found, str):
            data[mime] = found
    return data

def display(*values):
    for value in values:
        _send(t='display', data=_reprs(value))

def _figures():
    plt = sys.modules.get('matplotlib.pyplot')
    if plt is None:
        return
    try:
        for number in plt.get_fignums():
            figure = plt.figure(number)
            buffer = io.BytesIO()
            figure.savefig(buffer, format='png', bbox_inches='tight')
            _send(t='display', data={'image/png': base64.b64encode(buffer.getvalue()).decode('ascii'), 'text/plain': repr(figure)})
        plt.close('all')
    except Exception as error:
        _send(t='stream', name='stderr', text='The figure could not be drawn: %s\n' % error)

_main = types.ModuleType('__main__')
_main.__dict__['__builtins__'] = builtins
_main.__dict__['display'] = display
sys.modules['__main__'] = _main
_ns = _main.__dict__

def _run(code, count):
    name = '<cell %d>' % count
    linecache.cache[name] = (len(code), None, code.splitlines(True), name)
    ok = True
    try:
        tree = ast.parse(code, name, 'exec')
        last = None
        if tree.body and isinstance(tree.body[-1], ast.Expr) and not code.rstrip().endswith(';'):
            last = ast.Expression(tree.body.pop().value)
        value = None
        _running[0] = True
        try:
            exec(compile(tree, name, 'exec'), _ns)
            if last is not None:
                value = eval(compile(last, name, 'eval'), _ns)
        finally:
            _running[0] = False
        if value is not None:
            _ns['_'] = value
            _send(t='result', count=count, data=_reprs(value))
    except BaseException as error:
        _running[0] = False
        ok = False
        tb = error.__traceback__
        while tb is not None and tb.tb_frame.f_code.co_filename != name:
            tb = tb.tb_next
        lines = traceback.format_exception(type(error), error, tb)
        _send(t='error', ename=type(error).__name__, evalue=str(error), traceback=[line.rstrip('\n') for line in lines])
    _figures()
    _send(t='done', count=count, ok=ok)

def _interrupt(signum, frame):
    if _running[0]:
        raise KeyboardInterrupt

signal.signal(signal.SIGINT, _interrupt)
_queue = queue.Queue()

def _reader():
    for line in _cmds:
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get('op') == 'interrupt':
            if _running[0]:
                _thread.interrupt_main()
        else:
            _queue.put(message)
    _queue.put(None)

threading.Thread(target=_reader, daemon=True).start()
_send(t='ready', version=sys.version.split()[0])
_count = 0
while True:
    try:
        _message = _queue.get()
        if _message is None:
            break
        _count += 1
        _run(_message.get('code', ''), _count)
    except KeyboardInterrupt:
        pass
"#;

#[derive(Debug, PartialEq)]
pub enum Msg {
    Ready(String),
    Stream(String, String),
    Data(Option<u64>, Map<String, Value>),
    Error(String, String, Vec<String>),
    Done(u64, bool),
    Ended,
}

pub struct Kernel {
    child: Child,
    stdin: ChildStdin,
    pub rx: Receiver<Msg>,
}

fn parse(line: &str) -> Option<Msg> {
    let v: Value = serde_json::from_str(line).ok()?;
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
    Some(match v["t"].as_str()? {
        "ready" => Msg::Ready(text("version")),
        "stream" => Msg::Stream(text("name"), text("text")),
        "result" => Msg::Data(v["count"].as_u64(), v["data"].as_object()?.clone()),
        "display" => Msg::Data(None, v["data"].as_object()?.clone()),
        "error" => Msg::Error(text("ename"), text("evalue"), v["traceback"].as_array()?.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect()),
        "done" => Msg::Done(v["count"].as_u64()?, v["ok"].as_bool().unwrap_or(false)),
        _ => return None,
    })
}

pub fn program(python: Option<&Path>, dir: &Path) -> Result<String, String> {
    if let Some(python) = python {
        return Ok(crate::wsl::shell_path(python));
    }
    if crate::wsl::parse(dir).is_some() {
        return Ok("python3".into());
    }
    ["python", "python3"]
        .iter()
        .find_map(|name| crate::lsp::find_program(name))
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| "No Python interpreter was found. Pick one with Python: Select Interpreter.".to_owned())
}

impl Kernel {
    pub fn start(python: Option<&Path>, dir: &Path, env: &[(String, String)], wake: eframe::egui::Context) -> Result<Self, String> {
        let program = program(python, dir)?;
        let args = ["-u".to_owned(), "-c".to_owned(), DRIVER.to_owned()];
        let (program, args) = crate::wsl::wrap(Some(dir), &program, &args);
        let mut command = crate::terminal::hidden_command(&program);
        command.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PYTHONIOENCODING", "utf-8");
        if crate::wsl::parse(dir).is_none() && dir.is_dir() {
            command.current_dir(dir);
        }
        command.envs(env.iter().map(|(k, v)| (k, v)));
        let mut child = command.spawn().map_err(|e| format!("Python could not start ({program}): {e}"))?;
        let (Some(stdin), Some(stdout), Some(mut stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err("Python started without its pipes.".into());
        };
        let (tx, rx) = channel();
        let (errors, wake_err) = (tx.clone(), wake.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 || errors.send(Msg::Stream("stderr".into(), String::from_utf8_lossy(&buf[..n]).into_owned())).is_err() {
                    break;
                }
                wake_err.request_repaint();
            }
        });
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Some(msg) = parse(&line)
                    && tx.send(msg).is_err()
                {
                    return;
                }
                wake.request_repaint();
            }
            let _ = tx.send(Msg::Ended);
            wake.request_repaint();
        });
        Ok(Self { child, stdin, rx })
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        let line = message.to_string() + "\n";
        self.stdin.write_all(line.as_bytes()).and_then(|_| self.stdin.flush()).map_err(|e| format!("Python stopped taking input: {e}"))
    }

    pub fn run(&mut self, code: &str) -> Result<(), String> {
        self.send(serde_json::json!({"op": "run", "code": code}))
    }

    pub fn interrupt(&mut self) {
        let _ = self.send(serde_json::json!({"op": "interrupt"}));
    }

    #[cfg(test)]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Kernel {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn kernel() -> Option<Kernel> {
        let python: PathBuf = ["python", "python3"].iter().find_map(|name| crate::lsp::find_program(name))?;
        let works = crate::terminal::hidden_command(&python.to_string_lossy()).args(["-c", "import sys; print(sys.version_info[0])"]).output().ok()?;
        if String::from_utf8_lossy(&works.stdout).trim() != "3" {
            return None;
        }
        Kernel::start(Some(&python), &std::env::temp_dir(), &[], eframe::egui::Context::default()).ok()
    }

    fn until_done(k: &Kernel) -> Vec<Msg> {
        let mut out = vec![];
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            match k.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(Msg::Ready(_)) => {}
                Ok(done @ Msg::Done(..)) => {
                    out.push(done);
                    return out;
                }
                Ok(Msg::Ended) => panic!("python ended: {out:?}"),
                Ok(msg) => out.push(msg),
                Err(_) => {}
            }
        }
        panic!("no reply from python: {out:?}");
    }

    fn text(msgs: &[Msg], stream: &str) -> String {
        msgs.iter().filter_map(|m| if let Msg::Stream(name, text) = m { (name == stream).then_some(text.as_str()) } else { None }).collect()
    }

    #[test]
    fn driver_runs_cells_streams_and_keeps_state() {
        let Some(mut k) = kernel() else {
            eprintln!("python not found, driver test skipped");
            return;
        };
        k.run("print('one')\nimport sys\nprint('two', file=sys.stderr)\nprint('three')").unwrap();
        let msgs = until_done(&k);
        let order: Vec<&str> = msgs.iter().filter_map(|m| if let Msg::Stream(_, t) = m { Some(t.as_str()) } else { None }).filter(|t| t.trim().len() > 1).collect();
        assert_eq!(order, ["one", "two", "three"]);
        assert_eq!(msgs.last(), Some(&Msg::Done(1, true)));

        k.run("x = 20\nx * 2 + 2").unwrap();
        let msgs = until_done(&k);
        assert!(matches!(&msgs[0], Msg::Data(Some(2), data) if data["text/plain"] == "42"), "{msgs:?}");

        k.run("x + 1;").unwrap();
        assert_eq!(until_done(&k), [Msg::Done(3, true)]);

        k.run("def f():\n    return 1 / 0\nf()").unwrap();
        let msgs = until_done(&k);
        let Some(Msg::Error(name, value, tb)) = msgs.iter().find(|m| matches!(m, Msg::Error(..))) else { panic!("{msgs:?}") };
        assert_eq!((name.as_str(), value.as_str()), ("ZeroDivisionError", "division by zero"));
        let joined = tb.join("\n");
        assert!(joined.contains("<cell 4>") && joined.contains("return 1 / 0") && !joined.contains("_run"), "{joined}");
        assert_eq!(msgs.last(), Some(&Msg::Done(4, false)));

        k.run("print('{\"t\": \"done\", \"count\": 99, \"ok\": true}')\nprint(x)").unwrap();
        let msgs = until_done(&k);
        assert!(text(&msgs, "stdout").contains("\"count\": 99") && text(&msgs, "stdout").contains("20"));
        assert_eq!(msgs.last(), Some(&Msg::Done(5, true)));

        k.run("import os\nos.write(1, b'raw\\n')\n'ok'").unwrap();
        let msgs = until_done(&k);
        assert!(text(&msgs, "stderr").contains("raw") || msgs.iter().any(|m| matches!(m, Msg::Data(..))), "{msgs:?}");

        k.run("class P:\n    def _repr_png_(self):\n        return b'\\x89PNG\\r\\n\\x1a\\n'\nP()").unwrap();
        let msgs = until_done(&k);
        assert!(matches!(&msgs[0], Msg::Data(Some(_), data) if data["image/png"] == "iVBORw0KGgo="), "{msgs:?}");

        k.run("display(P(), 5)").unwrap();
        let msgs = until_done(&k);
        assert_eq!(msgs.iter().filter(|m| matches!(m, Msg::Data(None, _))).count(), 2, "{msgs:?}");
    }

    #[test]
    fn driver_interrupts_a_long_loop_and_restart_clears_state() {
        let Some(mut k) = kernel() else {
            eprintln!("python not found, driver test skipped");
            return;
        };
        k.run("y = 5").unwrap();
        until_done(&k);
        k.run("import time\nprint('start')\nwhile True:\n    time.sleep(0.01)").unwrap();
        let started = Instant::now();
        loop {
            match k.rx.recv_timeout(Duration::from_secs(30)) {
                Ok(Msg::Stream(_, t)) if t.contains("start") => break,
                Ok(_) => {}
                Err(_) => panic!("loop never started"),
            }
        }
        k.interrupt();
        let msgs = until_done(&k);
        assert!(msgs.iter().any(|m| matches!(m, Msg::Error(name, ..) if name == "KeyboardInterrupt")), "{msgs:?}");
        assert!(started.elapsed() < Duration::from_secs(20));
        k.run("print(y)").unwrap();
        assert!(text(&until_done(&k), "stdout").contains('5'));
        let pid = k.pid();
        drop(k);
        let Some(fresh) = kernel() else { return };
        assert_ne!(fresh.pid(), pid);
        let mut fresh = fresh;
        fresh.run("y").unwrap();
        let msgs = until_done(&fresh);
        assert!(msgs.iter().any(|m| matches!(m, Msg::Error(name, ..) if name == "NameError")), "{msgs:?}");
    }

    #[test]
    fn protocol_lines_parse() {
        assert_eq!(parse(r#"{"t": "done", "count": 3, "ok": true}"#), Some(Msg::Done(3, true)));
        assert_eq!(parse(r#"{"t": "stream", "name": "stdout", "text": "hi"}"#), Some(Msg::Stream("stdout".into(), "hi".into())));
        assert_eq!(parse("not json"), None);
        assert!(program(None, Path::new(r"\\wsl.localhost\Ubuntu\home\me")).is_ok_and(|p| p == "python3"));
    }
}
