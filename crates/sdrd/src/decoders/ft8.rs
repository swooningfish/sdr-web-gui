//! FT8 via `ft8d` (tools/ft8d, a small wrapper around ft8_lib). Stations send
//! in 15 s slots that start on the minute, all within one 3 kHz upper-sideband
//! channel per amateur band. For each band inside the tuned capture, the
//! decoder thread turns that channel into audio and cuts it into slots by the
//! system clock (so that has to be right to within a second or so); a second
//! thread hands finished slots to `ft8d` and turns its answers into events.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use num_complex::{Complex, Complex32};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::sync::{broadcast, mpsc, watch};

use super::DecodedEvent;
use crate::db;
use crate::dsp::ddc::{fits, lowpass, Ddc};
use crate::radio::{IqBlock, MAX_FREQ_HZ, MIN_FREQ_HZ};

pub const NAME: &str = "ft8";
const SETTINGS_KEY: &str = "decoder.ft8";
/// Audio passed: 0 to 3.2 kHz above the dial frequency.
const HALF_BW: f64 = 1_600.0;
/// Taps of the filter that gives the channel its sharp edges.
const CHANNEL_TAPS: usize = 129;
const SLOT_SECS: f64 = 15.0;
/// Least of a slot that must have been received for it to be worth decoding
/// (a message takes 12.6 s).
const MIN_SLOT_SECS: f64 = 12.0;
/// A hole in the capture at least this long is filled with silence.
const GAP_SECS: f64 = 1.0;
const MAX_BANDS: usize = 16;
/// Decodes needed in a slot to judge the clock from them.
const CLOCK_MIN_DECODES: usize = 3;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ft8Band {
    pub label: String,
    /// Dial (suppressed carrier) frequency, upper sideband.
    pub frequency_hz: u64,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ft8Config {
    pub enabled: bool,
    pub bands: Vec<Ft8Band>,
    /// The band FT8's own receiver stays on, if it has one.
    pub receiver_hz: u64,
}

impl Default for Ft8Config {
    fn default() -> Self {
        let bands = [
            ("160 m", 1_840_000),
            ("80 m", 3_573_000),
            ("60 m", 5_357_000),
            ("40 m", 7_074_000),
            ("30 m", 10_136_000),
            ("20 m", 14_074_000),
            ("17 m", 18_100_000),
            ("15 m", 21_074_000),
            ("12 m", 24_915_000),
            ("10 m", 28_074_000),
            ("6 m", 50_313_000),
            ("2 m", 144_174_000),
        ]
        .map(|(label, frequency_hz)| Ft8Band { label: label.into(), frequency_hz, enabled: true });
        Ft8Config { enabled: true, bands: bands.into(), receiver_hz: 14_074_000 }
    }
}

impl Ft8Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.bands.len() > MAX_BANDS {
            return Err(format!("at most {MAX_BANDS} FT8 bands"));
        }
        let ok = |hz: u64| (MIN_FREQ_HZ..=MAX_FREQ_HZ).contains(&hz);
        if !ok(self.receiver_hz) || self.bands.iter().any(|b| !ok(b.frequency_hz)) {
            return Err("frequency out of range".into());
        }
        for b in &self.bands {
            let n = b.label.chars().count();
            if n == 0 || n > 24 || b.label.chars().any(char::is_control) {
                return Err("band labels must be 1–24 characters".into());
            }
        }
        Ok(())
    }

    /// Label of the band FT8's own receiver is for.
    pub fn receiver_label(&self) -> String {
        self.bands
            .iter()
            .find(|b| b.frequency_hz == self.receiver_hz)
            .map_or_else(|| format!("{:.3} MHz", self.receiver_hz as f64 / 1e6), |b| b.label.clone())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct BandStatus {
    pub label: String,
    pub frequency_hz: u64,
    pub enabled: bool,
    pub in_band: bool,
    /// Messages decoded since the start, and in the latest slot.
    pub messages: u64,
    pub last_count: Option<u32>,
    /// When the latest decoded slot began (ms).
    pub last_slot: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Ft8Status {
    pub enabled: bool,
    pub bands: Vec<BandStatus>,
    /// Why `ft8d` isn't running, if it isn't.
    pub error: Option<String>,
    /// How far stations seem to be from our clock (s, positive = they're
    /// late); far from 0, it's our clock that's wrong.
    pub clock_offset: Option<f32>,
}

#[derive(Clone)]
pub struct Ft8Handle {
    cfg_tx: Arc<watch::Sender<Ft8Config>>,
    status_rx: watch::Receiver<Ft8Status>,
}

impl Ft8Handle {
    pub fn config(&self) -> Ft8Config {
        self.cfg_tx.borrow().clone()
    }

    pub fn status(&self) -> Ft8Status {
        self.status_rx.borrow().clone()
    }

    pub async fn set_config(&self, db: &sqlx::SqlitePool, cfg: Ft8Config) -> anyhow::Result<()> {
        db::set_setting(db, SETTINGS_KEY, &cfg).await?;
        self.cfg_tx.send_replace(cfg);
        Ok(())
    }
}

type Status = Arc<watch::Sender<Ft8Status>>;

pub async fn spawn(
    db: &sqlx::SqlitePool,
    path: String,
    iq_rx: broadcast::Receiver<Arc<IqBlock>>,
    events: mpsc::Sender<DecodedEvent>,
) -> anyhow::Result<Ft8Handle> {
    let cfg = match db::get_setting::<Ft8Config>(db, SETTINGS_KEY).await {
        Ok(Some(c)) if c.validate().is_ok() => c,
        Ok(_) => Ft8Config::default(),
        Err(e) => {
            tracing::warn!("ignoring stored FT8 config: {e}");
            Ft8Config::default()
        }
    };
    let (cfg_tx, cfg_rx) = watch::channel(cfg);
    let (status_tx, status_rx) = watch::channel(Ft8Status::default());
    let status = Arc::new(status_tx);
    // One slot per band can end at once.
    let (jobs_tx, jobs_rx) = std_mpsc::sync_channel(MAX_BANDS);
    let decoder = Decoder { path, status: status.clone(), events, proc: None, retry_at: Instant::now(), backoff: MIN_BACKOFF };
    std::thread::Builder::new().name("ft8-decode".into()).spawn(move || decoder.run(jobs_rx))?;
    std::thread::Builder::new()
        .name("ft8".into())
        .spawn(move || run(iq_rx, cfg_rx, status, jobs_tx))?;
    Ok(Ft8Handle { cfg_tx: Arc::new(cfg_tx), status_rx })
}

// ---- capture → audio slots

/// Decimation to an audio rate of 12–20 kHz at which an FT8 symbol (0.16 s)
/// is a whole, even number of samples, as `ft8d` needs.
fn decimation(rate: u32) -> Option<usize> {
    (1..=rate / 12_000)
        .rev()
        .find(|d| {
            let out = rate / d;
            rate % d == 0 && out <= 20_000 && out * 4 % 25 == 0 && out * 4 / 25 % 2 == 0
        })
        .map(|d| d as usize)
}

/// Upper-sideband receiver for one FT8 channel.
struct Usb {
    ddc: Ddc,
    taps: Vec<f32>,
    hist: Vec<Complex32>,
    /// Puts the dial frequency back at 0 Hz.
    phasor: Complex<f64>,
    step: Complex<f64>,
    iq: Vec<Complex32>,
}

impl Usb {
    fn new(in_rate: u32, decim: usize, center_hz: u64, dial_hz: u64) -> Self {
        let rate = in_rate as f64 / decim as f64;
        let offset = dial_hz as f64 + HALF_BW - center_hz as f64;
        let w = std::f64::consts::TAU * HALF_BW / rate;
        Usb {
            ddc: Ddc::new(in_rate, offset, decim),
            taps: lowpass(CHANNEL_TAPS, HALF_BW / rate),
            hist: vec![Complex32::default(); CHANNEL_TAPS - 1],
            phasor: Complex::new(1.0, 0.0),
            step: Complex::new(w.cos(), w.sin()),
            iq: Vec::new(),
        }
    }

    fn process(&mut self, data: &[u8], audio: &mut Vec<f32>) {
        self.iq.clear();
        self.ddc.process_cu8(data, &mut self.iq);
        self.hist.extend_from_slice(&self.iq);
        for win in self.hist.windows(CHANNEL_TAPS) {
            let mut acc = Complex32::default();
            for (s, t) in win.iter().zip(&self.taps) {
                acc += s * *t;
            }
            // The real part of a signal with only positive frequencies: no image.
            audio.push(acc.re * self.phasor.re as f32 - acc.im * self.phasor.im as f32);
            self.phasor *= self.step;
        }
        self.phasor /= self.phasor.norm();
        let drop = self.hist.len() - (CHANNEL_TAPS - 1);
        self.hist.drain(..drop);
    }
}

/// Collects audio into 15 s slots by the clock.
struct Slotter {
    rate: u32,
    slot: Option<i64>,
    buf: Vec<f32>,
    /// Samples received (rather than filled in).
    real: usize,
}

impl Slotter {
    fn new(rate: u32) -> Self {
        Slotter { rate, slot: None, buf: Vec::new(), real: 0 }
    }

    /// Add audio whose last sample was received at `end` (Unix seconds).
    /// Returns the previous slot once one is over: (its number, its audio).
    fn push(&mut self, end: f64, audio: &[f32]) -> Option<(i64, Vec<f32>)> {
        let rate = self.rate as f64;
        let start = end - audio.len() as f64 / rate;
        let slot = (start / SLOT_SECS).floor() as i64;
        let mut done = None;
        if self.slot != Some(slot) {
            let buf = std::mem::take(&mut self.buf);
            if self.real as f64 >= MIN_SLOT_SECS * rate {
                done = self.slot.map(|s| (s, buf));
            }
            self.slot = Some(slot);
            self.real = 0;
        }
        let pos = ((start - slot as f64 * SLOT_SECS) * rate).max(0.0) as usize;
        // Blocks don't arrive at an even pace, so only real holes count.
        if self.buf.is_empty() || pos > self.buf.len() + (GAP_SECS * rate) as usize {
            self.buf.resize(pos, 0.0);
        }
        self.buf.extend_from_slice(audio);
        self.real += audio.len();
        done
    }
}

struct Job {
    band: usize,
    label: String,
    dial_hz: u64,
    slot: i64,
    rate: u32,
    audio: Vec<f32>,
}

struct Band {
    cfg: Ft8Band,
    /// (centre, rate) it was built for.
    dsp: Option<((u64, u32), Usb, Slotter)>,
}

fn run(
    mut iq_rx: broadcast::Receiver<Arc<IqBlock>>,
    mut cfg_rx: watch::Receiver<Ft8Config>,
    status: Status,
    jobs: std_mpsc::SyncSender<Job>,
) {
    let setup = |cfg: &Ft8Config| -> Vec<Band> {
        status.send_modify(|s| {
            s.enabled = cfg.enabled;
            s.bands = cfg
                .bands
                .iter()
                .map(|b| BandStatus {
                    label: b.label.clone(),
                    frequency_hz: b.frequency_hz,
                    enabled: b.enabled,
                    ..Default::default()
                })
                .collect();
        });
        cfg.bands.iter().map(|b| Band { cfg: b.clone(), dsp: None }).collect()
    };
    let mut cfg = cfg_rx.borrow_and_update().clone();
    let mut bands = setup(&cfg);
    let mut audio = Vec::new();
    loop {
        let block = match iq_rx.blocking_recv() {
            Ok(b) => b,
            Err(broadcast::error::RecvError::Lagged(n)) => {
                tracing::debug!("FT8 lagged {n} blocks");
                continue;
            }
            Err(broadcast::error::RecvError::Closed) => break,
        };
        let now = db::now_ms() as f64 / 1000.0;
        if cfg_rx.has_changed().unwrap_or(false) {
            cfg = cfg_rx.borrow_and_update().clone();
            bands = setup(&cfg);
        }
        let decim = decimation(block.sample_rate);
        for (i, b) in bands.iter_mut().enumerate() {
            let hz = b.cfg.frequency_hz;
            let in_band = decim.is_some() && fits(block.center_hz, block.sample_rate, hz + HALF_BW as u64, 2.0 * HALF_BW);
            status.send_if_modified(|s| match s.bands.get_mut(i) {
                Some(st) if st.in_band != in_band => {
                    st.in_band = in_band;
                    true
                }
                _ => false,
            });
            let Some(decim) = decim.filter(|_| in_band && cfg.enabled && b.cfg.enabled) else {
                b.dsp = None;
                continue;
            };
            let key = (block.center_hz, block.sample_rate);
            let rate = block.sample_rate / decim as u32;
            if b.dsp.as_ref().map(|(k, ..)| *k) != Some(key) {
                b.dsp = Some((key, Usb::new(block.sample_rate, decim, block.center_hz, hz), Slotter::new(rate)));
            }
            let (_, usb, slots) = b.dsp.as_mut().unwrap();
            audio.clear();
            usb.process(&block.data, &mut audio);
            if let Some((slot, audio)) = slots.push(now, &audio) {
                let job = Job { band: i, label: b.cfg.label.clone(), dial_hz: hz, slot, rate, audio };
                if jobs.try_send(job).is_err() {
                    tracing::warn!("FT8 decoder is behind, skipping a slot");
                }
            }
        }
    }
}

// ---- audio slots → ft8d → events

const MIN_BACKOFF: Duration = Duration::from_secs(5);

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Decoder {
    path: String,
    status: Status,
    events: mpsc::Sender<DecodedEvent>,
    proc: Option<Proc>,
    retry_at: Instant,
    backoff: Duration,
}

/// One line from `ft8d`.
#[derive(Debug, PartialEq)]
struct Decode {
    snr: i32,
    /// Seconds from when a message should start.
    dt: f32,
    audio_hz: u32,
    to: String,
    from: String,
    extra: String,
    text: String,
}

fn parse_line(line: &str) -> Option<Decode> {
    let f: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
    let ["D", snr, dt, hz, to, from, extra, text] = f[..] else { return None };
    Some(Decode {
        snr: snr.parse().ok()?,
        dt: dt.parse().ok()?,
        audio_hz: hz.parse().ok()?,
        to: to.trim().into(),
        from: from.trim().into(),
        extra: extra.trim().into(),
        text: text.trim().into(),
    })
}

/// A callsign as sent, or as looked up from its hash (`<PJ4/K1ABC>`). None
/// for an unknown hash (`<...>`), and for what can't be a callsign: noise
/// very occasionally passes the checksum.
fn callsign(s: &str) -> Option<&str> {
    let c = s.strip_prefix('<').and_then(|s| s.strip_suffix('>')).unwrap_or(s);
    let ok = (3..=11).contains(&c.len())
        && c.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'/')
        && c.bytes().any(|b| b.is_ascii_digit())
        && c.bytes().any(|b| b.is_ascii_uppercase());
    ok.then_some(c)
}

/// Centre of a four-character locator, e.g. "IO91", "R IO91" (roger).
fn locator(extra: &str) -> Option<(&str, f64, f64)> {
    let g = extra.strip_prefix("R ").unwrap_or(extra);
    let &[a, b, c, d] = g.as_bytes() else { return None };
    let field = |x: u8| (b'A'..=b'R').contains(&x).then(|| (x - b'A') as f64);
    let digit = |x: u8| x.is_ascii_digit().then(|| (x - b'0') as f64);
    // "RR73" is a sign-off, though it would be a square in the Arctic Ocean.
    if g == "RR73" {
        return None;
    }
    let lon = -180.0 + field(a)? * 20.0 + digit(c)? * 2.0 + 1.0;
    let lat = -90.0 + field(b)? * 10.0 + digit(d)? + 0.5;
    Some((g, lat, lon))
}

fn event_data(d: &Decode, band: &str) -> Option<Map<String, Value>> {
    let from = callsign(&d.from)?;
    let mut v = json!({
        "model": "FT8",
        "id": from,
        "message": d.text,
        "to": d.to,
        "band": band,
        "snr": d.snr,
        "dt": (d.dt as f64 * 10.0).round() / 10.0,
        "audio_hz": d.audio_hz,
    });
    if let Some((grid, lat, lon)) = locator(&d.extra) {
        v["grid"] = grid.into();
        v["lat"] = lat.into();
        v["lon"] = lon.into();
    }
    match v {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

impl Decoder {
    fn run(mut self, jobs: std_mpsc::Receiver<Job>) {
        while let Ok(job) = jobs.recv() {
            if self.proc.is_none() {
                if Instant::now() < self.retry_at {
                    continue;
                }
                match self.start() {
                    Ok(p) => self.proc = Some(p),
                    Err(e) => {
                        self.failed(e);
                        continue;
                    }
                }
            }
            match self.decode(&job) {
                Ok(list) => {
                    self.backoff = MIN_BACKOFF;
                    self.report(&job, list);
                }
                Err(e) => {
                    self.proc = None;
                    self.failed(e);
                }
            }
        }
    }

    fn start(&self) -> Result<Proc, String> {
        tracing::info!("starting {}", self.path);
        let mut child = Command::new(&self.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("can't start {}: {e}", self.path))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Ok(Proc { child, stdin, stdout })
    }

    fn failed(&mut self, msg: String) {
        tracing::warn!("FT8: {msg}; retrying in {} s", self.backoff.as_secs());
        self.status.send_modify(|s| s.error = Some(msg));
        self.retry_at = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(Duration::from_secs(120));
    }

    fn decode(&mut self, job: &Job) -> Result<Vec<Decode>, String> {
        let p = self.proc.as_mut().ok_or("not running")?;
        // To half of full scale, so weak bands don't drown in rounding.
        let peak = job.audio.iter().fold(1e-9f32, |a, x| a.max(x.abs()));
        let scale = 16_384.0 / peak;
        let mut out = Vec::with_capacity(8 + job.audio.len() * 2);
        out.extend_from_slice(&job.rate.to_le_bytes());
        out.extend_from_slice(&(job.audio.len() as u32).to_le_bytes());
        for x in &job.audio {
            out.extend_from_slice(&((x * scale) as i16).to_le_bytes());
        }
        p.stdin.write_all(&out).and_then(|()| p.stdin.flush()).map_err(|e| format!("writing to ft8d: {e}"))?;
        let mut list = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            match p.stdout.read_line(&mut line) {
                Ok(0) => return Err("ft8d exited".into()),
                Ok(_) if line.trim_end() == "E" => return Ok(list),
                Ok(_) => list.extend(parse_line(&line)),
                Err(e) => return Err(format!("reading from ft8d: {e}")),
            }
        }
    }

    fn report(&self, job: &Job, list: Vec<Decode>) {
        let slot_ms = job.slot * (SLOT_SECS * 1000.0) as i64;
        let mut dts: Vec<f32> = list.iter().map(|d| d.dt).collect();
        dts.sort_by(f32::total_cmp);
        self.status.send_modify(|s| {
            s.error = None;
            if dts.len() >= CLOCK_MIN_DECODES {
                s.clock_offset = Some(dts[dts.len() / 2]);
            }
            if let Some(b) = s.bands.get_mut(job.band).filter(|b| b.frequency_hz == job.dial_hz) {
                b.messages += list.len() as u64;
                b.last_count = Some(list.len() as u32);
                b.last_slot = Some(slot_ms);
            }
        });
        tracing::debug!(band = %job.label, messages = list.len(), "FT8 slot decoded");
        for d in &list {
            let Some(data) = event_data(d, &job.label) else { continue };
            let mut ev = DecodedEvent::new(NAME, Some(job.dial_hz + d.audio_hz as u64), data);
            ev.ts_ms = slot_ms;
            if self.events.blocking_send(ev).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::{to_cu8, SAMPLE_RATES};

    #[test]
    fn every_sample_rate_gives_whole_symbols() {
        for &r in SAMPLE_RATES {
            let d = decimation(r).unwrap_or_else(|| panic!("no decimation for {r}"));
            let out = r / d as u32;
            assert_eq!(out * d as u32, r);
            assert!((12_000..=20_000).contains(&out), "{r} -> {out}");
            assert_eq!(out * 4 % 25, 0, "{r} -> {out}");
        }
    }

    #[test]
    fn passes_the_upper_sideband_only() {
        let (rate, center, dial) = (1_024_000u32, 14_324_000u64, 14_074_000u64);
        let decim = decimation(rate).unwrap();
        // Level of a carrier `audio` Hz above the dial, and the pitch it's heard at.
        let level = |audio: f64| {
            let off = dial as f64 + audio - center as f64;
            let iq: Vec<u8> = (0..rate as usize / 4)
                .flat_map(|i| {
                    let p = std::f64::consts::TAU * (off * i as f64 / rate as f64).fract();
                    [to_cu8((0.5 * p.cos()) as f32), to_cu8((0.5 * p.sin()) as f32)]
                })
                .collect();
            let mut out = Vec::new();
            let mut usb = Usb::new(rate, decim, center, dial);
            for chunk in iq.chunks(2 * 5_000) {
                usb.process(chunk, &mut out);
            }
            let out = &out[500..];
            let ups = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            let secs = out.len() as f64 / (rate as f64 / decim as f64);
            let p = out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32;
            (10.0 * p.log10(), ups as f64 / secs)
        };
        let (wanted, pitch) = level(1_000.0);
        assert!((pitch - 1_000.0).abs() < 10.0, "heard at {pitch} Hz");
        assert!((level(2_800.0).0 - wanted).abs() < 1.0);
        for other in [-1_000.0, -500.0, 4_000.0] {
            assert!(level(other).0 < wanted - 40.0, "{other} Hz only {} below {wanted}", level(other).0);
        }
    }

    #[test]
    fn slots_follow_the_clock() {
        let rate = 12_000;
        let block = vec![0.5f32; 600]; // 50 ms
        let mut s = Slotter::new(rate);
        let mut done = Vec::new();
        // From 7 s into slot 100 to just into slot 103.
        let from = 100.0 * SLOT_SECS + 7.0;
        for i in 1..=(38 * 20 + 2) {
            done.extend(s.push(from + i as f64 * 0.05, &block));
        }
        // Slot 100 was mostly missed.
        assert_eq!(done.iter().map(|d| d.0).collect::<Vec<_>>(), [101, 102]);
        for (_, a) in &done {
            assert!(a.len().abs_diff(15 * rate as usize) <= 1200, "{}", a.len());
        }
    }

    #[test]
    fn holes_are_filled_so_the_rest_stays_in_time() {
        let rate = 12_000;
        let mut s = Slotter::new(rate);
        let mut done = Vec::new();
        for i in 1..=(16 * 20) {
            let t = i as f64 * 0.05;
            if (5.0..7.0).contains(&t) {
                continue;
            }
            // Late by up to 0.4 s now and then: not a hole.
            let late = if i % 40 == 0 { 0.4 } else { 0.0 };
            done.extend(s.push(1500.0 + t + late, &vec![1.0; 600]));
        }
        assert_eq!(done.len(), 1);
        let a = &done[0].1;
        assert!(a.len().abs_diff(15 * rate as usize) <= 6_000, "{}", a.len());
        assert_eq!(a[6 * rate as usize], 0.0);
        assert_eq!(a[8 * rate as usize], 1.0);
    }

    #[test]
    fn reads_ft8d_lines() {
        let d = parse_line("D\t-12\t0.2\t1500\tCQ DX\tK1ABC\tFN42\tCQ DX K1ABC FN42\n").unwrap();
        let v = event_data(&d, "20 m").unwrap();
        assert_eq!((v["id"].as_str(), v["snr"].as_i64(), v["band"].as_str()), (Some("K1ABC"), Some(-12), Some("20 m")));
        assert_eq!((v["lat"].as_f64(), v["lon"].as_f64()), (Some(42.5), Some(-71.0)));
        assert_eq!(v["dt"].as_f64(), Some(0.2));
        // A report instead of a locator; free text (no sender); an unknown hash.
        let v = event_data(&parse_line("D\t3\t0.1\t700\tG4SIM\t<PJ4/K1ABC>\tR-09\tG4SIM <PJ4/K1ABC> R-09").unwrap(), "20 m").unwrap();
        assert_eq!(v["id"].as_str(), Some("PJ4/K1ABC"));
        assert!(!v.contains_key("lat"));
        assert!(event_data(&parse_line("D\t3\t0.1\t700\t\t\t\tTNX BOB 73 GL").unwrap(), "20 m").is_none());
        assert!(event_data(&parse_line("D\t3\t0.1\t700\tG4SIM\t<...>\t73\tG4SIM <...> 73").unwrap(), "20 m").is_none());
        assert_eq!(parse_line("E"), None);
        assert_eq!(parse_line("D\tx\t0.1\t700\ta\tb\tc\td"), None);
    }

    #[test]
    fn locators() {
        assert_eq!(locator("IO91"), Some(("IO91", 51.5, -1.0)));
        assert_eq!(locator("R QF22"), Some(("QF22", -37.5, 145.0)));
        for bad in ["RR73", "73", "-12", "ZZ99", "", "I\u{d6}9"] {
            assert_eq!(locator(bad), None, "{bad}");
        }
    }

    #[test]
    fn default_config_is_valid() {
        let mut c = Ft8Config::default();
        assert!(c.validate().is_ok());
        assert_eq!(c.receiver_label(), "20 m");
        c.receiver_hz = 1;
        assert!(c.validate().is_err());
    }
}
