//! Copies warnings and errors of the log into the diagnostic recording
//! ([`messbar_drivers::trace`]), e.g. "Bluetooth not available" during a
//! device search, which the raw bytes alone do not show.

use std::fmt::Write as _;

use messbar_drivers::trace;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer};

/// Add to the log subscriber next to the normal output.
pub struct TraceLayer;

impl<S: Subscriber> Layer<S> for TraceLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        // More verbose than WARN (INFO, DEBUG, TRACE): not recorded.
        if !trace::is_active() || *meta.level() > Level::WARN {
            return;
        }
        let mut text = Fields(String::new());
        event.record(&mut text);
        trace::note(&format!(
            "Log {} {}: {}",
            meta.level(),
            meta.target(),
            text.0.trim()
        ));
    }
}

struct Fields(String);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.0.insert_str(0, value);
        } else {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0.insert_str(0, &format!("{value:?}"));
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }
}
