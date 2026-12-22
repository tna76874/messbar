//! JNI entry points for the Android app (`io.github.tna76874.messbar.Native`).
//!
//! The app runs the same station server as the desktop version on
//! 127.0.0.1 and shows it in a WebView. Android only grants USB and
//! Bluetooth access to the app itself, so the Kotlin side moves the bytes:
//! it calls `attach`/`deliver` and implements the static methods of
//! `io.github.tna76874.messbar.Bridge` (`open`, `write`, `close`, `scan`) that
//! Rust calls through [`JavaBridge`].

#![cfg(target_os = "android")]

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
use jni::sys::{jboolean, jint, jlong, JNI_FALSE};
use jni::{JNIEnv, JavaVM};
use messbar_core::{Error, Result};
use messbar_drivers::external::{ExternalDriver, HostBridge, Protocol};

const BRIDGE_CLASS: &str = "io/github/tna76874/messbar/Bridge";

static VM: OnceLock<JavaVM> = OnceLock::new();
static BRIDGE: OnceLock<GlobalRef> = OnceLock::new();
static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
static DRIVER: OnceLock<Arc<ExternalDriver>> = OnceLock::new();
static PORT: OnceLock<u16> = OnceLock::new();

mod logcat {
    use std::ffi::{c_char, CString};
    use std::io::{self, Write};

    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const c_char, text: *const c_char) -> i32;
    }

    pub struct Logcat;

    impl Write for Logcat {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let text = String::from_utf8_lossy(buf);
            let text = CString::new(text.trim_end().replace('\0', "")).unwrap_or_default();
            unsafe { __android_log_write(4, c"messbar".as_ptr(), text.as_ptr()) };
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

/// Calls into `Bridge` (Kotlin) from any thread.
struct JavaBridge;

impl JavaBridge {
    fn call<R>(f: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<R>) -> Result<R> {
        let vm = VM.get().ok_or(Error::Closed)?;
        let class = BRIDGE.get().ok_or(Error::Closed)?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|e| Error::Transport(e.to_string()))?;
        let class: &JClass = class.as_obj().into();
        let r = f(&mut env, class);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        r.map_err(|e| Error::Transport(e.to_string()))
    }
}

impl HostBridge for JavaBridge {
    fn open(&self, handle: u64) -> Result<()> {
        let ok = Self::call(|env, c| {
            env.call_static_method(c, "open", "(J)Z", &[JValue::Long(handle as jlong)])?
                .z()
        })?;
        if ok {
            Ok(())
        } else {
            Err(Error::Transport(
                "Gerät konnte nicht geöffnet werden".into(),
            ))
        }
    }

    fn write(&self, handle: u64, data: &[u8]) -> Result<()> {
        let ok = Self::call(|env, c| {
            let arr = env.byte_array_from_slice(data)?;
            let obj = JObject::from(arr);
            env.call_static_method(
                c,
                "write",
                "(J[B)Z",
                &[JValue::Long(handle as jlong), JValue::Object(&obj)],
            )?
            .z()
        })?;
        if ok {
            Ok(())
        } else {
            Err(Error::Transport("Schreiben fehlgeschlagen".into()))
        }
    }

    fn close(&self, handle: u64) {
        let _ = Self::call(|env, c| {
            env.call_static_method(c, "close", "(J)V", &[JValue::Long(handle as jlong)])?;
            Ok(())
        });
    }

    fn scan(&self, timeout: Duration) {
        let _ = Self::call(|env, c| {
            env.call_static_method(
                c,
                "scan",
                "(J)V",
                &[JValue::Long(timeout.as_millis() as jlong)],
            )?;
            Ok(())
        });
    }
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

/// Start the station on 127.0.0.1:`port` (0 = any). Returns the port, or -1.
/// `data_dir`: the app's folder for saved recordings.
/// Calling it again returns the port of the running station.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_start(
    mut env: JNIEnv,
    _class: JClass,
    port: jint,
    demo: jboolean,
    data_dir: JString,
) -> jint {
    if let Some(p) = PORT.get() {
        return *p as jint;
    }
    {
        use tracing_subscriber::prelude::*;
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(|| logcat::Logcat)
                    .with_ansi(false)
                    .without_time()
                    .with_filter(tracing_subscriber::EnvFilter::new("info")),
            )
            .with(messbar_server::TraceLayer)
            .try_init();
    }

    // Cache the VM and the bridge class here: FindClass from a native thread
    // would not see the app's classes.
    let Ok(vm) = env.get_java_vm() else { return -1 };
    let _ = VM.set(vm);
    let Ok(class) = env.find_class(BRIDGE_CLASS) else {
        return -1;
    };
    let Ok(global) = env.new_global_ref(class) else {
        return -1;
    };
    let _ = BRIDGE.set(global);

    let rt = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("messbar")
            .build()
            .expect("tokio runtime")
    });
    let driver =
        Arc::clone(DRIVER.get_or_init(|| Arc::new(ExternalDriver::new(Arc::new(JavaBridge)))));
    let mut registry = messbar_core::Registry::new().with(driver);
    if demo != JNI_FALSE {
        registry.register(Arc::new(messbar_core::sim::SimDriver));
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], port as u16));
    let data_dir = string(&mut env, &data_dir);
    let opts = messbar_server::Options {
        listen: addr,
        web_dir: None,
        data_dir: (!data_dir.is_empty()).then(|| data_dir.into()),
        remote_admin: false,
        code: Default::default(),
        mesh: Default::default(),
    };
    match rt.block_on(messbar_server::serve(registry, opts)) {
        Ok(running) => {
            let a = running.addr;
            let _ = PORT.set(a.port());
            tracing::info!("Station läuft auf {a}");
            a.port() as jint
        }
        Err(e) => {
            tracing::error!("Start fehlgeschlagen: {e}");
            -1
        }
    }
}

/// Line for the diagnostic recording (if it runs) and the system log: what
/// Android reports about devices, before a driver is involved.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_note(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) {
    let text = string(&mut env, &text);
    tracing::info!("{text}");
    messbar_drivers::trace::note(&text);
}

/// A device became available. `ble`: Bluetooth (else USB with ids). False if
/// it is unknown; known ones are listed even if they cannot be used yet.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_attach(
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    vendor_id: jint,
    product_id: jint,
    ble: jboolean,
    name: JString,
) -> jboolean {
    let Some(driver) = DRIVER.get() else {
        return JNI_FALSE;
    };
    let protocol = if ble != JNI_FALSE {
        Some(Protocol::GdxBle)
    } else {
        Protocol::recognise(vendor_id as u16, product_id as u16)
    };
    match protocol {
        Some(p) => {
            driver.attach(handle as u64, p, string(&mut env, &name));
            1
        }
        None => JNI_FALSE,
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_detach(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if let Some(d) = DRIVER.get() {
        d.detach(handle as u64);
    }
}

/// Bytes received from a device: one USB input report or BLE notification.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_deliver(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    data: JByteArray,
) {
    let Some(d) = DRIVER.get() else { return };
    if let Ok(bytes) = env.convert_byte_array(&data) {
        d.deliver(handle as u64, &bytes);
    }
}

/// Name to show for a USB device; `reported` may be empty.
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_usbName(
    mut env: JNIEnv,
    _class: JClass,
    vendor_id: jint,
    product_id: jint,
    reported: JString,
) -> jni::sys::jstring {
    let reported = string(&mut env, &reported);
    let name = messbar_proto::catalog::label(vendor_id as u16, product_id as u16, Some(&reported));
    env.new_string(name)
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

/// True for USB ids the app can drive (for the device filter at runtime).
#[no_mangle]
pub extern "system" fn Java_io_github_tna76874_messbar_Native_isSupportedUsb(
    _env: JNIEnv,
    _class: JClass,
    vendor_id: jint,
    product_id: jint,
) -> jboolean {
    Protocol::from_usb(vendor_id as u16, product_id as u16).is_some() as jboolean
}
