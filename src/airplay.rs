//! AirPlay to speakers on the network, like the Mac app's AirPlay menu. Classic RAOP (AirPlay 1,
//! unencrypted): RTSP sets the stream up, then the app's audio goes out as uncompressed ALAC
//! frames over RTP/UDP, with NTP-style timing the receiver syncs to. Sonos, AirPort Express,
//! shairport-sync and most AirPlay speakers and TVs take that; receivers that only speak AirPlay 2
//! with pairing (HomePod, Apple TV) don't offer it and aren't listed.
//!
//! The audio is the page's Web Audio output (see player.html), sent on in real time to the one
//! receiver; nothing is stored.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;

const RATE: u32 = 44_100;
/// Frames per packet, as iTunes sends them.
const FRAMES: usize = 352;
/// The receiver plays audio this long after it was sent (AirPlay's usual 2 s buffer).
const LATENCY: u32 = 2 * RATE;
/// Input kept queued ahead of the sender, to ride out the page's uneven delivery (frames).
const CUSHION: usize = RATE as usize * 15 / 100;
/// More than this queued means the page's audio clock ran ahead of ours: drop back to the cushion.
const TOO_MUCH: usize = RATE as usize * 6 / 10;
/// How far what the receiver plays lags behind the page (its buffer, our cushion, the page's batches).
pub const DELAY: f64 = 2.2;

/// A receiver found on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub addr: SocketAddr,
}

/// Watches the network for AirPlay receivers; the full list arrives each time it changes.
pub fn discover() -> Result<futures::channel::mpsc::UnboundedReceiver<Vec<Device>>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let events = daemon.browse("_raop._tcp.local.")?;
    let (tx, rx) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let _daemon = daemon; // browsing goes on while this thread runs
        let mut found: Vec<(String, Device)> = Vec::new();
        while let Ok(event) = events.recv() {
            match event {
                mdns_sd::ServiceEvent::ServiceResolved(s) => {
                    // Unencrypted streams (et 0) of Apple Lossless (cn 1): what this sender speaks.
                    let has = |key: &str, v: &str| s.get_property_val_str(key).is_some_and(|l| l.split(',').any(|x| x.trim() == v));
                    let Some(ip) = s.get_addresses_v4().into_iter().next() else { continue };
                    if !(has("et", "0") && has("cn", "1")) {
                        continue;
                    }
                    let fullname = s.get_fullname().to_string();
                    let device = Device { name: display_name(&fullname), addr: SocketAddr::new(IpAddr::V4(ip), s.get_port()) };
                    found.retain(|(f, _)| *f != fullname);
                    found.push((fullname, device));
                }
                mdns_sd::ServiceEvent::ServiceRemoved(_, fullname) => found.retain(|(f, _)| *f != fullname),
                _ => continue,
            }
            let mut list: Vec<Device> = found.iter().map(|(_, d)| d.clone()).collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            if tx.unbounded_send(list).is_err() {
                break;
            }
        }
    });
    Ok(rx)
}

/// "F0F6C18AE1E6@Küche._raop._tcp.local." -> "Küche".
fn display_name(fullname: &str) -> String {
    let instance = fullname.split("._raop.").next().unwrap_or(fullname);
    instance.split_once('@').map_or(instance, |(_, n)| n).replace("\\.", ".").replace("\\\\", "\\")
}

/// Audio of the session that is running, filled by `feed`.
static SINK: Mutex<Option<Arc<Mutex<VecDeque<i16>>>>> = Mutex::new(None);

/// PCM from the page (base64 of interleaved 16-bit stereo at 44.1 kHz), queued for the receiver.
pub fn feed(b64: &str) {
    let Some(queue) = SINK.lock().unwrap().clone() else { return };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else { return };
    queue.lock().unwrap().extend(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])));
}

enum Command {
    Volume(f32),
    Track { title: String, artist: String, album: String },
}

/// A stream to one receiver. Dropping it ends the stream.
pub struct Session {
    pub device: Device,
    commands: mpsc::Sender<Command>,
    stop: Arc<AtomicBool>,
    queue: Arc<Mutex<VecDeque<i16>>>,
}

impl Session {
    /// Sets the stream up (blocking: a few round trips; run it off the UI thread).
    pub fn connect(device: Device) -> Result<Session> {
        let stream = TcpStream::connect_timeout(&device.addr, Duration::from_secs(4))?;
        stream.set_read_timeout(Some(Duration::from_secs(6)))?;
        stream.set_nodelay(true)?;
        let (local, remote) = (stream.local_addr()?.ip(), device.addr.ip());
        let sid = fastrand::u32(..);
        let mut rtsp = Rtsp::new(stream, format!("rtsp://{local}/{sid}"))?;
        rtsp.ok("OPTIONS", "*", &[], None)?;
        // Receivers that can do MFi authentication (et 4, e.g. Sonos) want this greeting before
        // the stream; a key-shaped hello is enough, the reply isn't needed.
        let hello: Vec<u8> = std::iter::once(1).chain((0..32).map(|_| fastrand::u8(..))).collect();
        let _ = rtsp.request("POST", "/auth-setup", &[], Some(("application/octet-stream", &hello)));
        let sdp = format!(
            "v=0\r\no=iTunes {sid} 0 IN IP4 {local}\r\ns=iTunes\r\nc=IN IP4 {remote}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\na=rtpmap:96 AppleLossless\r\na=fmtp:96 {FRAMES} 0 16 40 10 14 2 255 0 0 {RATE}\r\n"
        );
        let url = rtsp.url.clone();
        rtsp.ok("ANNOUNCE", &url, &[], Some(("application/sdp", sdp.as_bytes())))?;
        let (control, timing) = (UdpSocket::bind("0.0.0.0:0")?, UdpSocket::bind("0.0.0.0:0")?);
        let transport = format!(
            "RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={};timing_port={}",
            control.local_addr()?.port(),
            timing.local_addr()?.port()
        );
        let headers = rtsp.ok("SETUP", &url, &[("Transport", transport)], None)?;
        let transport = header(&headers, "Transport").context("SETUP: no Transport")?;
        let port = |key: &str| transport.split(';').find_map(|p| p.trim().strip_prefix(key)?.strip_prefix('=')?.parse::<u16>().ok());
        let server = port("server_port").context("SETUP: no server_port")?;
        let (their_control, their_timing) = (port("control_port").unwrap_or(server + 1), port("timing_port").unwrap_or(server + 2));
        rtsp.session = header(&headers, "Session").map(|s| s.split(';').next().unwrap_or_default().trim().to_string());
        let (seq, rtp0, ssrc) = (fastrand::u16(..), fastrand::u32(..), fastrand::u32(..));
        rtsp.ok("RECORD", &url, &[("Range", "npt=0-".into()), ("RTP-Info", format!("seq={seq};rtptime={rtp0}"))], None)?;

        let clock = Clock::new();
        let stop = Arc::new(AtomicBool::new(false));
        let rtp_now = Arc::new(AtomicU32::new(rtp0));
        let queue = Arc::new(Mutex::new(VecDeque::new()));

        // Answer the receiver's clock questions. A first packet from us opens the firewall for them.
        let _ = timing.send_to(&timing_packet(0xd2, [0; 8], &clock), (remote, their_timing));
        timing.set_read_timeout(Some(Duration::from_millis(500)))?;
        let (stop_t, clock_t) = (stop.clone(), clock.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 128];
            while !stop_t.load(Ordering::Relaxed) {
                if let Ok((n, from)) = timing.recv_from(&mut buf)
                    && n >= 32
                    && buf[1] & 0x7f == 0x52
                {
                    let mut sent = [0u8; 8];
                    sent.copy_from_slice(&buf[24..32]);
                    let _ = timing.send_to(&timing_packet(0xd3, sent, &clock_t), from);
                }
            }
        });

        let audio = UdpSocket::bind("0.0.0.0:0")?;
        audio.connect((remote, server))?;
        control.connect((remote, their_control))?;
        control.set_nonblocking(true)?;
        let (stop_s, rtp_s) = (stop.clone(), rtp_now.clone());
        let q = queue.clone();
        std::thread::spawn(move || stream_audio(audio, control, q, Start { seq, rtp0, ssrc }, clock, rtp_s, stop_s));

        // RTSP after the start (volume, song titles, keep-alive) on its own thread, so a slow
        // receiver never holds up the UI.
        let (commands, rx) = mpsc::channel::<Command>();
        let stop_r = stop.clone();
        std::thread::spawn(move || {
            loop {
                let command = match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(c) => c,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if rtsp.ok("OPTIONS", "*", &[], None).is_err() {
                            break;
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = rtsp.request("TEARDOWN", &url, &[], None);
                        break;
                    }
                };
                // Only the newest of a burst of volume changes (a slider drag) is sent.
                let command = match command {
                    Command::Volume(mut v) => {
                        while let Ok(Command::Volume(next)) = rx.try_recv() {
                            v = next;
                        }
                        Command::Volume(v)
                    }
                    c => c,
                };
                let result = match command {
                    Command::Volume(v) => {
                        let db = if v <= 0.001 { -144.0 } else { -30.0 * (1.0 - v.clamp(0.0, 1.0)) };
                        rtsp.ok("SET_PARAMETER", &url, &[], Some(("text/parameters", format!("volume: {db:.6}\r\n").as_bytes())))
                    }
                    Command::Track { title, artist, album } => {
                        let rtp = format!("rtptime={}", rtp_now.load(Ordering::Relaxed));
                        rtsp.ok("SET_PARAMETER", &url, &[("RTP-Info", rtp)], Some(("application/x-dmap-tagged", &dmap(&title, &artist, &album))))
                    }
                };
                if let Err(err) = result {
                    eprintln!("airplay: {err:#}");
                    break;
                }
            }
            stop_r.store(true, Ordering::Relaxed);
        });
        Ok(Session { device, commands, stop, queue })
    }

    /// 0..1, the app's volume slider: the receiver's own volume (-30..0 dB, or muted).
    pub fn set_volume(&self, volume: f32) {
        let _ = self.commands.send(Command::Volume(volume));
    }

    /// The page's audio goes to this session from now on (call once it is the one in use).
    pub fn take_audio(&self) {
        *SINK.lock().unwrap() = Some(self.queue.clone());
    }

    /// What the receiver shows as playing.
    pub fn set_track(&self, title: &str, artist: &str, album: &str) {
        let _ = self.commands.send(Command::Track { title: title.into(), artist: artist.into(), album: album.into() });
    }

    /// False once the receiver went away (or took another source).
    pub fn alive(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The RTSP thread sees the channel close and says TEARDOWN; the others see `stop`.
        self.stop.store(true, Ordering::Relaxed);
        let mut sink = SINK.lock().unwrap();
        // Switching receivers: the new session has taken the audio already.
        if sink.as_ref().is_some_and(|q| Arc::ptr_eq(q, &self.queue)) {
            *sink = None;
        }
    }
}

struct Start {
    seq: u16,
    rtp0: u32,
    ssrc: u32,
}

/// Sends a packet every 352 frames of real time, the page's audio when enough is queued, else
/// silence; a sync packet each second; resends what the receiver asks for.
fn stream_audio(audio: UdpSocket, control: UdpSocket, queue: Arc<Mutex<VecDeque<i16>>>, s: Start, clock: Clock, rtp_now: Arc<AtomicU32>, stop: Arc<AtomicBool>) {
    let mut start = Instant::now();
    let mut sent: VecDeque<(u16, Vec<u8>)> = VecDeque::new();
    let mut primed = false;
    let mut buf = [0u8; 64];
    for k in 0u64.. {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let due = start + Duration::from_secs_f64((k * FRAMES as u64) as f64 / RATE as f64);
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(500) {
            start += now - due; // the PC slept: carry on from now instead of rushing to catch up
        }
        let rtp = s.rtp0.wrapping_add((k * FRAMES as u64) as u32);
        rtp_now.store(rtp, Ordering::Relaxed);
        if k % (RATE as u64 / FRAMES as u64) == 0 {
            let _ = control.send(&sync_packet(k == 0, rtp, &clock));
        }
        let seq = s.seq.wrapping_add(k as u16);
        let samples = take(&queue, &mut primed);
        let packet = rtp_packet(k == 0, seq, rtp, s.ssrc, &alac(&samples));
        let _ = audio.send(&packet);
        sent.push_back((seq, packet));
        if sent.len() > 1000 {
            sent.pop_front();
        }
        // Resend requests: [0x80, 0xd5, seq, first missing, count].
        while let Ok(n) = control.recv(&mut buf) {
            if n >= 8 && buf[1] & 0x7f == 0x55 {
                let (first, count) = (u16::from_be_bytes([buf[4], buf[5]]), u16::from_be_bytes([buf[6], buf[7]]));
                for missing in (0..count.min(200)).map(|i| first.wrapping_add(i)) {
                    if let Some((_, p)) = sent.iter().find(|(q, _)| *q == missing) {
                        let _ = control.send(&[&[0x80, 0xd6, 0x00, 0x01][..], p].concat());
                    }
                }
            }
        }
    }
}

/// The next packet's samples: from the queue once a cushion has built up, else silence (also
/// after running dry, until the cushion is back).
fn take(queue: &Mutex<VecDeque<i16>>, primed: &mut bool) -> Vec<i16> {
    let mut q = queue.lock().unwrap();
    let frames = q.len() / 2;
    // shortcut: drift between the page's audio clock and ours is fixed by dropping or waiting
    // (an audible skip every half hour or so at worst); resample if that ever shows.
    if frames > TOO_MUCH {
        q.drain(..(frames - CUSHION) * 2);
    }
    if q.len() / 2 >= CUSHION {
        *primed = true;
    }
    if *primed && q.len() >= FRAMES * 2 {
        return q.drain(..FRAMES * 2).collect();
    }
    *primed = false;
    vec![0; FRAMES * 2]
}

fn rtp_packet(first: bool, seq: u16, rtp: u32, ssrc: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![0x80, if first { 0xe0 } else { 0x60 }];
    p.extend(seq.to_be_bytes());
    p.extend(rtp.to_be_bytes());
    p.extend(ssrc.to_be_bytes());
    p.extend(payload);
    p
}

/// "Frame `rtp - LATENCY` is playing now": the receiver times everything from this.
fn sync_packet(first: bool, rtp: u32, clock: &Clock) -> Vec<u8> {
    let mut p = vec![if first { 0x90 } else { 0x80 }, 0xd4, 0x00, 0x07];
    p.extend(rtp.wrapping_sub(LATENCY).to_be_bytes());
    p.extend(clock.ntp());
    p.extend(rtp.to_be_bytes());
    p
}

/// Timing request (0xd2) or reply (0xd3): origin, receive and transmit time.
fn timing_packet(kind: u8, origin: [u8; 8], clock: &Clock) -> Vec<u8> {
    let now = clock.ntp();
    [&[0x80, kind, 0x00, 0x07, 0, 0, 0, 0][..], &origin, &now, &now].concat()
}

/// PCM in an ALAC frame that is stored uncompressed (the "escape" mode every decoder reads).
fn alac(samples: &[i16]) -> Vec<u8> {
    let mut w = Bits::default();
    w.put(1, 3); // channel pair element
    w.put(0, 4); // element tag
    w.put(0, 12); // unused
    w.put(1, 1); // frame count follows
    w.put(0, 2); // no shifted bytes
    w.put(1, 1); // samples stored verbatim
    w.put((samples.len() / 2) as u32, 32);
    for &s in samples {
        w.put(s as u16 as u32, 16);
    }
    w.put(7, 3); // end of frame
    w.finish()
}

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    fn put(&mut self, value: u32, bits: u32) {
        self.acc = (self.acc << bits) | (value as u64 & ((1 << bits) - 1));
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
        self.acc &= (1 << self.n) - 1;
    }

    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push((self.acc << (8 - self.n)) as u8);
        }
        self.out
    }
}

/// Title, artist and album as DMAP, how RAOP receivers take song info.
fn dmap(title: &str, artist: &str, album: &str) -> Vec<u8> {
    let item = |tag: &[u8], v: &str| [tag, &(v.len() as u32).to_be_bytes(), v.as_bytes()].concat();
    let body = [item(b"minm", title), item(b"asar", artist), item(b"asal", album)].concat();
    [&b"mlit"[..], &(body.len() as u32).to_be_bytes(), &body].concat()
}

/// NTP time that never jumps: the wall clock at the start plus a monotonic clock since.
#[derive(Clone)]
struct Clock {
    start: Instant,
    wall: Duration,
}

impl Clock {
    fn new() -> Self {
        Self { start: Instant::now(), wall: SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default() }
    }

    fn ntp(&self) -> [u8; 8] {
        let t = self.wall + self.start.elapsed();
        let secs = (t.as_secs() + 2_208_988_800) as u32;
        let frac = ((t.subsec_nanos() as u64) << 32) / 1_000_000_000;
        let mut out = [0u8; 8];
        out[..4].copy_from_slice(&secs.to_be_bytes());
        out[4..].copy_from_slice(&(frac as u32).to_be_bytes());
        out
    }
}

struct Rtsp {
    writer: TcpStream,
    reader: BufReader<TcpStream>,
    url: String,
    cseq: u32,
    session: Option<String>,
    /// Who we are to the receiver (iTunes-style ids).
    dacp: String,
}

impl Rtsp {
    fn new(stream: TcpStream, url: String) -> Result<Self> {
        Ok(Self { reader: BufReader::new(stream.try_clone()?), writer: stream, url, cseq: 0, session: None, dacp: format!("{:016X}", fastrand::u64(..)) })
    }

    /// One request; the response's status and headers.
    fn request(&mut self, method: &str, uri: &str, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<(u16, Vec<(String, String)>)> {
        self.cseq += 1;
        let mut req = format!(
            "{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: iTunes/12.12 (Windows; Microsoft Windows 10)\r\nClient-Instance: {}\r\nDACP-ID: {}\r\nActive-Remote: {}\r\n",
            self.cseq,
            self.dacp,
            self.dacp,
            fastrand::u32(..)
        );
        if let Some(s) = &self.session {
            req += &format!("Session: {s}\r\n");
        }
        for (k, v) in headers {
            req += &format!("{k}: {v}\r\n");
        }
        if let Some((ty, b)) = body {
            req += &format!("Content-Type: {ty}\r\nContent-Length: {}\r\n", b.len());
        }
        req += "\r\n";
        self.writer.write_all(req.as_bytes())?;
        if let Some((_, b)) = body {
            self.writer.write_all(b)?;
        }
        let mut line = String::new();
        self.reader.read_line(&mut line)?;
        let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).with_context(|| format!("{method}: bad response {line:?}"))?;
        let mut headers = Vec::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        if let Some(len) = header(&headers, "Content-Length").and_then(|l| l.parse::<usize>().ok()) {
            let mut skip = vec![0; len.min(1 << 20)];
            self.reader.read_exact(&mut skip)?;
        }
        Ok((status, headers))
    }

    /// A request that must succeed.
    fn ok(&mut self, method: &str, uri: &str, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<Vec<(String, String)>> {
        let (status, headers) = self.request(method, uri, headers, body)?;
        if status != 200 {
            bail!("{method}: receiver said {status}");
        }
        Ok(headers)
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::{CUSHION, FRAMES, alac, display_name, dmap, take};
    use std::{collections::VecDeque, sync::Mutex};

    #[test]
    fn packs_uncompressed_alac() {
        let mut pcm = vec![0i16; FRAMES * 2];
        pcm[0] = -1; // all ones: shows where the first sample starts
        let frame = alac(&pcm);
        // Same header bytes as libraop's encoder for 352 frames; the first sample begins at bit 55.
        assert_eq!(&frame[..6], &[0x20, 0x00, 0x12, 0x00, 0x00, 0x02]);
        assert_eq!(frame[6], 0xc0 | 1);
        assert_eq!(frame[7], 0xff);
        assert_eq!(frame.len(), (23 + 32 + FRAMES * 32 + 3).div_ceil(8));
        // The end tag (111) right after the last sample, then zero padding.
        assert_eq!(&frame[frame.len() - 2..], &[0x01, 0xc0]);
    }

    #[test]
    fn names_and_metadata() {
        assert_eq!(display_name("F0F6C18AE1E6@Küche._raop._tcp.local."), "Küche");
        assert_eq!(display_name("38420BED9638@Wohnzimmer\\.2._raop._tcp.local."), "Wohnzimmer.2");
        let d = dmap("T", "Ar", "Al");
        assert_eq!(&d[..8], b"mlit\0\0\0\x1d");
        assert_eq!(&d[8..17], b"minm\0\0\0\x01T");
    }

    #[test]
    fn waits_for_a_cushion_then_plays() {
        let q = Mutex::new(VecDeque::from(vec![7i16; FRAMES * 2]));
        let mut primed = false;
        assert!(take(&q, &mut primed).iter().all(|&s| s == 0), "too little queued: silence");
        q.lock().unwrap().extend(vec![7i16; CUSHION * 2]);
        assert!(take(&q, &mut primed).iter().all(|&s| s == 7));
        assert!(primed);
    }
}
