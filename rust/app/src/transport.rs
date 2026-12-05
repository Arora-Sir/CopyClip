//! Line channels to ClipBridge: a persistent `adb shell` pipe, or the HMAC-framed TCP tier.
//!
//! NOTE: The channel is asynchronous. A reader thread pushes every inbound line into an inbox, and ends with `ERR transport-closed` so the pump notices at once.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use copyclip_core::proto;

pub const REMOTE_DEX: &str = "/data/local/tmp/clipbridge.dex";
pub const MAIN_CLASS: &str = "com.mohitarora.copyclip.ClipBridge";
pub const LEGACY_MAIN_CLASS: &str = "me.mohit.copyclip.ClipBridge";
pub const CLOSED: &str = "ERR transport-closed";

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct TransportError(pub String);

pub trait Transport: Send + Sync {
    /// Open the channel and return its inbox. Fails when the peer cannot be reached or never says READY.
    fn start(&self) -> Result<Receiver<String>, TransportError>;
    fn send_line(&self, line: &str) -> Result<(), TransportError>;
    fn close(&self);
    fn alive(&self) -> bool;
    fn mark_dead(&self);
    /// The device's IP address, for the direct stream.
    fn host(&self) -> Option<String>;
}

pub type TransportFactory = Arc<dyn Fn() -> Box<dyn Transport> + Send + Sync>;

#[cfg(windows)]
fn no_window(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000)
}

#[cfg(not(windows))]
fn no_window(cmd: &mut Command) -> &mut Command {
    cmd
}

pub struct Output {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Run a command with a time limit, capturing output, without a console window.
pub fn run(program: &str, args: &[&str], timeout: Duration) -> Result<Output, TransportError> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = no_window(&mut cmd).spawn().map_err(|e| TransportError(format!("cannot run adb ({program:?}): {e}")))?;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(TransportError(format!("{} {} timed out after {:.1}s", program, args.first().unwrap_or(&""), timeout.as_secs_f64())));
            }
        }
    };
    Ok(Output {
        status,
        stdout: String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned(),
        stderr: String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned(),
    })
}

fn spawn_line_reader<R: Read + Send + 'static>(r: R, tx: Sender<String>, dead: Arc<AtomicBool>, name: &str, signal_end: bool) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        let mut reader = BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                    if !line.is_empty() && tx.send(line).is_err() {
                        break;
                    }
                }
            }
        }
        if signal_end {
            dead.store(true, Ordering::Relaxed);
            let _ = tx.send(CLOSED.into());
        }
    });
}

// ------------------------------------------------------------------ adb

pub struct AdbTransport {
    pub device: String,
    dex: PathBuf,
    adb: String,
    connect_timeout: Duration,
    child: Mutex<Option<Child>>,
    stdin: Mutex<Option<ChildStdin>>,
    dead: Arc<AtomicBool>,
}

impl AdbTransport {
    pub fn new(device: &str, dex: PathBuf, adb: &str) -> Self {
        AdbTransport {
            device: device.into(),
            dex,
            adb: adb.into(),
            connect_timeout: Duration::from_secs(15),
            child: Mutex::new(None),
            stdin: Mutex::new(None),
            dead: Arc::new(AtomicBool::new(false)),
        }
    }

    fn adb(&self, args: &[&str], timeout: Duration) -> Result<Output, TransportError> {
        let mut full = vec!["-s", self.device.as_str()];
        full.extend_from_slice(args);
        run(&self.adb, &full, timeout).map_err(|e| {
            if e.0.contains("timed out") {
                TransportError(format!("adb {} on {} timed out after {:.0}s", args[0], self.device, timeout.as_secs_f64()))
            } else {
                e
            }
        })
    }

    fn ensure_connected(&self) -> Result<(), TransportError> {
        let res = run(&self.adb, &["connect", &self.device], self.connect_timeout).map_err(|e| {
            if e.0.contains("timed out") {
                TransportError(format!("adb connect {} timed out after 15.0s", self.device))
            } else {
                e
            }
        })?;
        let blob = format!("{}{}", res.stdout, res.stderr);
        if !blob.to_lowercase().contains("connected") {
            return Err(TransportError(format!(
                "adb connect {} failed: {:?}. If the phone rebooted, wireless ADB needs re-arming (see README).",
                self.device,
                blob.trim()
            )));
        }
        let state = self.adb(&["get-state"], self.connect_timeout)?;
        if state.stdout.trim() != "device" {
            let why = if state.stdout.trim().is_empty() { state.stderr.trim().to_string() } else { state.stdout.trim().to_string() };
            return Err(TransportError(format!("device {} not ready: {why:?}", self.device)));
        }
        Ok(())
    }

    fn push_dex(&self) -> Result<(), TransportError> {
        let local =
            std::fs::metadata(&self.dex).map_err(|_| TransportError(format!("{} missing. Run android\\build_dex.ps1 first.", self.dex.display())))?.len();
        // NOTE: adb push leaves the dex 0666 and /data/local/tmp lets every app traverse it, so the hub makes it 0644.
        // NOTE: The chmod rides on the existing stat call, so an up to date device costs no extra round trip.
        if let Ok(stat) = self.adb(&["shell", &format!("chmod 644 {REMOTE_DEX} 2>/dev/null; stat -c %s {REMOTE_DEX}")], Duration::from_secs(5)) {
            if stat.status == 0 && stat.stdout.trim().parse::<u64>().ok() == Some(local) {
                log::debug!(target: "copyclip.adb", "[{}] remote DEX up to date ({local} bytes); skipping push", self.device);
                return Ok(());
            }
        }
        let dex = self.dex.to_string_lossy().into_owned();
        let res = self.adb(&["push", &dex, REMOTE_DEX], Duration::from_secs(60))?;
        if res.status != 0 {
            return Err(TransportError(format!("adb push failed: {:?}", format!("{}{}", res.stdout, res.stderr).trim())));
        }
        self.adb(&["shell", &format!("chmod 644 {REMOTE_DEX}")], Duration::from_secs(5))?;
        Ok(())
    }
}

impl Transport for AdbTransport {
    fn start(&self) -> Result<Receiver<String>, TransportError> {
        self.ensure_connected()?;
        let _ = self
            .adb(&["shell", &format!("pkill -f {MAIN_CLASS} 2>/dev/null || true; pkill -f {LEGACY_MAIN_CLASS} 2>/dev/null || true")], Duration::from_secs(5));
        self.push_dex()?;
        let serve = format!("CLASSPATH={REMOTE_DEX} app_process / {MAIN_CLASS} serve");
        let mut cmd = Command::new(&self.adb);
        cmd.args(["-s", &self.device, "shell", "-T", &serve]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = no_window(&mut cmd).spawn().map_err(|e| TransportError(format!("cannot start adb shell: {e}")))?;
        let (tx, rx) = mpsc::channel();
        spawn_line_reader(child.stdout.take().unwrap(), tx.clone(), self.dead.clone(), "copyclip-adb-reader", true);
        spawn_line_reader(child.stderr.take().unwrap(), tx, self.dead.clone(), "copyclip-adb-stderr", false);
        *self.stdin.lock().unwrap() = child.stdin.take();
        *self.child.lock().unwrap() = Some(child);
        match rx.recv_timeout(self.connect_timeout) {
            Ok(first) if first.starts_with("READY") => {
                log::info!(target: "copyclip.adb", "ClipBridge up on {} ({first})", self.device);
                Ok(rx)
            }
            Ok(first) => {
                self.close();
                Err(TransportError(format!("unexpected greeting from ClipBridge: {first:?}")))
            }
            Err(e) => {
                self.close();
                Err(TransportError(format!("no READY from ClipBridge: {e}")))
            }
        }
    }

    fn send_line(&self, line: &str) -> Result<(), TransportError> {
        if !self.alive() {
            return Err(TransportError("adb channel is not open".into()));
        }
        let mut guard = self.stdin.lock().unwrap();
        let Some(stdin) = guard.as_mut() else { return Err(TransportError("adb channel is not open".into())) };
        let r = stdin.write_all(format!("{line}\n").as_bytes()).and_then(|_| stdin.flush());
        r.map_err(|e| {
            self.dead.store(true, Ordering::Relaxed);
            TransportError(format!("adb write failed: {e}"))
        })
    }

    fn close(&self) {
        self.dead.store(true, Ordering::Relaxed);
        if let Some(mut stdin) = self.stdin.lock().unwrap().take() {
            let _ = stdin.write_all(b"QUIT\n");
            let _ = stdin.flush();
        }
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(30)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
    }

    fn alive(&self) -> bool {
        !self.dead.load(Ordering::Relaxed)
    }

    fn mark_dead(&self) {
        self.dead.store(true, Ordering::Relaxed);
    }

    fn host(&self) -> Option<String> {
        self.device.split(':').next().map(str::to_string)
    }
}

// ------------------------------------------------------------------ tcp

pub struct TcpTransport {
    pub host: String,
    port: u16,
    key: Vec<u8>,
    timeout: Duration,
    writer: Mutex<Option<TcpStream>>,
    tx_seq: AtomicU64,
    dead: Arc<AtomicBool>,
}

impl TcpTransport {
    pub fn new(host: &str, port: u16, key: Vec<u8>) -> Self {
        TcpTransport {
            host: host.into(),
            port,
            key,
            timeout: Duration::from_secs(15),
            writer: Mutex::new(None),
            tx_seq: AtomicU64::new(0),
            dead: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Transport for TcpTransport {
    fn start(&self) -> Result<Receiver<String>, TransportError> {
        let addr = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut a| a.next())
            .ok_or_else(|| TransportError(format!("cannot reach {}:{}: address not found", self.host, self.port)))?;
        let sock = TcpStream::connect_timeout(&addr, self.timeout).map_err(|e| TransportError(format!("cannot reach {}:{}: {e}", self.host, self.port)))?;
        let _ = sock.set_nodelay(true);
        let _ = sock.set_read_timeout(Some(self.timeout));
        let mut reader = BufReader::new(sock.try_clone().map_err(|e| TransportError(e.to_string()))?);
        let mut w = sock.try_clone().map_err(|e| TransportError(e.to_string()))?;
        proto::client_handshake(&mut reader, &mut w, &self.key).map_err(|e| {
            self.dead.store(true, Ordering::Relaxed);
            TransportError(format!("handshake with {}:{} failed: {e}", self.host, self.port))
        })?;
        let _ = sock.set_read_timeout(None);
        *self.writer.lock().unwrap() = Some(w);
        let (tx, rx) = mpsc::channel();
        let key = self.key.clone();
        let dead = self.dead.clone();
        std::thread::Builder::new()
            .name("copyclip-tcp-reader".into())
            .spawn(move || {
                let mut rx_seq = 0u64;
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
                    if line.is_empty() {
                        continue;
                    }
                    match proto::open_frame(&key, &line, rx_seq) {
                        Ok((seq, payload)) => {
                            rx_seq = seq;
                            if !payload.is_empty() && tx.send(payload).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            log::error!(target: "copyclip.tcp", "dropping unauthenticated frame: {e}");
                            break;
                        }
                    }
                }
                dead.store(true, Ordering::Relaxed);
                let _ = tx.send(CLOSED.into());
            })
            .map_err(|e| TransportError(e.to_string()))?;
        match rx.recv_timeout(self.timeout) {
            Ok(first) if first.starts_with("READY") => {
                log::info!(target: "copyclip.tcp", "ClipBridge up via Termux on {}:{} ({first})", self.host, self.port);
                Ok(rx)
            }
            Ok(first) => {
                self.close();
                Err(TransportError(format!("unexpected greeting: {first:?}")))
            }
            Err(_) => {
                self.close();
                Err(TransportError("no READY from the peer after a successful handshake".into()))
            }
        }
    }

    fn send_line(&self, line: &str) -> Result<(), TransportError> {
        let mut guard = self.writer.lock().unwrap();
        if !self.alive() {
            return Err(TransportError("tcp channel is not open".into()));
        }
        let Some(w) = guard.as_mut() else { return Err(TransportError("tcp channel is not open".into())) };
        let seq = self.tx_seq.fetch_add(1, Ordering::Relaxed) + 1;
        w.write_all(format!("{}\n", proto::seal(&self.key, seq, line)).as_bytes()).map_err(|e| {
            self.dead.store(true, Ordering::Relaxed);
            TransportError(format!("tcp write failed: {e}"))
        })
    }

    fn close(&self) {
        self.dead.store(true, Ordering::Relaxed);
        if let Some(w) = self.writer.lock().unwrap().take() {
            let _ = w.shutdown(std::net::Shutdown::Both);
        }
    }

    fn alive(&self) -> bool {
        !self.dead.load(Ordering::Relaxed)
    }

    fn mark_dead(&self) {
        self.dead.store(true, Ordering::Relaxed);
    }

    fn host(&self) -> Option<String> {
        Some(self.host.clone())
    }
}
