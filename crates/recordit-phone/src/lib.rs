#![forbid(unsafe_code)]
#![allow(deprecated)]

//! Local HTTPS + WebSocket Wi-Fi phone camera & microphone server with QR code pairing.
//! Works on both iPhone (Safari) and Android (Chrome) with zero app install, preserving
//! true live portrait/landscape orientation and streaming phone microphone audio.

use qrcode::QrCode;
use recordit_capture::{AudioMixer, CapturedVideoFrame, FrameSlot};
use recordit_core::VideoOrientation;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::Deserialize;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

const MOBILE_HTML: &str = include_str!("mobile_page.html");

/// Live status of the Wi-Fi phone camera pairing server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhoneStatus {
    pub url: String,
    pub connected: bool,
    pub device_name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub is_portrait: bool,
}

#[derive(Deserialize)]
struct PhoneMetaPacket {
    device: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    portrait: Option<bool>,
}

/// Running local Wi-Fi phone camera server. Dropping stops the listener thread cleanly.
pub struct PhoneCameraServer {
    url: String,
    qr_rgba: (u32, u32, Vec<u8>),
    status: Arc<Mutex<PhoneStatus>>,
    stop: Arc<AtomicBool>,
}

impl PhoneCameraServer {
    pub fn start(frame_slot: FrameSlot, mixer: AudioMixer) -> Result<Self, String> {
        // Install rustls ring crypto provider once if not already set.
        let _ = rustls::crypto::ring::default_provider().install_default();

        let lan_ip = detect_lan_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let listener = TcpListener::bind(("0.0.0.0", 8443))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| format!("Could not bind phone camera port: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Could not configure socket: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Could not read bound port: {e}"))?
            .port();

        let url = format!("https://{lan_ip}:{port}");
        let qr_rgba = render_qr_rgba(&url, 6);

        let tls_config = build_ephemeral_tls(&lan_ip.to_string())?;
        let status = Arc::new(Mutex::new(PhoneStatus {
            url: url.clone(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let status_bg = Arc::clone(&status);
        let stop_bg = Arc::clone(&stop);

        std::thread::Builder::new()
            .name("recordit-phone-server".into())
            .spawn(move || {
                accept_loop(listener, tls_config, frame_slot, mixer, status_bg, stop_bg);
            })
            .map_err(|e| format!("Failed to spawn phone server thread: {e}"))?;

        Ok(Self {
            url,
            qr_rgba,
            status,
            stop,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns `(width, height, rgba_bytes)` for mounting directly in `rune::Pixels`.
    pub fn qr_bitmap(&self) -> (u32, u32, &[u8]) {
        (self.qr_rgba.0, self.qr_rgba.1, &self.qr_rgba.2)
    }

    pub fn status(&self) -> PhoneStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| PhoneStatus {
                url: self.url.clone(),
                ..Default::default()
            })
    }
}

impl Drop for PhoneCameraServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Renders a crisp high-contrast RGBA8 QR code bitmap with a 3-module white quiet zone.
pub fn render_qr_rgba(data: &str, module_px: u32) -> (u32, u32, Vec<u8>) {
    let code = QrCode::new(data.as_bytes()).expect("valid QR payload");
    let modules = code.width() as u32;
    let quiet = 3u32;
    let total_mods = modules + quiet * 2;
    let size = total_mods * module_px;
    let mut rgba = vec![255u8; (size as usize) * (size as usize) * 4];

    for my in 0..modules {
        for mx in 0..modules {
            let dark = code[(mx as usize, my as usize)] == qrcode::Color::Dark;
            if !dark {
                continue;
            }
            let px0 = (mx + quiet) * module_px;
            let py0 = (my + quiet) * module_px;
            for dy in 0..module_px {
                for dx in 0..module_px {
                    let x = (px0 + dx) as usize;
                    let y = (py0 + dy) as usize;
                    let idx = (y * size as usize + x) * 4;
                    rgba[idx] = 14;
                    rgba[idx + 1] = 16;
                    rgba[idx + 2] = 22;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }
    (size, size, rgba)
}

fn detect_lan_ip() -> Option<IpAddr> {
    // UDP connect selects the active Wi-Fi/Ethernet interface via OS routing table without sending packets.
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    let addr = sock.local_addr().ok()?.ip();
    if addr.is_loopback() { None } else { Some(addr) }
}

fn build_ephemeral_tls(san_ip: &str) -> Result<Arc<ServerConfig>, String> {
    let mut names = vec!["localhost".to_string(), "recordit.local".to_string()];
    if !names.iter().any(|n| n == san_ip) {
        names.push(san_ip.to_string());
    }
    let certified = rcgen::generate_simple_self_signed(names)
        .map_err(|e| format!("Failed to generate local TLS certificate: {e}"))?;
    let cert_der = CertificateDer::from(certified.cert.der().to_vec());
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        certified.key_pair.serialize_der(),
    ));

    let cfg = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .map_err(|e| format!("Failed to build TLS config: {e}"))?;
    Ok(Arc::new(cfg))
}

fn accept_loop(
    listener: TcpListener,
    tls_config: Arc<ServerConfig>,
    frame_slot: FrameSlot,
    mixer: AudioMixer,
    status: Arc<Mutex<PhoneStatus>>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let tls = Arc::clone(&tls_config);
                let slot = frame_slot.clone();
                let mix = mixer.clone();
                let st = Arc::clone(&status);
                let stop_flag = Arc::clone(&stop);
                let _ = std::thread::Builder::new()
                    .name("recordit-phone-client".into())
                    .spawn(move || {
                        handle_client(stream, tls, slot, mix, st, stop_flag);
                    });
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(80));
            }
        }
    }
}

/// Replays already-peeked HTTP header bytes before reading from the underlying TLS stream.
struct PrependStream<S> {
    prefix: Vec<u8>,
    pos: usize,
    inner: S,
}

impl<S: Read> Read for PrependStream<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.prefix.len() {
            let n = (self.prefix.len() - self.pos).min(buf.len());
            buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

impl<S: Write> Write for PrependStream<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn handle_client(
    tcp: TcpStream,
    tls_config: Arc<ServerConfig>,
    frame_slot: FrameSlot,
    mixer: AudioMixer,
    status: Arc<Mutex<PhoneStatus>>,
    stop: Arc<AtomicBool>,
) {
    let _ = tcp.set_nonblocking(false);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = tcp.set_nodelay(true);

    let Ok(conn) = ServerConnection::new(tls_config) else {
        return;
    };
    let mut tls = StreamOwned::new(conn, tcp);

    // Read the initial HTTP request headers to decide between serving HTML or upgrading to WebSocket.
    let mut req_buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    loop {
        match tls.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                req_buf.extend_from_slice(&chunk[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n") || req_buf.len() > 16_384 {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let req_text = String::from_utf8_lossy(&req_buf);
    let is_ws = req_text.starts_with("GET /ws")
        || req_text.to_ascii_lowercase().contains("upgrade: websocket");

    if !is_ws {
        let body = MOBILE_HTML.as_bytes();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = tls.write_all(resp.as_bytes());
        let _ = tls.write_all(body);
        let _ = tls.flush();
        return;
    }

    let stream = PrependStream {
        prefix: req_buf,
        pos: 0,
        inner: tls,
    };
    let Ok(mut ws) = tungstenite::accept(stream) else {
        return;
    };

    if let Ok(mut g) = status.lock() {
        g.connected = true;
    }
    let session_start = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        match ws.read() {
            Ok(Message::Binary(bytes)) => {
                if bytes.is_empty() {
                    continue;
                }
                match bytes[0] {
                    0x01 => {
                        // Video JPEG frame (preserving phone's live portrait or landscape dimensions).
                        if let Some((w, h, rgba)) = decode_jpeg_rgba(&bytes[1..]) {
                            let pts_ns = session_start.elapsed().as_nanos() as u64;
                            frame_slot.publish(CapturedVideoFrame {
                                width: w,
                                height: h,
                                orientation: VideoOrientation::Deg0,
                                pts_ns,
                                rgba: Arc::from(rgba),
                            });
                            if let Ok(mut g) = status.lock() {
                                g.width = w;
                                g.height = h;
                                g.is_portrait = h > w;
                            }
                        }
                    }
                    0x02 => {
                        // Phone mic 48 kHz mono i16 PCM -> interleaved stereo f32 into AudioMixer.
                        let pcm = &bytes[1..];
                        let sample_count = pcm.len() / 2;
                        if sample_count > 0 {
                            let mut stereo = Vec::with_capacity(sample_count * 2);
                            for pair in pcm.chunks_exact(2) {
                                let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
                                stereo.push(s);
                                stereo.push(s);
                            }
                            mixer.push_phone_stereo_48k(&stereo);
                        }
                    }
                    0x03 => {
                        if let Ok(meta) = serde_json::from_slice::<PhoneMetaPacket>(&bytes[1..])
                            && let Ok(mut g) = status.lock()
                        {
                            if let Some(dev) = meta.device {
                                g.device_name = Some(dev);
                            }
                            if let (Some(w), Some(h)) = (meta.width, meta.height) {
                                g.width = w;
                                g.height = h;
                                g.is_portrait = meta.portrait.unwrap_or(h > w);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(_) => break,
        }
    }

    frame_slot.clear();
    if let Ok(mut g) = status.lock() {
        g.connected = false;
        g.device_name = None;
    }
}

fn decode_jpeg_rgba(jpeg: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = JpegDecoder::new_with_options(std::io::Cursor::new(jpeg), opts);
    let pixels = dec.decode().ok()?;
    let info = dec.info()?;
    Some((info.width as u32, info.height as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_code_renders_valid_square_rgba_bitmap() {
        let (w, h, rgba) = render_qr_rgba("https://192.168.1.42:8443", 4);
        assert_eq!(w, h);
        assert!(w >= 100);
        assert_eq!(rgba.len(), (w as usize) * (h as usize) * 4);
        // Top-left quiet zone pixel must be white.
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
    }

    #[test]
    fn ephemeral_tls_certificate_builds_for_lan_ip() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let cfg = build_ephemeral_tls("192.168.1.42").expect("build self-signed TLS");
        let _ = cfg;
    }
}
