//! MCP-Server: KI-Programme (Claude Code, Claude Desktop, …) steuern den offenen Editor über die Python-API.
//!
//! Das KI-Programm startet `betterGE --mcp` ([`stdio`]). Dieser kleine Prozess spricht MCP über stdin/stdout und reicht
//! jeden Aufruf an den laufenden Editor weiter: über eine Verbindung auf 127.0.0.1, deren Port und Schlüssel in
//! `%LOCALAPPDATA%/betterGE/mcp/<Prozess>.json` stehen. Den Schlüssel kann nur lesen, wer unter diesem Konto läuft.
//!
//! Je Aufruf eine Verbindung mit einer Zeile JSON hin (`token`, `method`, `params`) und einer zurück (`ok` oder `error`).
//! Ausgeführt wird im UI-Thread zwischen zwei Bildern ([`crate::app`], `run_mcp`). Rechte: `scripting::sandbox`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub mod stdio;

/// Längste Anfrage (Quelltext eines Skripts).
const MAX_REQUEST: u64 = 4 << 20;
/// Zeitlimit eines Skripts in Sekunden: Standard und Höchstwert.
pub const TIMEOUT: u64 = 60;
pub const MAX_TIMEOUT: u64 = 600;
/// Mehr Text hilft einem Sprachmodell nicht und füllt nur seinen Kontext.
const MAX_OUTPUT: usize = 40_000;
/// Längste Kante eines Bilds in Pixeln.
const MAX_IMAGE: usize = 1568;

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    token: String,
}

pub type Reply = Result<Value, String>;

/// Ein Aufruf, der auf den UI-Thread wartet.
pub struct Call {
    pub method: String,
    pub params: Value,
    pub reply: mpsc::Sender<Reply>,
}

/// Ordner mit den Zugangsdaten der laufenden Editoren.
pub fn default_dir() -> PathBuf {
    crate::config::local_dir("mcp")
}

pub struct Server {
    calls: mpsc::Receiver<Call>,
    file: PathBuf,
    port: u16,
    stop: Arc<AtomicBool>,
    shot: Option<Shot>,
    pub camera: Option<(u64, crate::camera::EditorCamera)>,
}

impl Server {
    pub fn start(dir: &Path, wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Server> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| std::io::Error::other(e.to_string()))?;
        let token: String = key.iter().map(|b| format!("{b:02x}")).collect();
        std::fs::create_dir_all(dir)?;
        let file = dir.join(format!("{}.json", std::process::id()));
        std::fs::write(&file, serde_json::to_vec(&Endpoint { port, token: token.clone() })?)?;
        let (tx, calls) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, wake) = (stop.clone(), Arc::new(wake));
        std::thread::Builder::new().name("mcp".into()).spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let (tx, wake, token) = (tx.clone(), wake.clone(), token.clone());
                let _ = std::thread::Builder::new().name("mcp-call".into()).spawn(move || serve(stream, &token, &tx, &*wake));
            }
        })?;
        Ok(Server { calls, file, port, stop, camera: None, shot: None })
    }

    /// Nächster Aufruf. Solange ein Bild aussteht, warten die übrigen.
    pub fn next(&mut self) -> Option<Call> {
        if self.shot.is_some() { None } else { self.calls.try_recv().ok() }
    }

    pub fn request_shot(&mut self, call: Call, whole_window: bool) {
        let now = Instant::now();
        self.shot = Some(Shot { call, whole_window, since: now, frames: 0, asked: None });
    }

    /// Ausstehendes Bild voranbringen (jeden Frame). `ready`: Map samt Texturen geladen.
    pub fn poll_shot(&mut self, ctx: &egui::Context, ready: bool) -> Option<Call> {
        let shot = self.shot.as_mut()?;
        if !shot.whole_window {
            ctx.request_repaint();
            shot.frames += 1;
            return if shot.frames >= 2 && (ready || shot.since.elapsed() > Duration::from_secs(10)) {
                self.shot.take().map(|s| s.call)
            } else {
                None
            };
        }
        self.poll_window(ctx, ready);
        None
    }

    fn poll_window(&mut self, ctx: &egui::Context, ready: bool) {
        let Some(shot) = &mut self.shot else { return };
        ctx.request_repaint();
        shot.frames += 1;
        let view = ViewRect::get(ctx).filter(|_| !shot.whole_window);
        let window = view.map_or(egui::ViewportId::ROOT, |v| v.window);
        if let Some(asked) = shot.asked {
            let image = ctx.input_for(window, |i| i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
            let reply = match image {
                Some(image) => encode(&image, view.map(|v| v.pixels())),
                None if asked.elapsed() > Duration::from_secs(10) => Err("No picture received. The Better GE window may be minimized.".into()),
                None => return,
            };
            if let Some(shot) = self.shot.take() {
                let _ = shot.call.reply.send(reply);
            }
            return;
        }
        // Erst muss die neue Kamera gezeichnet sein; nachladende Texturen halten das Bild höchstens kurz auf.
        if shot.frames > 3 && (ready || shot.since.elapsed() > Duration::from_secs(10)) {
            shot.asked = Some(Instant::now());
            ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Screenshot(Default::default()));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_file(&self.file);
        // Den wartenden Thread aus `accept` holen
        let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_millis(200));
    }
}

fn same(a: &str, b: &str) -> bool {
    // Dauer unabhängig davon, wie viele Zeichen stimmen
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn serve(stream: TcpStream, token: &str, calls: &mpsc::Sender<Call>, wake: &dyn Fn()) {
    exchange(stream, token, |method, params| {
        let (tx, rx) = mpsc::channel();
        if calls.send(Call { method, params, reply: tx }).is_err() {
            return Err("Better GE is closing".into());
        }
        wake();
        rx.recv_timeout(Duration::from_secs(MAX_TIMEOUT + 60)).unwrap_or_else(|_| Err("Better GE did not answer".into()))
    });
}

/// One loopback request. The standalone server uses this synchronously so that
/// document changes are ordered and the last reply is flushed before shutdown.
pub(crate) fn exchange(stream: TcpStream, token: &str, handle: impl FnOnce(String,Value) -> Reply) {
    #[derive(Deserialize)]
    struct Request {
        token: String,
        method: String,
        #[serde(default)]
        params: Value,
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut line = String::new();
    if BufReader::new((&stream).take(MAX_REQUEST)).read_line(&mut line).is_err() {
        return;
    }
    let Ok(request) = serde_json::from_str::<Request>(&line) else { return };
    if !same(&request.token, token) {
        return;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_secs(60)));
    let answer = handle(request.method,request.params);
    let answer = match answer {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    };
    let mut out = std::io::BufWriter::new(stream);
    if serde_json::to_writer(&mut out,&answer).is_ok() {
        let _ = writeln!(out);
    }
}

/// Ausgabe kürzen, Anfang und Ende bleiben.
pub fn shorten(text: &str) -> String {
    let count = text.chars().count();
    if count <= MAX_OUTPUT {
        return text.to_string();
    }
    let half = MAX_OUTPUT / 2;
    let (head, tail): (String, String) = (text.chars().take(half).collect(), text.chars().skip(count - half).collect());
    format!("{head}\n[… {} characters left out …]\n{tail}", count - 2 * half)
}

// ------------------------------------------------------------------ Bilder

struct Shot {
    call: Call,
    whole_window: bool,
    since: Instant,
    frames: u32,
    asked: Option<Instant>,
}

/// Lage des 3D-Fensters im letzten Bild.
#[derive(Clone, Copy)]
struct ViewRect {
    rect: egui::Rect,
    scale: f32,
    window: egui::ViewportId,
    time: f64,
}

impl ViewRect {
    fn id() -> egui::Id {
        egui::Id::new("mcp-viewport-rect")
    }

    /// `None`, wenn der Viewport gerade nicht zu sehen ist.
    fn get(ctx: &egui::Context) -> Option<ViewRect> {
        let v: ViewRect = ctx.data(|d| d.get_temp(Self::id()))?;
        let now = ctx.input_for(v.window, |i| i.time);
        (now - v.time < 1.0).then_some(v)
    }

    fn pixels(&self) -> [usize; 4] {
        let px = |v: f32| (v * self.scale).round().max(0.0) as usize;
        [px(self.rect.left()), px(self.rect.top()), px(self.rect.width()), px(self.rect.height())]
    }
}

/// Der Viewport meldet beim Zeichnen seine Fläche.
pub fn remember_viewport(ui: &egui::Ui, rect: egui::Rect) {
    let ctx = ui.ctx();
    let v = ViewRect { rect, scale: ctx.pixels_per_point(), window: ctx.viewport_id(), time: ctx.input(|i| i.time) };
    ctx.data_mut(|d| d.insert_temp(ViewRect::id(), v));
}

/// Ausschnitt `[x, y, breite, höhe]`, auf [`MAX_IMAGE`] verkleinert, als PNG in Base64.
pub fn encode(image: &egui::ColorImage, crop: Option<[usize; 4]>) -> Reply {
    use base64::Engine;
    let [iw, ih] = image.size;
    let [x, y, w, h] = crop.unwrap_or([0, 0, iw, ih]);
    let (x, y) = (x.min(iw), y.min(ih));
    let (w, h) = (w.min(iw - x), h.min(ih - y));
    if w == 0 || h == 0 {
        return Err("The 3D view is not visible".into());
    }
    let long = w.max(h).max(MAX_IMAGE);
    let (tw, th) = ((w * MAX_IMAGE.min(long) / long).max(1), (h * MAX_IMAGE.min(long) / long).max(1));
    let (tw, th) = if long == MAX_IMAGE { (w, h) } else { (tw, th) };
    let mut rgb = Vec::with_capacity(tw * th * 3);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1));
            let mut sum = [0u32; 3];
            for py in y0..y1 {
                for p in &image.pixels[(y + py) * iw + x + x0..(y + py) * iw + x + x1] {
                    sum[0] += u32::from(p.r());
                    sum[1] += u32::from(p.g());
                    sum[2] += u32::from(p.b());
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            rgb.extend(sum.map(|s| (s / n) as u8));
        }
    }
    let mut data = Vec::new();
    let mut png = png::Encoder::new(&mut data, tw as u32, th as u32);
    png.set_color(png::ColorType::Rgb);
    png.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| e.to_string())?;
    Ok(json!({ "png": base64::engine::general_purpose::STANDARD.encode(&data), "width": tw, "height": th }))
}

// ------------------------------------------------------------------ Einrichten

fn exe() -> String {
    std::env::current_exe().map_or_else(|_| "betterGE.exe".into(), |p| p.display().to_string())
}

/// Befehl, der den Server in Claude Code einträgt.
pub fn claude_code_command() -> String {
    format!("claude mcp add --scope user better-ge -- \"{}\" --mcp", exe())
}

/// Eintrag für `claude_desktop_config.json` und andere Programme mit derselben Form.
pub fn json_config() -> String {
    let config = json!({ "mcpServers": { "better-ge": { "command": exe(), "args": ["--mcp"] } } });
    serde_json::to_string_pretty(&config).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("betterGE-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn calls_need_the_key_and_reach_the_editor() {
        let dir = dir("server");
        let (woken, waker) = mpsc::channel();
        let woken = std::sync::Mutex::new(woken);
        let mut server = Server::start(&dir, move || woken.lock().unwrap().send(()).unwrap()).unwrap();
        let folder = dir.clone();
        let client = std::thread::spawn(move || stdio::call(&folder, "echo", json!({ "x": 1 })));
        waker.recv_timeout(Duration::from_secs(10)).unwrap();
        let call = server.next().unwrap();
        assert_eq!((call.method.as_str(), &call.params["x"]), ("echo", &json!(1)));
        call.reply.send(Ok(json!("da"))).unwrap();
        assert_eq!(client.join().unwrap(), Ok(json!("da")));

        // Falscher Schlüssel: keine Antwort, kein Aufruf
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, server.port)).unwrap();
        writeln!(s, "{}", json!({ "token": "0".repeat(64), "method": "run_python" })).unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.is_empty() && server.next().is_none());

        drop(server);
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "Zugangsdaten aufgeräumt");
        let e = stdio::call(&dir, "echo", Value::Null).unwrap_err();
        assert!(e.contains("Settings"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_are_cropped_and_scaled_down() {
        let image = egui::ColorImage::filled([4000, 1000], egui::Color32::from_rgb(10, 20, 30));
        let v = encode(&image, None).unwrap();
        assert_eq!((&v["width"], &v["height"]), (&json!(1568), &json!(392)));
        let v = encode(&image, Some([3900, 900, 500, 500])).unwrap();
        assert_eq!((&v["width"], &v["height"]), (&json!(100), &json!(100)));
        assert!(encode(&image, Some([5000, 0, 10, 10])).is_err());
    }

    #[test]
    fn long_output_keeps_both_ends() {
        let s = shorten(&format!("a{}z", "ü".repeat(MAX_OUTPUT)));
        assert!(s.starts_with('a') && s.ends_with('z') && s.contains("2 characters left out"));
        assert_eq!(shorten("kurz"), "kurz");
    }
}
