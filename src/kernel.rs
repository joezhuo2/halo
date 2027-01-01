use crate::bisect::Job;
use serde_json::{Map, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

static TAG: AtomicU64 = AtomicU64::new(0);
const BOOT: &str = "exec(eval(open(0,'rb',0,None,None,None,False).readline()))";
const OPEN: &[u8] = b"\0[";
const CLOSE: &[u8] = b"\0]";

pub const DRIVER: &str = r#"
import sys
_path = sys.path[:]
sys.path[:] = [entry for entry in _path if entry not in ('', '.')]
import ast, base64, builtins, io, json, linecache, os, queue, select, signal, threading, tokenize, traceback, types, warnings, _thread
sys.path[:] = _path
os.environ['MPLBACKEND'] = 'Agg'
warnings.filterwarnings('ignore', message='FigureCanvasAgg is non-interactive')
warnings.filterwarnings('ignore', message='Matplotlib is currently using agg')
_proto = os.dup(1)
_size = getattr(select, 'PIPE_BUF', 32000) - 4
_cmds = os.fdopen(os.dup(0), 'r', encoding='utf-8')
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
_lock = threading.Lock()
_running = [False]
_sending = [False]
_late = [False]

def _write(line):
    with _lock:
        for at in range(0, len(line), _size):
            os.write(_proto, b'\0[' + line[at:at + _size] + b'\0]')

def _send(**message):
    line = json.dumps(message, ensure_ascii=False).encode('utf-8', 'replace') + b'\n'
    if threading.current_thread() is not threading.main_thread():
        return _write(line)
    _sending[0] = True
    try:
        _write(line)
    finally:
        _sending[0] = False
    if _late[0]:
        _late[0] = False
        if _running[0]:
            raise KeyboardInterrupt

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
        _late[0] = False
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
    if _sending[0]:
        _late[0] = True
    elif _running[0]:
        raise KeyboardInterrupt

def _stop():
    try:
        if hasattr(signal, 'pthread_kill'):
            signal.pthread_kill(threading.main_thread().ident, signal.SIGINT)
        else:
            signal.raise_signal(signal.SIGINT)
    except Exception:
        _thread.interrupt_main()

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
                _stop()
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
    job: Option<Job>,
    wsl: bool,
    stdin: Sender<String>,
    pub rx: Receiver<Msg>,
}

fn decoded(bytes: &mut Vec<u8>, end: usize, whole: bool) -> String {
    let cut = match std::str::from_utf8(&bytes[..end]) {
        Err(e) if !whole && e.error_len().is_none() => e.valid_up_to(),
        _ => end,
    };
    let text = String::from_utf8_lossy(&bytes[..cut]).into_owned();
    bytes.drain(..cut);
    text
}

#[derive(Default)]
struct Frames {
    rest: Vec<u8>,
    line: Vec<u8>,
    ready: bool,
}

impl Frames {
    fn feed(&mut self, bytes: &[u8]) -> Vec<Msg> {
        self.rest.extend_from_slice(bytes);
        let (mut out, mut raw) = (vec![], String::new());
        let find = |hay: &[u8], needle: &[u8]| hay.windows(2).position(|w| w == needle);
        loop {
            let open = find(&self.rest, OPEN);
            let end = open.unwrap_or(self.rest.len() - usize::from(self.rest.last() == Some(&0)));
            let text = decoded(&mut self.rest, end, open.is_some());
            if self.ready {
                raw.push_str(&text);
            }
            let Some(end) = open.and_then(|_| find(&self.rest[2..], CLOSE)) else { break };
            self.line.extend_from_slice(&self.rest[2..end + 2]);
            self.rest.drain(..end + 4);
            if self.line.last() != Some(&b'\n') {
                continue;
            }
            let Some(msg) = parse(&std::mem::take(&mut self.line)) else { continue };
            self.ready |= matches!(msg, Msg::Ready(_));
            if !raw.is_empty() {
                push(&mut out, Msg::Stream("stdout".into(), std::mem::take(&mut raw)));
            }
            push(&mut out, msg);
        }
        if !raw.is_empty() {
            push(&mut out, Msg::Stream("stdout".into(), raw));
        }
        out
    }
}

fn push(out: &mut Vec<Msg>, msg: Msg) {
    match (out.last_mut(), msg) {
        (Some(Msg::Stream(name, text)), Msg::Stream(next, more)) if *name == next => text.push_str(&more),
        (_, msg) => out.push(msg),
    }
}

fn parse(line: &[u8]) -> Option<Msg> {
    let v: Value = serde_json::from_slice(line).ok()?;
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
        let wsl = crate::wsl::parse(dir).is_some();
        let tag = format!("HALO_KERNEL={}-{}", std::process::id(), TAG.fetch_add(1, Ordering::Relaxed));
        let args = ["-u", "-c", BOOT].map(str::to_owned);
        let (program, args) = match wsl {
            true => crate::wsl::wrap(Some(dir), "env", &[vec![tag.clone(), program], args.to_vec()].concat()),
            false => (program, args.to_vec()),
        };
        let mut command = crate::terminal::hidden_command(&program);
        command.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PYTHONIOENCODING", "utf-8");
        if !wsl && dir.is_dir() {
            command.current_dir(dir);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command.envs(env.iter().map(|(k, v)| (k, v)));
        let mut child = command.spawn().map_err(|e| format!("Python could not start ({program}): {e}"))?;
        let (Some(mut stdin), Some(mut stdout), Some(mut stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            return Err("Python started without its pipes.".into());
        };
        let job = Some(Job::new(&child, wsl.then(|| (dir.to_path_buf(), tag))));
        let (lines, queued) = channel::<String>();
        let _ = lines.send(Value::from(DRIVER).to_string() + "\n");
        std::thread::spawn(move || {
            for line in queued {
                if stdin.write_all(line.as_bytes()).and_then(|_| stdin.flush()).is_err() {
                    return;
                }
            }
        });
        let (tx, rx) = channel();
        let (errors, wake_err) = (tx.clone(), wake.clone());
        std::thread::spawn(move || {
            let (mut buf, mut rest) = ([0u8; 8192], vec![]);
            while let Ok(n) = stderr.read(&mut buf) {
                rest.extend_from_slice(&buf[..n]);
                let end = rest.len();
                let text = decoded(&mut rest, end, n == 0);
                if (!text.is_empty() && errors.send(Msg::Stream("stderr".into(), text)).is_err()) || n == 0 {
                    break;
                }
                wake_err.request_repaint();
            }
        });
        std::thread::spawn(move || {
            let (mut buf, mut frames) = (vec![0u8; 1 << 16], Frames::default());
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 {
                    break;
                }
                for msg in frames.feed(&buf[..n]) {
                    if tx.send(msg).is_err() {
                        return;
                    }
                }
                wake.request_repaint();
            }
            let _ = tx.send(Msg::Ended);
            wake.request_repaint();
        });
        Ok(Self { child, job, wsl, stdin: lines, rx })
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        self.stdin.send(message.to_string() + "\n").map_err(|_| "Python stopped taking input.".to_owned())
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
        match self.job.take() {
            Some(job) if self.wsl => drop(std::thread::spawn(move || job.kill(false))),
            Some(job) => job.kill(false),
            None => {}
        }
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
        Kernel::start(Some(&python()?), &std::env::temp_dir(), &[], eframe::egui::Context::default()).ok()
    }

    fn python() -> Option<PathBuf> {
        let python: PathBuf = ["python", "python3"].iter().find_map(|name| crate::lsp::find_program(name))?;
        let works = crate::terminal::hidden_command(&python.to_string_lossy()).args(["-c", "import sys; print(sys.version_info[0])"]).output().ok()?;
        (String::from_utf8_lossy(&works.stdout).trim() == "3").then_some(python)
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-kernel-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleared(dir: &Path) {
        for _ in 0..100 {
            if std::fs::remove_dir_all(dir).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{} is still in use", dir.display());
    }

    #[test]
    fn interrupt_ends_a_long_sleep() {
        let Some(mut k) = kernel() else { return };
        k.run("import time\nprint('start')\ntime.sleep(600)").unwrap();
        while !matches!(k.rx.recv_timeout(Duration::from_secs(30)), Ok(Msg::Stream(..))) {}
        std::thread::sleep(Duration::from_millis(300));
        let started = Instant::now();
        k.interrupt();
        let msgs = until_done(&k);
        assert!(msgs.iter().any(|m| matches!(m, Msg::Error(name, ..) if name == "KeyboardInterrupt")), "{msgs:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn project_files_named_like_the_standard_library_do_not_stop_the_kernel() {
        let Some(python) = python() else { return };
        let dir = folder("shadow");
        for name in ["types", "queue", "signal", "json", "traceback", "base64"] {
            std::fs::write(dir.join(format!("{name}.py")), "raise RuntimeError('shadowed')\n").unwrap();
        }
        std::fs::write(dir.join("mine.py"), "value = 7\n").unwrap();
        let mut k = Kernel::start(Some(&python), &dir, &[], eframe::egui::Context::default()).unwrap();
        k.run("import mine\nprint(mine.value)").unwrap();
        assert_eq!(text(&until_done(&k), "stdout"), "7\n");
        drop(k);
        cleared(&dir);
    }

    #[test]
    fn a_lone_surrogate_keeps_the_result() {
        let Some(mut k) = kernel() else { return };
        k.run("print('a\\ud800b')\nlen('x')").unwrap();
        let msgs = until_done(&k);
        assert_eq!(text(&msgs, "stdout"), "a?b\n");
        assert!(msgs.iter().any(|m| matches!(m, Msg::Data(Some(_), data) if data["text/plain"] == "1")), "{msgs:?}");
    }

    #[test]
    fn output_of_programs_arrives_in_order_under_its_own_name() {
        let Some(mut k) = kernel() else { return };
        k.run("import subprocess, sys\nprint('one')\nsubprocess.run([sys.executable, '-c', 'import sys; print(\"two é\"); sys.stderr.write(\"bad\")'])\nprint('three')").unwrap();
        let mut msgs = until_done(&k);
        assert_eq!(text(&msgs, "stdout").replace('\r', ""), "one\ntwo é\nthree\n", "{msgs:?}");
        while !text(&msgs, "stderr").contains("bad") {
            msgs.push(k.rx.recv_timeout(Duration::from_secs(30)).unwrap());
        }
    }

    #[test]
    fn programs_a_cell_started_end_with_the_kernel() {
        let Some(mut k) = kernel() else { return };
        let dir = folder("children");
        let file = dir.join("beat");
        let child = format!("import time\nwhile True:\n    open({:?}, 'a').write('x')\n    time.sleep(0.05)", file.to_string_lossy());
        k.run(&format!("import subprocess, sys\nsubprocess.Popen([sys.executable, '-c', {child:?}])\nNone")).unwrap();
        until_done(&k);
        let size = || std::fs::metadata(&file).map_or(0, |m| m.len());
        let end = Instant::now() + Duration::from_secs(30);
        while size() == 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(size() > 0);
        drop(k);
        std::thread::sleep(Duration::from_millis(300));
        let last = size();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(size(), last);
        cleared(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn an_interpreter_that_is_a_batch_file_starts() {
        let Some(python) = python() else { return };
        let dir = folder("batch file");
        let shim = dir.join("python.bat");
        std::fs::write(&shim, format!("@echo off\r\n\"{}\" %*\r\n", python.display())).unwrap();
        let mut k = Kernel::start(Some(&shim), &dir, &[], eframe::egui::Context::default()).unwrap();
        k.run("print('ok')").unwrap();
        assert_eq!(text(&until_done(&k), "stdout"), "ok\n");
        drop(k);
        cleared(&dir);
    }

    #[test]
    fn frames_and_raw_output_are_told_apart_in_any_split() {
        let bytes = [b"noise\0[{\"t\": \"ready\", \"version\": \"3\"}\n\0]" as &[u8], "raw é".as_bytes(), b"\0[{\"t\": \"done\", \0]\0[\"count\": 1, \"ok\": true}\n\0]", b"late"].concat();
        for size in [1, 2, 3, 7, bytes.len()] {
            let mut frames = Frames::default();
            let mut out = vec![];
            for part in bytes.chunks(size) {
                frames.feed(part).into_iter().for_each(|m| push(&mut out, m));
            }
            assert_eq!(out, [Msg::Ready("3".into()), Msg::Stream("stdout".into(), "raw é".into()), Msg::Done(1, true), Msg::Stream("stdout".into(), "late".into())], "{size}");
        }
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
        let order: Vec<&str> = msgs.iter().filter_map(|m| if let Msg::Stream(_, t) = m { Some(t.trim()) } else { None }).filter(|t| !t.is_empty()).collect();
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
        assert_eq!(parse(br#"{"t": "done", "count": 3, "ok": true}"#), Some(Msg::Done(3, true)));
        assert_eq!(parse(br#"{"t": "stream", "name": "stdout", "text": "hi"}"#), Some(Msg::Stream("stdout".into(), "hi".into())));
        assert_eq!(parse(b"not json"), None);
        assert!(program(None, Path::new(r"\\wsl.localhost\Ubuntu\home\me")).is_ok_and(|p| p == "python3"));
    }
}
