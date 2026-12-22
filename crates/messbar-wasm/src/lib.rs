//! Device sessions for the browser.
//!
//! The browser owns the connection (WebHID / Web Bluetooth); this module
//! owns the protocol. It is *sans-IO*: JavaScript feeds received bytes into
//! [`Session::receive`], writes whatever [`Session::take_output`] returns and
//! handles the JSON events. Events have the same shape as the station's
//! WebSocket messages, so the UI code is shared.
//!
//! ```js
//! const s = new Session("gdx-ble");
//! s.open();
//! for (let out; (out = s.take_output()); ) await write(out);
//! onData(bytes => { for (const e of JSON.parse(s.receive(bytes))) handle(e) });
//! ```

mod session;

pub use session::{Session, Transport};

#[cfg(target_arch = "wasm32")]
mod bindings {
    use wasm_bindgen::prelude::*;

    /// Read a saved project file. Returns `messbar_import::Project` as JSON.
    #[wasm_bindgen]
    pub fn read_project(data: &[u8]) -> Result<String, JsError> {
        let p = messbar_import::read(data).map_err(|e| JsError::new(&e.0))?;
        serde_json::to_string(&p).map_err(|e| JsError::new(&e.to_string()))
    }

    /// JavaScript wrapper around [`crate::Session`].
    #[wasm_bindgen(js_name = Session)]
    pub struct JsSession(crate::Session);

    #[wasm_bindgen(js_class = Session)]
    impl JsSession {
        /// `kind`: `"gdx-usb"`, `"gdx-ble"`, `"skip8-thermometer"`, `"skip8-analog"`.
        #[wasm_bindgen(constructor)]
        pub fn new(kind: &str) -> Result<JsSession, JsError> {
            crate::Session::new(kind)
                .map(JsSession)
                .map_err(|e| JsError::new(&e))
        }

        /// Begin the opening handshake. Emits `opened` when complete.
        pub fn open(&mut self) {
            self.0.open()
        }

        /// Start measuring. `channels`: JSON array of channel numbers (may be empty).
        pub fn start(&mut self, period_s: f64, channels: &str) -> Result<(), JsError> {
            let ch: Vec<u8> =
                serde_json::from_str(channels).map_err(|e| JsError::new(&e.to_string()))?;
            self.0
                .start((period_s > 0.0).then_some(period_s), ch)
                .map_err(|e| JsError::new(&e))
        }

        pub fn stop(&mut self) {
            self.0.stop()
        }

        /// Feed one USB input report / BLE notification. Returns a JSON array of events.
        pub fn receive(&mut self, data: &[u8]) -> String {
            serde_json::to_string(&self.0.receive(data)).unwrap_or_else(|_| "[]".into())
        }

        /// Call periodically (e.g. every 250 ms) with `performance.now()`;
        /// returns events (timeouts) as JSON.
        pub fn tick(&mut self, now_ms: f64) -> String {
            serde_json::to_string(&self.0.tick(now_ms)).unwrap_or_else(|_| "[]".into())
        }

        /// Next transport unit to write, or `undefined`.
        /// For USB this is a full output report *without* report id.
        pub fn take_output(&mut self) -> Option<Vec<u8>> {
            self.0.take_output()
        }

        /// Must be called with `performance.now()` before writing outputs,
        /// so timeouts can be measured.
        pub fn set_now(&mut self, now_ms: f64) {
            self.0.set_now(now_ms)
        }
    }
}
