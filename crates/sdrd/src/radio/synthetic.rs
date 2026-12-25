//! Synthetic IQ source: noise plus a few emitters at real-world frequencies so
//! the UI can be developed and tested without a dongle. Retuning works – the
//! emitters are placed at absolute frequencies and appear when in band.

use std::f64::consts::TAU;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{kind_of, sim_aircraft, sim_mesh, to_cu8, tuner_ranges, DeviceInfo, IqBlock, Model, RadioSettings, SourceCtx};
use crate::config::SourceKind;
use crate::aprs::ax25;
use crate::audio::{cw, rds};
use crate::sstv::{encode, modes};

const BLOCK_SECS: f64 = 0.05;

#[derive(Clone, Copy)]
enum Kind {
    /// Real APRS packets: AX.25 in HDLC, 1200 baud AFSK on NFM.
    Aprs { period: f64, channel: AprsChannel },
    /// SSTV images on NFM, cycling through a few modes with `gap` s between.
    Sstv { gap: f64 },
    /// Nexus-TH temperature/humidity sensor (OOK PPM) that rtl_433 decodes.
    Nexus { period: f64, id: u8, channel: u8, base_c: f64, humidity: u8 },
    /// A car's tyre pressure sensor (Ford/VDO protocol, FSK Manchester) that
    /// rtl_433 decodes, every `period` s.
    Tpms { period: f64, id: u32, psi: f64 },
    /// Unmodulated carrier drifting like a LEO satellite's Doppler.
    Doppler { span_hz: f64, period: f64 },
    /// CW beacon keying `BEACON_TEXT` every `period` s.
    Beacon { period: f64, wpm: f64 },
    /// FM repeater: an over of "speech", then its Morse ident on a 1 kHz
    /// tone, then the carrier drops; every `period` s.
    Repeater { period: f64 },
    /// Broadcast FM: music-like tones, stereo pilot and RDS (if it has any).
    Broadcast,
    /// A DAB multiplex (index into `DAB_MUXES`) naming its services.
    Dab { mux: usize },
    /// SRD telemetry (narrow 2-FSK, on 0.8 s of every 1 s), or its `n`th
    /// harmonic (n > 1) for trying the harmonics check: same keying, n times
    /// the deviation, as a real transmitter's harmonics would be.
    Srd { n: u8 },
    /// A steady line keyed with the SRD (one of its close-in spurs).
    SrdSpur,
    /// An unmodulated carrier that's always on.
    Steady,
    /// M17 digital voice (4800 Bd 4FSK) from GB7SIM every `period` s.
    M17 { period: f64 },
    /// An aircraft's ADS-B squitters on 1090 MHz (index into the flights).
    Aircraft { idx: usize },
    /// An FT8 station (index into `FT8_STATIONS`), every other 15 s slot.
    Ft8 { station: usize },
    /// LoRa mesh traffic on a preset (index into `mesh::PRESETS`).
    Mesh { preset: usize },
}

/// Simulated SRD: carrier, FSK deviation, bit rate.
pub(super) const SRD_HZ: f64 = 434_200_000.0;
const SRD_DEV: f64 = 3_000.0;
const SRD_BAUD: f64 = 2_400.0;
/// Harmonic levels in dBc (2nd, 3rd, 4th): marginal, failing and clean
/// against the Ofcom limits (−46 / −40 / −40 dBc at 10 mW ERP). The 3rd
/// passes FCC (−26.8 dBc) by 8 dB, clear of the 6 dB "Good" margin.
pub(super) const SRD_HARMONICS_DBC: [f64; 3] = [-43.0, -35.0, -60.0];
/// Close-in spurs every 50 kHz (offset Hz, dBc), as a clock leaking onto the
/// carrier would make: the inner four fail Ofcom's −46 dBc (−100 kHz only
/// just), the 150 kHz one is under the simulator's noise floor (about
/// −51 dBc); all pass FCC's −20 dBc. The inner four are kept well above that
/// floor so the comb shows every time.
pub(super) const SRD_SPURS: [(f64, f64); 5] =
    [(50_000.0, -40.0), (-50_000.0, -42.0), (100_000.0, -44.0), (-100_000.0, -46.0), (150_000.0, -60.0)];
/// Another transmitter's steady carrier near the SRD (not one of its spurs).
const SRD_NEIGHBOUR: (f64, f64) = (250_000.0, -35.0);
const SRD_AMP: f64 = 0.3;

/// Pseudo-random data bit `k` of the SRD's stream (same for every harmonic).
fn srd_bit(k: u64) -> bool {
    let mut x = k.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    (x >> 32) & 1 == 1
}

/// Broadcast FM stations: frequency, amplitude, RDS PI, name and radio text
/// (no name = no RDS).
const FM_STATIONS: &[(f64, f64, u16, &str, &str)] = &[
    (88_600_000.0, 0.2, 0xC201, "SIM TWO", "Simulated speech and music"),
    (96_100_000.0, 0.3, 0xC0DE, "SIM FM", "You're listening to the simulated receiver"),
    (101_300_000.0, 0.25, 0xC3A0, "SIMROCK", "Classic simulated rock"),
    (104_900_000.0, 0.15, 0, "", ""),
];

/// DAB multiplexes: centre frequency (Band III channel) and what the FIC names.
type Mux = (f64, u16, &'static str, &'static [(u16, &'static str)]);
const DAB_MUXES: &[Mux] = &[
    (
        222_064_000.0, // 11D
        0xC1A1,
        "SIM DAB",
        &[
            (0xC221, "Sim Radio One"),
            (0xC222, "Sim Jazz"),
            (0xC223, "Sim News 24"),
            (0xC224, "Sim Classics"),
            (0xC225, "Sim Sport"),
        ],
    ),
    (
        225_648_000.0, // 12B
        0xC1B2,
        "SIM LOCAL",
        &[(0xC231, "Sim Local FM"), (0xC232, "Sim Rock"), (0xC233, "Sim Gold")],
    ),
];

/// Tunes for 11D's services (MP2, one 128 kbit/s sub-channel each): notes
/// in Hz, each 12 audio frames (0.288 s) long. Every note fits a whole
/// number of cycles in that, so the 48-frame loop repeats seamlessly.
const DAB_TUNES: [&[f64]; 5] =
    [&[500.0, 375.0], &[437.5, 312.5, 375.0, 250.0], &[625.0, 500.0], &[250.0, 312.5, 375.0, 437.5], &[500.0, 625.0]];
/// Transmission frames in the loop (4 audio frames each).
const DAB_LOOP_FRAMES: usize = 12;

/// The samples each multiplex sends, made once and repeated on air: 11D
/// with audio (a 1.152 s loop), 12B station names only (one frame).
fn dab_frames() -> &'static [Vec<num_complex::Complex32>] {
    use crate::dab::encode::{frames, Audio, Spec};
    use crate::dab::msc::{AudioKind, Protection, SubChannel};
    static FRAMES: std::sync::OnceLock<Vec<Vec<num_complex::Complex32>>> = std::sync::OnceLock::new();
    FRAMES.get_or_init(|| {
        DAB_MUXES
            .iter()
            .enumerate()
            .map(|(i, &(_, eid, label, services))| {
                let audio: Vec<Audio> = if i == 0 {
                    services
                        .iter()
                        .zip(DAB_TUNES)
                        .enumerate()
                        .map(|(k, (&(sid, _), notes))| Audio {
                            sid,
                            // EEP 3-A at 128 kbit/s: 96 CUs each.
                            sub: SubChannel { id: k as u8 + 1, start: 96 * k as u16, size: 96, protection: Protection::EepA(3) },
                            kind: AudioKind::Mp2,
                            frames: crate::dab::mp2::tune(notes, 12, DAB_LOOP_FRAMES * 4, 0.6),
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let count = if audio.is_empty() { 1 } else { DAB_LOOP_FRAMES };
                frames(&Spec { eid, label, services, audio: &audio }, count, i as u64 + 1).concat()
            })
            .collect()
    })
}

/// FT8 channels with stations on them (dial frequencies: 40 m and 20 m).
const FT8_DIALS: [f64; 2] = [7_074_000.0, 14_074_000.0];

struct Ft8Station {
    audio_hz: f64,
    amp: f64,
    /// Sends in odd-numbered slots rather than even ones.
    odd: bool,
    /// The message's 79 tones, from `ft8d -encode "MESSAGE"`.
    tones: &'static [u8; 79],
}

const FT8_STATIONS: &[Ft8Station] = &[
    // CQ G4SIM IO91
    Ft8Station { audio_hz: 850.0, amp: 0.012, odd: false, tones: b"3140652000000001005517366707405435163140652227174022761601334366030162303140652" },
    // CQ DL1SIM JO62
    Ft8Station { audio_hz: 1240.0, amp: 0.006, odd: true, tones: b"3140652000000001045315506510577522053140652330317641221733770652062716333140652" },
    // CQ K1SIM FN42
    Ft8Station { audio_hz: 1510.0, amp: 0.003, odd: false, tones: b"3140652000000001005701107406021537663140652343707360725271442427540026233140652" },
    // CQ JA1SIM PM95
    Ft8Station { audio_hz: 620.0, amp: 0.004, odd: true, tones: b"3140652000000001107507574316451435623140652477655445177466152067754564673140652" },
    // CQ VK3SIM QF22
    Ft8Station { audio_hz: 2010.0, amp: 0.0025, odd: false, tones: b"3140652000000001141011150514353535073140652606266141177104537164403543233140652" },
    // K1SIM EA3SIM JN11
    Ft8Station { audio_hz: 1790.0, amp: 0.008, odd: true, tones: b"3140652032505527044607245010521422733140652741752622615332064700411374253140652" },
    // CQ PY2SIM GG66
    Ft8Station { audio_hz: 2350.0, amp: 0.0035, odd: false, tones: b"3140652000000001124021224606543536533140652255701260322337574246660333063140652" },
    // G4SIM SM5SIM -07
    Ft8Station { audio_hz: 980.0, amp: 0.005, odd: true, tones: b"3140652033076347657066022417462023653140652711122251110745444544453613713140652" },
];
const FT8_SYMBOL: f64 = 0.16;

const BEACON_TEXT: &str = "VVV DE GB3SIM IO91 QRV";
const REPEATER_IDENT: &str = "GB3SR";
/// Repeater cycle: talk until 6 s, ident from 6.5 s, carrier off after.
const REPEATER_TALK: f64 = 6.0;

/// One M17 transmission (LSF, stream frames, EOT) from GB7SIM to all, made
/// with dsd-neo's encoder (`-fZ -M M17:0:GB7SIM:ALL`): 4FSK symbols, four
/// per byte, low bits first, as indexes into `M17_LEVELS`.
const M17_SYMBOLS: &[u8] = include_bytes!("m17_sim.sym");
const M17_LEVELS: [f64; 4] = [-3.0, -1.0, 1.0, 3.0];
const M17_BAUD: f64 = 4_800.0;
/// Deviation per symbol unit: ±3 is ±2.4 kHz.
const M17_DEV: f64 = 800.0;

fn m17_symbol(k: usize) -> Option<f64> {
    let b = *M17_SYMBOLS.get(k / 4)?;
    Some(M17_LEVELS[((b >> (2 * (k % 4))) & 3) as usize])
}

struct Emitter {
    freq_hz: f64,
    amp: f64,
    kind: Kind,
    phase: f64,
    tone_phase: f64,
    /// AFSK: one entry per bit (true = 1200 Hz mark), and when it started.
    tones: Vec<bool>,
    tx_start: f64,
    seq: u32,
    /// Next transmission time and its on-intervals (absolute seconds).
    next: f64,
    pulses: Vec<(f64, f64)>,
    pulse_idx: usize,
    /// SSTV: (tone Hz, end time relative to `tx_start`) and the current tone.
    sstv: Vec<(f32, f64)>,
    sstv_idx: usize,
    /// CW: key-down intervals relative to `tx_start`; RDS: coded bits.
    keys: Vec<(f64, f64)>,
    rds: Vec<bool>,
    phase2: f64,
    /// The LoRa packet on air.
    lora: Option<crate::mesh::lora::Waveform>,
}

pub(super) struct SynthGen {
    emitters: Vec<Emitter>,
    t: f64,
    rng: u64,
}

impl SynthGen {
    pub fn new() -> Self {
        let e = |freq_hz: f64, amp: f64, kind: Kind| Emitter {
            freq_hz,
            amp,
            kind,
            phase: 0.0,
            tone_phase: 0.0,
            tones: Vec::new(),
            tx_start: 0.0,
            seq: 0,
            next: 0.0,
            pulses: Vec::new(),
            pulse_idx: 0,
            sstv: Vec::new(),
            sstv_idx: 0,
            keys: Vec::new(),
            rds: Vec::new(),
            phase2: 0.0,
            lora: None,
        };
        let nexus = |id, channel, base_c, humidity, first: f64| {
            let mut em = e(
                433_920_000.0,
                0.35,
                Kind::Nexus { period: 15.0, id, channel, base_c, humidity },
            );
            em.next = first;
            em
        };
        let tpms = |id, psi, first: f64| {
            let mut em = e(433_920_000.0, 0.35, Kind::Tpms { period: TPMS_PERIOD, id, psi });
            em.next = first;
            em
        };
        let srd = |n: u8| {
            let amp = if n == 1 { SRD_AMP } else { SRD_AMP * 10f64.powf(SRD_HARMONICS_DBC[n as usize - 2] / 20.0) };
            e(SRD_HZ * n as f64, amp, Kind::Srd { n })
        };
        let near = |(off, dbc): (f64, f64), kind: Kind| e(SRD_HZ + off, SRD_AMP * 10f64.powf(dbc / 20.0), kind);
        SynthGen {
            emitters: vec![
                srd(1),
                srd(2),
                srd(3),
                srd(4),
                near(SRD_SPURS[0], Kind::SrdSpur),
                near(SRD_SPURS[1], Kind::SrdSpur),
                near(SRD_SPURS[2], Kind::SrdSpur),
                near(SRD_SPURS[3], Kind::SrdSpur),
                near(SRD_SPURS[4], Kind::SrdSpur),
                near(SRD_NEIGHBOUR, Kind::Steady),
                e(144_800_000.0, 0.25, Kind::Aprs { period: 10.0, channel: AprsChannel::Terrestrial }),
                e(145_825_000.0, 0.12, Kind::Aprs { period: 30.0, channel: AprsChannel::Iss }),
                {
                    let mut em = e(145_800_000.0, 0.15, Kind::Sstv { gap: 20.0 });
                    em.next = 3.0;
                    em
                },
                nexus(0x5a, 1, 19.0, 55, 1.0),
                nexus(0x21, 2, 6.0, 82, 8.5),
            ]
            .into_iter()
            .chain(TPMS_SENSORS.iter().map(|&(id, psi, first)| tpms(id, psi, first)))
            .chain([
                e(437_550_000.0, 0.12, Kind::Doppler { span_hz: 10_000.0, period: 120.0 }),
                e(144_470_000.0, 0.08, Kind::Beacon { period: 20.0, wpm: 16.0 }),
                e(145_712_500.0, 0.2, Kind::Repeater { period: 30.0 }),
                {
                    // The UK digital voice calling channel.
                    let mut em = e(145_375_000.0, 0.15, Kind::M17 { period: 15.0 });
                    em.next = 2.0;
                    em
                },
            ])
            .chain(FM_STATIONS.iter().map(|&(hz, amp, pi, name, text)| {
                let mut em = e(hz, amp, Kind::Broadcast);
                if !name.is_empty() {
                    em.rds = rds::encode::differential(&rds::encode::groups(pi, 10, name, text));
                }
                em
            }))
            .chain(FT8_DIALS.iter().flat_map(|&dial| {
                FT8_STATIONS.iter().enumerate().map(move |(station, s)| {
                    let mut em = e(dial + s.audio_hz, s.amp, Kind::Ft8 { station });
                    em.tx_start = f64::NEG_INFINITY;
                    em
                })
            }))
            .chain((0..DAB_MUXES.len()).map(|mux| e(DAB_MUXES[mux].0, 0.1, Kind::Dab { mux })))
            .chain([(sim_mesh::MT_PRESET, 1.0), (sim_mesh::MC_PRESET, 1.0 + sim_mesh::MESHCORE_OFFSET)].map(|(preset, first)| {
                let mut em = e(sim_mesh::freq_hz(preset), 0.03, Kind::Mesh { preset });
                em.next = first;
                em
            }))
            .chain((0..sim_aircraft::FLIGHTS.len()).map(|idx| {
                let mut em = e(1_090_000_000.0, 0.3, Kind::Aircraft { idx });
                // Stagger the first squitters.
                em.next = 0.037 * idx as f64;
                em
            }))
            .collect(),
            t: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }

    #[inline]
    fn uniform(&mut self) -> f64 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let v = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (v >> 11) as f64 / (1u64 << 53) as f64
    }

    #[inline]
    fn gauss(&mut self) -> f64 {
        // Irwin–Hall approximation: cheap and good enough for a noise floor.
        (self.uniform() + self.uniform() + self.uniform() + self.uniform() - 2.0) * 1.732
    }

    /// Generate `n` complex samples as cu8 bytes.
    pub fn generate(&mut self, center_hz: u64, rate: u32, gain_db: Option<f32>, n: usize) -> Vec<u8> {
        let rate_f = rate as f64;
        let dt = 1.0 / rate_f;
        let half_bw = rate_f / 2.0;
        let scale = 0.6 + gain_db.unwrap_or(30.0) as f64 / 100.0;
        let noise = 0.015 * scale;
        let mut out = Vec::with_capacity(n * 2);

        let active: Vec<usize> = (0..self.emitters.len())
            .filter(|&i| {
                let em = &self.emitters[i];
                let off = (em.freq_hz - center_hz as f64).abs();
                match em.kind {
                    // 1.5 MHz wide: shown while its centre is in the capture.
                    // Nothing filters it, so any further out and it would
                    // fold over into the middle (a dongle's filter stops that).
                    Kind::Dab { .. } => off < half_bw,
                    _ => off < half_bw - 15_000.0,
                }
            })
            .collect();

        for _ in 0..n {
            let t = self.t;
            let mut i_acc = noise * self.gauss();
            let mut q_acc = noise * self.gauss();
            for &idx in &active {
                let em = &mut self.emitters[idx];
                let offset = em.freq_hz - center_hz as f64;
                // Share of this sample a pulse covers (pulsed emitters).
                let mut weight = 1.0;
                // Complex baseband to put on the carrier (DAB), else a plain carrier.
                let mut baseband = None;
                let (inst_hz, gate) = match em.kind {
                    Kind::Aprs { period, channel } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            if late < 0.5 {
                                em.tones = afsk_tones(&aprs_packet(channel, em.seq, wall_secs()));
                                em.tx_start = t;
                                em.seq = em.seq.wrapping_add(1);
                            }
                        }
                        let bit = ((t - em.tx_start) * 1200.0) as usize;
                        match em.tones.get(bit) {
                            Some(&mark) => {
                                let tone = if mark { 1200.0 } else { 2200.0 };
                                em.tone_phase = (em.tone_phase + TAU * tone * dt) % TAU;
                                (offset + 3000.0 * em.tone_phase.sin(), true)
                            }
                            None => (offset, false),
                        }
                    }
                    Kind::Sstv { gap } => {
                        if t >= em.next {
                            if t - em.next < 0.5 {
                                em.sstv = sstv_transmission(em.seq);
                                em.sstv_idx = 0;
                                em.tx_start = t;
                                em.seq = em.seq.wrapping_add(1);
                                em.next = t + em.sstv.last().map_or(0.0, |s| s.1) + gap;
                            } else {
                                // Came back into band after missing one: start shortly.
                                em.next = t + 5.0;
                            }
                        }
                        let rel = t - em.tx_start;
                        while em.sstv_idx < em.sstv.len() && em.sstv[em.sstv_idx].1 <= rel {
                            em.sstv_idx += 1;
                        }
                        match em.sstv.get(em.sstv_idx) {
                            Some(&(tone, _)) => {
                                em.tone_phase = (em.tone_phase + TAU * tone as f64 * dt) % TAU;
                                (offset + 3000.0 * em.tone_phase.sin(), true)
                            }
                            None => (offset, false),
                        }
                    }
                    Kind::Nexus { period, id, channel, base_c, humidity } => {
                        if t >= em.next {
                            // Keep each sensor on its own fixed schedule, so two
                            // sensors never collide after a retune; transmissions
                            // due while we were tuned elsewhere are skipped.
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            if late < 0.5 {
                                // Temperature drifts slowly so the charts show something;
                                // wall-clock based so it stays continuous across restarts.
                                let temp = base_c + 3.0 * (TAU * wall_secs() / 1800.0).sin();
                                em.pulses = nexus_pulses(t, id, channel, temp, humidity);
                                em.pulse_idx = 0;
                            }
                        }
                        while em.pulse_idx < em.pulses.len() && em.pulses[em.pulse_idx].1 < t {
                            em.pulse_idx += 1;
                        }
                        let on = em.pulses.get(em.pulse_idx).is_some_and(|p| p.0 <= t);
                        (offset, on)
                    }
                    Kind::Tpms { period, id, psi } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            if late < 0.5 {
                                // Pressure follows the tyre's temperature a little,
                                // wall-clock based like the Nexus sensors.
                                let w = wall_secs();
                                let temp = 11.0 + 4.0 * (TAU * w / 2400.0 + id as f64).sin();
                                let psi = psi + 0.5 * (TAU * w / 2400.0 + id as f64).sin();
                                em.tones = ford_tpms_bits(id, psi, temp);
                                em.tx_start = t;
                            }
                        }
                        let bit = ((t - em.tx_start) / TPMS_BIT) as usize;
                        match em.tones.get(bit) {
                            Some(&b) => (offset + if b { TPMS_DEV } else { -TPMS_DEV }, true),
                            None => (offset, false),
                        }
                    }
                    Kind::Doppler { span_hz, period } => {
                        (offset + span_hz * (TAU * t / period).cos(), true)
                    }
                    Kind::Beacon { period, wpm } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            if late < 0.5 {
                                em.keys = cw::keying(BEACON_TEXT, wpm).0;
                                em.pulse_idx = 0;
                                em.tx_start = t;
                            }
                        }
                        let rel = t - em.tx_start;
                        while em.pulse_idx < em.keys.len() && em.keys[em.pulse_idx].1 < rel {
                            em.pulse_idx += 1;
                        }
                        (offset, em.keys.get(em.pulse_idx).is_some_and(|k| k.0 <= rel))
                    }
                    Kind::Repeater { period } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            em.tx_start = t - late;
                            em.keys = cw::keying(REPEATER_IDENT, 18.0).0;
                            em.pulse_idx = 0;
                        }
                        let rel = t - em.tx_start;
                        let ident = rel - REPEATER_TALK - 0.5;
                        let ident_end = em.keys.last().map_or(0.0, |k| k.1) + 0.4;
                        let audio = if rel < REPEATER_TALK {
                            // Two gliding tones with a syllable-like envelope.
                            let f1 = 220.0 + 90.0 * (TAU * 0.6 * rel).sin();
                            let f2 = 2.7 * f1 + 300.0 * (TAU * 0.23 * rel).sin();
                            em.tone_phase = (em.tone_phase + TAU * f1 * dt) % TAU;
                            em.phase2 = (em.phase2 + TAU * f2 * dt) % TAU;
                            let env = (0.5 + 0.5 * (TAU * 3.1 * rel).sin()).powi(2);
                            env * (0.7 * em.tone_phase.sin() + 0.3 * em.phase2.sin())
                        } else if ident >= 0.0 && ident < ident_end {
                            while em.pulse_idx < em.keys.len() && em.keys[em.pulse_idx].1 < ident {
                                em.pulse_idx += 1;
                            }
                            em.tone_phase = (em.tone_phase + TAU * 1000.0 * dt) % TAU;
                            let on = em.keys.get(em.pulse_idx).is_some_and(|k| k.0 <= ident);
                            if on { 0.5 * em.tone_phase.sin() } else { 0.0 }
                        } else {
                            0.0
                        };
                        let on_air = ident < ident_end;
                        (offset + 5_000.0 * audio, on_air)
                    }
                    Kind::Broadcast => {
                        // Music: a slow chord progression; 19 kHz pilot; RDS on 57 kHz.
                        let root = [220.0, 174.6, 196.0, 261.6][((t / 2.0) as usize) % 4];
                        em.tone_phase = (em.tone_phase + TAU * root * dt) % TAU;
                        em.phase2 = (em.phase2 + TAU * root * 1.5 * dt) % TAU;
                        let music = 0.3 * em.tone_phase.sin() + 0.2 * em.phase2.sin();
                        let pilot = 0.09 * (TAU * 19_000.0 * t).sin();
                        let data = if em.rds.is_empty() {
                            0.0
                        } else {
                            0.05 * rds::encode::baseband(&em.rds, t, rds::BIT_RATE)
                                * (TAU * rds::SUBCARRIER_HZ * t).sin()
                        };
                        (offset + 75_000.0 * (music + pilot + data), true)
                    }
                    Kind::Srd { n } => {
                        // Gaussian-ish FSK: the ±1 data steers a smoothed deviation.
                        let target = if srd_bit((t * SRD_BAUD) as u64) { 1.0 } else { -1.0 };
                        let alpha = 1.0 - (-dt * SRD_BAUD * 3.0).exp();
                        em.phase2 += (target - em.phase2) * alpha;
                        (offset + n as f64 * SRD_DEV * em.phase2, t.rem_euclid(1.0) < 0.8)
                    }
                    Kind::SrdSpur => (offset, t.rem_euclid(1.0) < 0.8),
                    Kind::Steady => (offset, true),
                    Kind::M17 { period } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += period * ((late / period).floor() + 1.0);
                            em.tx_start = t - late;
                        }
                        // Raised-cosine glide between symbol centres: no
                        // intersymbol interference where the receiver samples.
                        let pos = (t - em.tx_start) * M17_BAUD;
                        let k = pos as usize;
                        match m17_symbol(k) {
                            Some(a) => {
                                let b = m17_symbol(k + 1).unwrap_or(a);
                                let w = 0.5 - 0.5 * (std::f64::consts::PI * pos.fract()).cos();
                                (offset + M17_DEV * (a + (b - a) * w), true)
                            }
                            None => (offset, false),
                        }
                    }
                    Kind::Aircraft { idx } => {
                        if t >= em.next {
                            let wall = wall_secs();
                            let (msg, km) = sim_aircraft::message(idx, em.seq, wall);
                            em.seq = em.seq.wrapping_add(1);
                            // Nearer is louder: about −6 dB per doubling of range.
                            em.amp = (0.45 * 15.0 / km.max(15.0)).max(0.1);
                            em.pulses = crate::adsb::encode::pulses(&msg)
                                .into_iter()
                                .map(|(a, b)| (t + a * 1e-6, t + b * 1e-6))
                                .collect();
                            em.pulse_idx = 0;
                            // Roughly 5 squitters a second, a little different per aircraft.
                            em.next = t + 0.2 + 0.011 * idx as f64;
                        }
                        while em.pulse_idx < em.pulses.len() && em.pulses[em.pulse_idx].1 <= t {
                            em.pulse_idx += 1;
                        }
                        weight = match em.pulses.get(em.pulse_idx) {
                            Some(&(a, b)) => ((b.min(t + dt) - a.max(t)) / dt).clamp(0.0, 1.0),
                            None => 0.0,
                        };
                        (offset, weight > 0.0)
                    }
                    Kind::Mesh { preset } => {
                        if t >= em.next {
                            let late = t - em.next;
                            em.next += sim_mesh::PERIOD * ((late / sim_mesh::PERIOD).floor() + 1.0);
                            if late < 0.5 {
                                let wall = wall_secs();
                                let (raw, amp) = if preset == sim_mesh::MT_PRESET {
                                    sim_mesh::meshtastic(em.seq, wall)
                                } else {
                                    sim_mesh::meshcore(em.seq, wall)
                                };
                                em.seq = em.seq.wrapping_add(1);
                                em.amp = amp;
                                em.lora = Some(crate::mesh::lora::Waveform::new(&crate::mesh::PRESETS[preset].params(), &raw));
                                em.tx_start = t;
                            }
                        }
                        // Chirps as complex baseband, from their exact phase.
                        match em.lora.as_ref().and_then(|w| w.phase_at(t - em.tx_start)) {
                            Some(c) => {
                                let ph = TAU * c.fract();
                                baseband = Some((ph.cos(), ph.sin()));
                                (offset, true)
                            }
                            None => {
                                em.lora = None;
                                (offset, false)
                            }
                        }
                    }
                    Kind::Ft8 { station } => {
                        let s = &FT8_STATIONS[station];
                        if t >= em.next {
                            // Slots go by the real clock; sending starts 0.5 s in.
                            let now = wall_secs() - 0.5;
                            let odd = if s.odd { 15.0 } else { 0.0 };
                            let into = (now - odd).rem_euclid(30.0);
                            if into < 0.5 {
                                em.tx_start = t;
                            }
                            em.next = t + 30.0 - into;
                        }
                        let k = (t - em.tx_start) / FT8_SYMBOL;
                        match s.tones.get(k as usize) {
                            Some(&tone) => (offset + 6.25 * (tone - b'0') as f64, true),
                            None => (offset, false),
                        }
                    }
                    Kind::Dab { mux } => {
                        // The multiplex's frame on a loop, read at our sample rate.
                        let frame = &dab_frames()[mux];
                        let z = frame[em.phase2 as usize % frame.len()];
                        // Exactly one sample a sample at 2.048 MS/s.
                        em.phase2 = (em.phase2 + crate::dab::RATE as f64 / rate_f) % frame.len() as f64;
                        baseband = Some((z.re as f64, z.im as f64));
                        (offset, true)
                    }
                };
                em.phase = (em.phase + TAU * inst_hz * dt) % TAU;
                if gate {
                    let a = em.amp * scale * weight;
                    let (c, s) = (em.phase.cos(), em.phase.sin());
                    match baseband {
                        Some((re, im)) => {
                            i_acc += a * (re * c - im * s);
                            q_acc += a * (re * s + im * c);
                        }
                        None => {
                            i_acc += a * c;
                            q_acc += a * s;
                        }
                    }
                }
            }
            out.push(to_cu8(i_acc as f32));
            out.push(to_cu8(q_acc as f32));
            self.t += dt;
        }
        out
    }
}

fn wall_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The next synthetic SSTV image: a test card in one of a few modes, as
/// (tone, cumulative end time) pairs.
fn sstv_transmission(seq: u32) -> Vec<(f32, f64)> {
    const CYCLE: [&str; 4] = ["Robot 36", "Martin M2", "Scottie S2", "PD 90"];
    let mode = modes::by_name(CYCLE[seq as usize % CYCLE.len()]).expect("known mode");
    let img = encode::test_pattern(mode.width as usize, mode.height as usize, seq);
    let mut end = 0.0;
    encode::tones(mode, &img)
        .into_iter()
        .map(|(f, d)| {
            end += d;
            (f, end)
        })
        .collect()
}

#[derive(Clone, Copy)]
enum AprsChannel {
    /// 144.800: a car driving a loop, a weather station and a status beacon.
    Terrestrial,
    /// 145.825: an ISS-like station whose position sweeps along an orbit.
    Iss,
}

/// `DDMM.mmN`
fn aprs_lat(lat: f64) -> String {
    let a = lat.abs();
    format!("{:02}{:05.2}{}", a.trunc(), a.fract() * 60.0, if lat >= 0.0 { 'N' } else { 'S' })
}

/// `DDDMM.mmW`
fn aprs_lon(lon: f64) -> String {
    let a = lon.abs();
    format!("{:03}{:05.2}{}", a.trunc(), a.fract() * 60.0, if lon >= 0.0 { 'E' } else { 'W' })
}

/// The next AX.25 frame (without FCS) for a synthetic APRS channel.
fn aprs_packet(channel: AprsChannel, seq: u32, wall: f64) -> Vec<u8> {
    match channel {
        AprsChannel::Terrestrial => match seq % 4 {
            0 | 2 => {
                // Loop of ~3 km radius around central London, 10 minutes per lap.
                let a = TAU * (wall / 600.0).fract();
                let lat = 51.505 + 0.027 * a.sin();
                let lon = -0.09 + 0.043 * a.cos();
                let course = (90.0 - a.to_degrees() + 360.0 - 180.0).rem_euclid(360.0).round().max(1.0);
                let info = format!(
                    "!{}/{}>{:03.0}/018/A=000098 sdrd test mobile",
                    aprs_lat(lat),
                    aprs_lon(lon),
                    course
                );
                ax25::encode("M0SDR-9", "APSDRD", &["WIDE1-1", "WIDE2-1"], info.as_bytes())
            }
            1 => {
                let temp_f = 50.0 + 6.0 * (TAU * wall / 3600.0).sin();
                let info = format!(
                    "!5131.20N/00009.80W_090/005g010t{temp_f:03.0}r000p000P000h65b10132sdrd test weather"
                );
                ax25::encode("G0SDR-13", "APSDRD", &["WIDE2-1"], info.as_bytes())
            }
            _ => ax25::encode("M0SDR-10", "APSDRD", &["WIDE2-2"], b">sdrd synthetic APRS beacon"),
        },
        AprsChannel::Iss => {
            let a = TAU * (wall / 5520.0).fract();
            let lat = 51.6 * a.sin();
            let lon = (a.to_degrees() * 4.0).rem_euclid(360.0) - 180.0;
            // Symbol \S: satellite.
            let info = format!("!{}\\{}SARISS test", aprs_lat(lat), aprs_lon(lon));
            ax25::encode("RS0ISS", "CQ", &["ARISS"], info.as_bytes())
        }
    }
}

/// HDLC-frame an AX.25 frame (adds FCS, flags and bit stuffing) and NRZI
/// encode it into per-bit tones: true = mark (1200 Hz), false = space.
fn afsk_tones(frame: &[u8]) -> Vec<bool> {
    let mut bits: Vec<u8> = Vec::with_capacity(400 + frame.len() * 10);
    let flag = |bits: &mut Vec<u8>| bits.extend((0..8).map(|i| (0x7e >> i) & 1));
    for _ in 0..40 {
        flag(&mut bits);
    }
    let fcs = ax25::fcs(frame);
    let mut ones = 0;
    for &byte in frame.iter().chain(&fcs.to_le_bytes()) {
        for i in 0..8 {
            let b = (byte >> i) & 1;
            bits.push(b);
            if b == 1 {
                ones += 1;
                if ones == 5 {
                    bits.push(0);
                    ones = 0;
                }
            } else {
                ones = 0;
            }
        }
    }
    for _ in 0..3 {
        flag(&mut bits);
    }
    // NRZI: a 0 bit changes the tone, a 1 keeps it.
    let mut mark = true;
    bits.into_iter()
        .map(|b| {
            if b == 0 {
                mark = !mark;
            }
            mark
        })
        .collect()
}

/// Simulated car's tyre sensors (id, pressure in psi, first transmission s):
/// FL, FR, RL (soft), RR and the spare. Start times keep clear of the Nexus
/// sensors' ~0.9 s transmissions (15 s apart, at 1 s and 8.5 s), which line
/// up again every minute with a 20 s period.
const TPMS_SENSORS: &[(u32, f64, f64)] = &[
    (0x5B1D_0A01, 32.5, 0.3),
    (0x5B1D_0A02, 33.0, 2.3),
    (0x5B1D_0A03, 27.0, 2.8),
    (0x5B1D_0A04, 32.0, 5.6),
    (0x5B1D_0A05, 40.0, 7.2),
];
const TPMS_PERIOD: f64 = 20.0;
/// Bit time (rtl_433's Ford decoder: 52 µs PCM) and FSK deviation.
const TPMS_BIT: f64 = 52e-6;
const TPMS_DEV: f64 = 12_000.0;

/// One Ford TPMS transmission as FSK bits (true = upper tone): preamble
/// 55 55 55 56, then 8 bytes Manchester coded (1 = "10", 0 = "01"):
/// id(32), pressure psi×4 (low 8 bits), temperature °C + 56, flags (0x04 at
/// rest, 0x20 = pressure bit 8), checksum (sum of the first seven bytes).
fn ford_tpms_bits(id: u32, psi: f64, temp_c: f64) -> Vec<bool> {
    let p = ((psi * 4.0).round() as i64).clamp(0, 511) as u16;
    let temp = ((temp_c.round() as i64 + 56).clamp(0, 127)) as u8;
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&id.to_be_bytes());
    b[4] = (p & 0xff) as u8;
    b[5] = temp;
    b[6] = 0x04 | if p & 0x100 != 0 { 0x20 } else { 0 };
    b[7] = b[..7].iter().fold(0u8, |a, &x| a.wrapping_add(x));
    let mut out = Vec::with_capacity(32 + 2 * 72);
    for byte in [0x55u8, 0x55, 0x55, 0x56] {
        out.extend((0..8).rev().map(|i| (byte >> i) & 1 == 1));
    }
    // Eight trailing bits of padding (zeros) so the decoder sees enough bits.
    for byte in b.iter().chain([0u8].iter()) {
        for i in (0..8).rev() {
            let one = (byte >> i) & 1 == 1;
            out.push(one);
            out.push(!one);
        }
    }
    out
}

/// On-intervals for one Nexus transmission: 12 rows of 36 bits, each bit a
/// 500 µs pulse followed by a 1000 µs (0) or 2000 µs (1) gap, rows separated
/// by a 4 ms sync gap. Layout: id(8) battery(1) test(1) channel(2) temp×10(12)
/// 1111 humidity(8).
fn nexus_pulses(start: f64, id: u8, channel: u8, temp_c: f64, humidity: u8) -> Vec<(f64, f64)> {
    let temp = ((temp_c * 10.0).round() as i32 as u32) & 0xfff;
    let word: u64 = (id as u64) << 28
        | 1 << 27 // battery ok
        | ((channel.clamp(1, 3) - 1) as u64) << 24
        | (temp as u64) << 12
        | 0xf << 8
        | humidity as u64;
    let mut out = Vec::with_capacity(12 * 37);
    let mut t = start;
    for _ in 0..12 {
        for i in (0..36).rev() {
            out.push((t, t + 500e-6));
            t += 500e-6 + if (word >> i) & 1 == 1 { 2000e-6 } else { 1000e-6 };
        }
        out.push((t, t + 500e-6));
        t += 500e-6 + 4000e-6;
    }
    out
}

/// Simulated receivers, so device selection and per-device frequency limits
/// can be tried without hardware.
pub(super) struct SimDevice {
    pub id: &'static str,
    pub name: &'static str,
    pub tuner: &'static str,
}

pub(super) const DEVICES: &[SimDevice] = &[
    SimDevice { id: "sim-r820t", name: "Simulated RTL-SDR Blog V3", tuner: "R820T/R860" },
    SimDevice { id: "sim-v4", name: "Simulated RTL-SDR Blog V4", tuner: "R828D" },
    SimDevice { id: "sim-nesdr5", name: "Simulated NESDR SMArt v5", tuner: "R820T/R860" },
    SimDevice { id: "sim-e4000", name: "Simulated E4000 dongle", tuner: "E4000" },
    SimDevice { id: "sim-fc2580", name: "Simulated FC2580 dongle", tuner: "FC2580" },
];

fn sim(id: &str) -> &'static SimDevice {
    DEVICES.iter().find(|d| d.id == id).unwrap_or(&DEVICES[0])
}

pub(super) fn devices(active: Option<&str>) -> Vec<DeviceInfo> {
    DEVICES
        .iter()
        .map(|d| DeviceInfo {
            id: d.id.into(),
            source: SourceKind::Synthetic.name(),
            name: d.name.into(),
            serial: None,
            tuner: Some(d.tuner.into()),
            ranges: tuner_ranges(d.tuner, d.name),
            active: active == Some(d.id),
            note: None,
            used_by: None,
        })
        .collect()
}

fn select(ctx: &SourceCtx, s: &mut RadioSettings, id: &str) -> Model {
    let d = sim(id);
    let model = Model::of(d.name);
    model.fit(s);
    ctx.set_model(model);
    let ranges = tuner_ranges(d.tuner, d.name);
    ctx.fit_to(s, &ranges);
    tracing::info!(device = d.name, "synthetic device selected");
    ctx.update_state(|st| {
        st.connected = true;
        st.device_id = Some(d.id.into());
        st.device = Some(d.name.into());
        st.tuner = Some(d.tuner.into());
        st.ranges = ranges;
        st.gains_db = vec![0.0, 9.0, 19.7, 29.7, 40.2, 49.6];
        st.settings = s.clone();
        st.error = None;
    });
    model
}

/// Runs until a device of another kind is selected; returns its id.
pub(super) fn run(ctx: &mut SourceCtx) -> String {
    let mut s = ctx.current();
    let first = ctx.device.clone();
    let mut model = select(ctx, &mut s, &first);
    tracing::info!("synthetic source running");

    let mut gen = SynthGen::new();
    let mut next = Instant::now();
    loop {
        let p = ctx.take();
        if let Some(n) = p.settings {
            s = n;
            model.fit(&mut s);
            ctx.update_state(|st| st.settings = s.clone());
        }
        if let Some(id) = p.device {
            if kind_of(&id) != Some(SourceKind::Synthetic) {
                return id;
            }
            model = select(ctx, &mut s, &id);
        }
        let n = (s.sample_rate as f64 * BLOCK_SECS) as usize;
        let data = gen.generate(s.center_hz, s.sample_rate, s.gain_db, n);
        ctx.publish(IqBlock {
            center_hz: s.center_hz,
            sample_rate: s.sample_rate,
            data,
        });
        next += Duration::from_secs_f64(BLOCK_SECS);
        let now = Instant::now();
        if next > now {
            sleep(next - now);
        } else {
            // Falling behind (slow CPU): don't try to catch up.
            next = now;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode as rtl_433's tpms_ford.c does: invert, find aa a9, Manchester
    /// (second bit of each pair), checksum.
    fn ford_decode(bits: &[bool]) -> Option<(u32, f64, i32)> {
        let inv: Vec<bool> = bits.iter().map(|b| !b).collect();
        let pat: Vec<bool> = [0xaau8, 0xa9].iter().flat_map(|&x| (0..8).rev().map(move |i| (x >> i) & 1 == 1)).collect();
        let pos = inv.windows(16).position(|w| w == pat.as_slice())?;
        let mut data = Vec::new();
        let mut i = pos + 16;
        while i + 1 < inv.len() && data.len() < 64 {
            if inv[i] == inv[i + 1] {
                break;
            }
            data.push(inv[i + 1]);
            i += 2;
        }
        if data.len() < 64 {
            return None;
        }
        let b: Vec<u8> = data.chunks(8).map(|c| c.iter().fold(0u8, |a, &x| a << 1 | x as u8)).collect();
        if b[..7].iter().fold(0u8, |a, &x| a.wrapping_add(x)) != b[7] || b[6] & 0x90 != 0 || b[6] & 0x4c != 0x04 {
            return None;
        }
        let psi = ((((b[6] & 0x20) as u16) << 3) | b[4] as u16) as f64 * 0.25;
        Some((u32::from_be_bytes([b[0], b[1], b[2], b[3]]), psi, (b[5] & 0x7f) as i32 - 56))
    }

    #[test]
    fn ford_tpms_round_trip() {
        assert_eq!(ford_decode(&ford_tpms_bits(0x5B1D_0A03, 27.0, 12.4)), Some((0x5B1D_0A03, 27.0, 12)));
        // Over 63.75 psi uses the ninth pressure bit.
        assert_eq!(ford_decode(&ford_tpms_bits(0x1234_5678, 80.25, -5.0)), Some((0x1234_5678, 80.25, -5)));
    }

    #[test]
    fn tpms_sensors_miss_the_nexus_sensors() {
        // Nexus transmissions: about 0.9 s from 1 s and 8.5 s, every 15 s.
        for &(_, _, first) in TPMS_SENSORS {
            for k in 0..3 {
                let t = (first + k as f64 * TPMS_PERIOD) % 15.0;
                assert!(!(0.9..2.0).contains(&t) && !(8.4..9.5).contains(&t), "{first} collides at {t}");
            }
        }
    }
}
