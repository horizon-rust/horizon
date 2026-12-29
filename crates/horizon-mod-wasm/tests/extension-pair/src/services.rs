//! Only the interfaces are repeated. The guest owns the meter, the game the grid.
use mod_api::{Flow, Registrar, ServerChatEvent, ServerHost, ServiceKey, Text};
use std::sync::atomic::{AtomicU32, Ordering};

#[mod_api::extension]
trait Grid: Send + Sync {
    fn charge(&self, host: &mut dyn ServerHost, amount: u32) -> u32;
}

const GRID: ServiceKey<dyn Grid> = ServiceKey::new("extension_native:grid");

#[mod_api::extension]
trait Meter: Send + Sync {
    fn sample(&self, host: &mut dyn ServerHost, watts: u32) -> u32;
}

const METER: ServiceKey<dyn Meter> = ServiceKey::new("extension_wasm:meter");

#[derive(Default)]
struct Peak(AtomicU32);

impl Meter for Peak {
    fn sample(&self, _: &mut dyn ServerHost, watts: u32) -> u32 {
        self.0.fetch_max(watts, Ordering::Relaxed).max(watts)
    }
}

pub(super) fn register(r: &mut dyn Registrar) {
    GRID.required(r);
    r.declare_service(&METER);
    r.provide_service(&METER, || Box::<Peak>::default());
}

pub(super) fn chat(host: &mut dyn ServerHost, event: &mut ServerChatEvent<'_>) -> Option<Flow> {
    let answer = match event.raw_text {
        "charge" => format!("charge={}", GRID.get(host)?.charge(host, 25)),
        "peak" => format!("peak={}", METER.get(host)?.sample(host, 10)),
        _ => return None,
    };
    *event.message = Text::literal(format!("extension_wasm: {answer}"));
    Some(Flow::Continue)
}
