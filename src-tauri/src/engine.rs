//! Background threads: capture and send colours, and check that WLED is reachable.

use crate::layout::{self, Led};
use crate::screen::Screen;
use crate::settings::Settings;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

const WLED_UDP_PORT: u16 = 21324;
/// WLED goes back to its own effect this long after the last packet.
const TIMEOUT_SECONDS: u8 = 2;

#[derive(Default, Clone, serde::Serialize)]
pub struct Status {
    /// None until the first check finishes.
    pub reachable: Option<bool>,
    pub fps: f32,
    pub error: Option<String>,
    /// Current colours before brightness, for the preview.
    pub colors: Vec<[u8; 3]>,
}

#[derive(Default)]
pub struct Engine {
    settings: Mutex<Settings>,
    status: Mutex<Status>,
    revision: AtomicU64,
    pub test: AtomicBool,
    /// Segment whose LEDs are lit white, and until when.
    highlight: Mutex<Option<(usize, Instant)>>,
}

/// A panic elsewhere must not freeze the whole app, so poisoned locks are reused.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn start(settings: Settings) -> Arc<Self> {
        let engine = Arc::new(Engine { settings: Mutex::new(settings), revision: AtomicU64::new(1), ..Default::default() });
        let e = engine.clone();
        thread::spawn(move || e.stream());
        let e = engine.clone();
        thread::spawn(move || e.watch());
        engine
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Validates, saves to disk and applies.
    pub fn apply(&self, new: Settings) -> Result<(), String> {
        new.validate()?;
        crate::settings::save(&new)?;
        *lock(&self.settings) = new;
        self.revision.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let mut s = self.settings();
        change(&mut s);
        self.apply(s)
    }

    /// Lights one path segment's LEDs for a few seconds, to find it on the strip.
    pub fn highlight(&self, segment: usize) {
        *lock(&self.highlight) = Some((segment, Instant::now() + Duration::from_secs(3)));
    }

    fn stream(&self) {
        let mut seen = 0;
        let mut settings = Settings::default();
        let mut leds: Vec<Led> = Vec::new();
        let mut socket: Option<UdpSocket> = None;
        let mut screen: Option<Screen> = None;
        let mut colors: Vec<[f32; 3]> = Vec::new();
        let started = Instant::now();
        let (mut frames, mut second) = (0u32, Instant::now());
        loop {
            let tick = Instant::now();
            let revision = self.revision.load(Ordering::SeqCst);
            if revision != seen {
                seen = revision;
                let next = self.settings();
                if next.off_monitors != settings.off_monitors {
                    screen = None;
                }
                settings = next;
                leds = layout::leds(&settings);
                colors.resize(settings.leds, [0.0; 3]);
                socket = None;
            }
            let test = self.test.load(Ordering::SeqCst);
            let highlight = lock(&self.highlight).filter(|h| tick < h.1).map(|h| h.0);
            if !settings.enabled && !test && highlight.is_none() {
                screen = None;
                let mut status = lock(&self.status);
                status.fps = 0.0;
                status.colors.clear();
                drop(status);
                thread::sleep(Duration::from_millis(200));
                continue;
            }
            let mut error = None;
            if socket.is_none() && !settings.host.is_empty() {
                match connect(&settings.host) {
                    Ok(s) => socket = Some(s),
                    Err(e) => error = Some(e),
                }
            }
            if let Some(segment) = highlight {
                colors = leds.iter().map(|l| if l.segment == segment { [255.0; 3] } else { [0.0; 3] }).collect();
            } else if test {
                colors = test_colors(settings.leds, started.elapsed().as_secs() as usize / 2);
            } else {
                if screen.is_none() {
                    match Screen::new(&settings.off_monitors) {
                        Ok(s) => screen = Some(s),
                        Err(e) => error = Some(e),
                    }
                }
                if let Some(screen) = screen.as_mut() {
                    if screen.capture() {
                        for (color, led) in colors.iter_mut().zip(&leds) {
                            let target = saturate(screen.sample(led.rect, settings.method), settings.saturation);
                            for (c, t) in color.iter_mut().zip(target) {
                                *c = *c * settings.smoothing + t * (1.0 - settings.smoothing);
                            }
                        }
                    }
                }
            }
            if let Some(s) = &socket {
                // A failed send is transient (Wi-Fi drop); the next frame tries again.
                if let Err(e) = s.send(&packet(&colors, settings.brightness)) {
                    error = Some(e.to_string());
                }
            }
            frames += 1;
            {
                let mut status = lock(&self.status);
                status.error = error.clone();
                status.colors = colors.iter().map(|c| c.map(|v| v.round().clamp(0.0, 255.0) as u8)).collect();
                if second.elapsed() >= Duration::from_secs(1) {
                    status.fps = frames as f32 / second.elapsed().as_secs_f32();
                    (frames, second) = (0, Instant::now());
                }
            }
            // Back off when something is broken instead of retrying at full rate.
            let frame = if error.is_some() { Duration::from_secs(1) } else { Duration::from_secs(1) / settings.fps };
            thread::sleep(frame.saturating_sub(tick.elapsed()));
        }
    }

    /// Asks WLED for its info once a minute; UDP alone can't tell whether it is there.
    /// A complete request, rarely: this is a small chip that is already busy.
    fn watch(&self) {
        let mut host = String::new();
        let mut next = Instant::now();
        loop {
            let current = self.settings().host;
            if current != host || Instant::now() >= next {
                host = current;
                let ok = (!host.is_empty()).then(|| info(&host, 80).is_some());
                lock(&self.status).reachable = ok;
                next = Instant::now() + Duration::from_secs(60);
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}

/// The first IPv4 address of a host. WLED's realtime protocol is IPv4, and
/// `.local` names can resolve to IPv6 first.
fn address(host: &str, port: u16) -> Option<SocketAddr> {
    (host, port).to_socket_addrs().ok()?.find(SocketAddr::is_ipv4)
}

/// `GET /json/info`, if the server answers with 200 and JSON. Reads the whole reply
/// so the connection closes cleanly on WLED's side.
fn info(host: &str, port: u16) -> Option<serde_json::Value> {
    let timeout = Duration::from_secs(5);
    let mut stream = TcpStream::connect_timeout(&address(host, port)?, timeout).ok()?;
    // HTTP/1.0, so the body is never sent in chunks.
    let request = format!("GET /json/info HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.write_all(request.as_bytes()).ok()?;
    let mut reply = Vec::new();
    // Bounded: the real reply is about 1 KB.
    let _ = stream.take(16 * 1024).read_to_end(&mut reply);
    let text = String::from_utf8_lossy(&reply);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if head.split_whitespace().nth(1) != Some("200") {
        return None;
    }
    serde_json::from_str(body).ok()
}

/// What a WLED controller says about itself.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Wled {
    pub name: String,
    pub version: String,
    pub leds: usize,
}

fn wled(info: &serde_json::Value) -> Option<Wled> {
    let text = |key: &str| info[key].as_str().unwrap_or_default().chars().take(64).collect();
    let leds = usize::try_from(info["leds"]["count"].as_u64()?).ok()?;
    Some(Wled { name: text("name"), version: text("ver"), leds })
}

/// Checks that there is a WLED controller at `host`.
pub fn probe(host: &str) -> Result<Wled, String> {
    let info = info(host, 80).ok_or_else(|| format!("Nothing answered at {host}. Check the address and that WLED is on the same network."))?;
    wled(&info).ok_or_else(|| format!("{host} answered, but it is not a WLED controller."))
}

fn connect(host: &str) -> Result<UdpSocket, String> {
    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let address = address(host, WLED_UDP_PORT).ok_or_else(|| format!("Cannot find {host}"))?;
    socket.connect(address).map_err(|e| format!("{host}: {e}"))?;
    Ok(socket)
}

/// Moves a colour away from (above 1) or towards (below 1) its own grey.
fn saturate(color: [f32; 3], amount: f32) -> [f32; 3] {
    let grey = 0.299 * color[0] + 0.587 * color[1] + 0.114 * color[2];
    color.map(|v| (grey + (v - grey) * amount).clamp(0.0, 255.0))
}

/// WLED DRGB realtime packet: protocol 2, timeout, then R,G,B per LED.
fn packet(colors: &[[f32; 3]], brightness: f32) -> Vec<u8> {
    let mut out = vec![2, TIMEOUT_SECONDS];
    out.extend(colors.iter().flatten().map(|v| (v * brightness).round().clamp(0.0, 255.0) as u8));
    out
}

/// Blocks of 10 LEDs light in turn; LED 1 stays white as the start marker.
fn test_colors(leds: usize, step: usize) -> Vec<[f32; 3]> {
    const PALETTE: [[f32; 3]; 3] = [[255.0, 0.0, 0.0], [0.0, 255.0, 0.0], [0.0, 0.0, 255.0]];
    let block = step % leds.div_ceil(10);
    let mut colors = vec![[0.0; 3]; leds];
    for (_, c) in colors.iter_mut().enumerate().filter(|(i, _)| i / 10 == block) {
        *c = PALETTE[block % 3];
    }
    if let Some(first) = colors.first_mut() {
        *first = [255.0; 3];
    }
    colors
}

#[cfg(test)]
mod tests {
    #[test]
    fn health_check_wants_a_200_reply() {
        use std::io::{Read, Write};
        for (status, expected) in [("200 OK", true), ("503 Busy", false)] {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = server.local_addr().unwrap().port();
            let thread = std::thread::spawn(move || {
                let (mut s, _) = server.accept().unwrap();
                let mut request = [0; 256];
                let n = s.read(&mut request).unwrap();
                assert!(request[..n].starts_with(b"GET /json/info "));
                write!(s, "HTTP/1.1 {status}\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
            });
            assert_eq!(super::info("127.0.0.1", port).is_some(), expected);
            thread.join().unwrap();
        }
    }

    #[test]
    fn wled_info_is_recognised() {
        let info = serde_json::json!({"name": "Desk", "ver": "0.15.3", "leds": {"count": 144}});
        assert_eq!(super::wled(&info), Some(super::Wled { name: "Desk".into(), version: "0.15.3".into(), leds: 144 }));
        assert_eq!(super::wled(&serde_json::json!({"name": "a printer"})), None);
    }

    #[test]
    fn packet_is_drgb_with_brightness() {
        assert_eq!(super::packet(&[[200.0, 100.0, 0.0]], 0.5), [2, 2, 100, 50, 0]);
    }

    #[test]
    fn saturation_keeps_grey_and_can_remove_colour() {
        assert_eq!(super::saturate([90.0; 3], 2.0).map(f32::round), [90.0; 3]);
        assert_eq!(super::saturate([255.0, 0.0, 0.0], 0.0).map(f32::round), [76.0; 3]);
    }

    #[test]
    fn test_pattern_keeps_the_start_marker() {
        let c = super::test_colors(25, 2);
        assert_eq!((c[0], c[19], c[20]), ([255.0; 3], [0.0; 3], [0.0, 0.0, 255.0]));
    }
}
