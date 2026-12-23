//! Owns the Soloist daemon: starts/stops the process and runs the WebSocket client.

pub mod model;
pub mod process;
mod ws;

use crate::cache::ImageCache;
use crate::config::SoloistConfig;
use model::{Control, Options, Position, QueueItem, Status, Track};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const BUILD_EXPIRED: i32 = 10;
const EXTERNAL_CHECK: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Proc {
    NotRunning,
    Starting,
    Running { pid: u32, external: bool },
    Stopping,
    BuildExpired,
    Failed(String),
}

#[derive(Debug)]
pub enum Event {
    Proc(Proc),
    Socket(bool),
    Auth {
        logged_in: bool,
    },
    Player(PlayerEvent),
    /// An error Soloist reported for a command.
    SoloistError(String),
    Web(crate::webapi::WebEvent),
}

#[derive(Debug)]
pub enum PlayerEvent {
    Snapshot {
        status: Status,
        track: Option<Track>,
        position: Position,
        volume: f32,
        options: Options,
        actions: Vec<String>,
    },
    Track(Option<Track>),
    Status(Status),
    Position(Position),
    Volume(f32),
    Options(Options),
    Queue(Vec<QueueItem>),
    Art {
        url: String,
        image: Arc<egui::ColorImage>,
    },
}

/// Whether Soloist is playing, for the media keys and tray menu.
pub static PLAYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Debug)]
pub enum Cmd {
    Start,
    Stop,
    Quit,
    Control(Control),
}

/// Delivers events to the UI and wakes it; the UI only repaints when something arrives.
#[derive(Clone)]
pub struct Notifier {
    pub tx: std::sync::mpsc::Sender<Event>,
    pub ctx: egui::Context,
}

impl Notifier {
    pub fn send(&self, event: Event) {
        crate::smtc::on_event(&event);
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }
}

/// Runs the supervisor on its own single-threaded runtime.
pub fn spawn(
    cfg: SoloistConfig,
    images: ImageCache,
    notify: Notifier,
) -> (mpsc::UnboundedSender<Cmd>, std::thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = std::thread::Builder::new()
        .name("soloist".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(supervise(cfg, Arc::new(images), rx, notify))
        })
        .expect("spawn soloist thread");
    (tx, handle)
}

struct Running {
    child: Option<Child>, // None when attached to a Soloist NoWave didn't start
    pid: u32,
    socket: JoinHandle<()>,
    controls: mpsc::UnboundedSender<Control>,
    last_line: Arc<Mutex<String>>,
}

async fn supervise(cfg: SoloistConfig, images: Arc<ImageCache>, mut rx: mpsc::UnboundedReceiver<Cmd>, n: Notifier) {
    let mut running: Option<Running> = None;
    loop {
        tokio::select! {
            cmd = rx.recv() => match cmd {
                Some(Cmd::Start) if running.is_none() => running = start(&cfg, &images, &n).await,
                Some(Cmd::Start) => {}
                Some(Cmd::Control(c)) => if let Some(r) = &running { let _ = r.controls.send(c); },
                Some(Cmd::Stop) => if let Some(r) = running.take() { stop(r, &cfg, &n).await },
                Some(Cmd::Quit) | None => {
                    if let Some(r) = running.take() { stop(r, &cfg, &n).await }
                    break;
                }
            },
            proc = wait_exit(&mut running) => {
                if let Some(r) = running.take() {
                    r.socket.abort();
                }
                socket_down(&n);
                tracing::warn!(?proc, "Soloist exited");
                n.send(Event::Proc(proc));
            }
        }
    }
}

/// Waits until Soloist exits and says how it ended.
async fn wait_exit(running: &mut Option<Running>) -> Proc {
    let Some(r) = running else { return std::future::pending().await };
    if let Some(child) = &mut r.child {
        let status = child.wait().await;
        // Its last output, usually the reason, may still be on its way through the pipe.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let last = r.last_line.lock().unwrap().clone();
        return classify_exit(status, &last);
    }
    // A Soloist NoWave didn't start: check now and then that it's still there.
    loop {
        tokio::time::sleep(EXTERNAL_CHECK).await;
        if !process::find_running().contains(&r.pid) {
            return Proc::NotRunning;
        }
    }
}

/// Tells the UI the connection is gone; nothing is playing as far as NoWave knows.
fn socket_down(n: &Notifier) {
    PLAYING.store(false, std::sync::atomic::Ordering::Relaxed);
    n.send(Event::Socket(false));
}

fn classify_exit(status: std::io::Result<ExitStatus>, last_line: &str) -> Proc {
    match status.map(|s| s.code()) {
        Ok(Some(0)) => Proc::NotRunning,
        Ok(Some(BUILD_EXPIRED)) => Proc::BuildExpired,
        Ok(code) => {
            let code = code.map_or("unknown".into(), |c| c.to_string());
            let detail = if last_line.is_empty() { String::new() } else { format!(": {last_line}") };
            Proc::Failed(format!("Soloist exited with code {code}{detail}"))
        }
        Err(e) => Proc::Failed(format!("Lost track of Soloist: {e}")),
    }
}

async fn start(cfg: &SoloistConfig, images: &Arc<ImageCache>, n: &Notifier) -> Option<Running> {
    let socket = || {
        let (tx, rx) = mpsc::unbounded_channel();
        (tokio::spawn(ws::run(cfg.data_dir.clone(), images.clone(), rx, n.clone())), tx)
    };

    if let Some(&pid) = process::find_running().first() {
        tracing::warn!(pid, "Soloist already running; not starting another");
        if cfg.data_dir.join("ws.port").exists() {
            n.send(Event::Proc(Proc::Running { pid, external: true }));
            let (socket, controls) = socket();
            return Some(Running { child: None, pid, socket, controls, last_line: Default::default() });
        }
        n.send(Event::Proc(Proc::Failed(format!(
            "Soloist is already running outside NoWave (PID {pid}) without a WebSocket NoWave can use. \
             Close it, then press Start."
        ))));
        return None;
    }

    n.send(Event::Proc(Proc::Starting));
    match launch(cfg) {
        Ok((child, last_line)) => {
            let pid = child.id().unwrap_or_default();
            tracing::info!(pid, "Soloist started");
            n.send(Event::Proc(Proc::Running { pid, external: false }));
            let (socket, controls) = socket();
            Some(Running { child: Some(child), pid, socket, controls, last_line })
        }
        Err(msg) => {
            tracing::error!("{msg}");
            n.send(Event::Proc(Proc::Failed(msg)));
            None
        }
    }
}

fn launch(cfg: &SoloistConfig) -> Result<(Child, Arc<Mutex<String>>), String> {
    if !cfg.path.is_file() {
        return Err(format!("Soloist not found at {}. Set [soloist] path in config.toml.", cfg.path.display()));
    }
    let key = process::user_env("SOLOIST_API_KEY")
        .ok_or("SOLOIST_API_KEY is not set. Add it as a Windows user environment variable and restart NoWave.")?;
    for dir in [&cfg.data_dir, &cfg.cache_dir] {
        std::fs::create_dir_all(dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
    }
    // No Soloist is running, so any port file is left over from a crash.
    let _ = std::fs::remove_file(cfg.data_dir.join("ws.port"));

    let mut child = Command::new(&cfg.path)
        .arg("--device-name")
        .arg(&cfg.device_name)
        .arg("--api-key")
        .arg(&key)
        .arg("--ws")
        .arg("127.0.0.1:0")
        .arg("--data-dir")
        .arg(&cfg.data_dir)
        .arg("--cache-dir")
        .arg(&cfg.cache_dir)
        // In MB. Without it, Soloist keeps every song it plays.
        .args(["--cache-size", "2048"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(process::CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Couldn't start Soloist: {e}"))?;

    if let Some(handle) = child.raw_handle() {
        process::tie_to_app(handle as _);
    }
    let last_line = Arc::new(Mutex::new(String::new()));
    let key = Arc::new(key);
    if let Some(out) = child.stdout.take() {
        tokio::spawn(forward_output(out, key.clone(), last_line.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(forward_output(err, key, last_line.clone()));
    }
    Ok((child, last_line))
}

/// Logs Soloist's output (with the API key masked) and remembers the last line for error messages.
async fn forward_output(stream: impl AsyncRead + Unpin, key: Arc<String>, last_line: Arc<Mutex<String>>) {
    let mut stream = BufReader::new(stream);
    let mut bytes = Vec::new();
    // Read bytes, not text: stopping at a line that isn't UTF-8 would close Soloist's output.
    while stream.read_until(b'\n', &mut bytes).await.is_ok_and(|n| n > 0) {
        let line = String::from_utf8_lossy(&bytes).trim_end().replace(key.as_str(), "***");
        bytes.clear();
        tracing::info!(target: "soloist", "{line}");
        if !line.trim().is_empty() {
            *last_line.lock().unwrap() = line;
        }
    }
}

async fn stop(r: Running, cfg: &SoloistConfig, n: &Notifier) {
    r.socket.abort();
    socket_down(n);
    let Some(mut child) = r.child else {
        n.send(Event::Proc(Proc::NotRunning)); // detached from an external Soloist; leave it running
        return;
    };
    n.send(Event::Proc(Proc::Stopping));
    if let Some(pid) = child.id()
        && !process::send_ctrl_c(pid)
    {
        tracing::warn!("couldn't send Ctrl+C to Soloist");
    }
    let status = match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(status) => status,
        Err(_) => {
            tracing::warn!("Soloist didn't exit in time; killing it");
            let _ = child.kill().await;
            let _ = std::fs::remove_file(cfg.data_dir.join("ws.port"));
            child.wait().await
        }
    };
    process::restore_ctrl_c();
    tracing::info!(?status, "Soloist stopped");
    n.send(Event::Proc(Proc::NotRunning));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn output_survives_bad_utf8_and_hides_the_key() {
        let last = Arc::new(Mutex::new(String::new()));
        let out: &[u8] = b"caf\xE9\r\nkey is s3cret\r\n\r\n";
        forward_output(out, Arc::new("s3cret".into()), last.clone()).await;
        assert_eq!(*last.lock().unwrap(), "key is ***");
    }
}
