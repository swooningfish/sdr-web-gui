//! External and built-in decoders. Each one turns IQ into `DecodedEvent`s,
//! which `events` stores, streams to the browser and publishes to MQTT.

use std::sync::Arc;

use serde_json::{Map, Value};

pub mod aprs;
pub mod burst;
pub mod ft8;
pub mod rtl433;
pub mod sstv;

#[derive(Debug, Clone)]
pub struct DecodedEvent {
    pub decoder: &'static str,
    /// Milliseconds since the Unix epoch, taken when we received it.
    pub ts_ms: i64,
    pub freq_hz: Option<u64>,
    pub data: Map<String, Value>,
    /// Receiver-side debug details (raw decoder output, tuning, IF, rates),
    /// stored with the event but not published or used for de-duplication.
    pub rx: Option<Map<String, Value>>,
    /// The radio burst the packet was decoded from, if it was captured.
    pub signal: Option<Arc<burst::RawSignal>>,
}

impl DecodedEvent {
    pub fn new(decoder: &'static str, freq_hz: Option<u64>, mut data: Map<String, Value>) -> Self {
        // rtl_433 reports sample-offset times ("@1.23s") for piped input; we
        // timestamp events ourselves instead.
        data.remove("time");
        DecodedEvent {
            decoder,
            ts_ms: crate::db::now_ms(),
            freq_hz,
            data,
            rx: None,
            signal: None,
        }
    }

    pub fn with_rx(mut self, rx: Map<String, Value>) -> Self {
        self.rx = Some(rx);
        self
    }
}
