//! MangaYomi extension runtime: runs a single `*.dart` extension in a
//! dedicated worker thread carrying the d4rt_rs interpreter and the
//! MangaYomi bridge (see `bridge.rs` / `html.rs`).
//!
//! Mirrors MangaYomi's `DartExtensionService`: register the bridge, execute
//! `main(MSource)` to obtain the provider instance, then dispatch every
//! method call through instance `invoke`. The interpreter is `!Send`, so
//! all of it happens on the worker thread; the outside sees synchronous
//! calls that block until the result (or the timeout) is ready.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use d4rt_rs::value::Value;
use d4rt_rs::Context;
use serde_json::{json, Value as JsonValue};

use crate::resource_usage::ResourceRegistry;
use crate::source::mangayomi::bridge::{
    filter_list_value, map_set, nmap, register_bridge, value_to_json, wrap, BridgeClasses,
    BridgeState, StateRef, MSOURCE_KEYS,
};
use crate::source::mangayomi::html::MangaYomiDom;
use crate::source::mangayomi::worker::{WorkerRequest, WorkerRuntime, DART_WORKER_CONFIG};
use crate::source::source_settings::SourceSettings;

/// How long a single extension method call may run before it is aborted.
pub const DEFAULT_INVOKE_TIMEOUT: Duration = Duration::from_secs(60);

pub struct MangayomiRuntime {
    worker: WorkerRuntime,
}

impl MangayomiRuntime {
    pub fn new(
        source_id: String,
        code: String,
        metadata: JsonValue,
        prefs: Arc<Mutex<SourceSettings>>,
        timeout: Duration,
        usage: ResourceRegistry,
    ) -> Result<Self> {
        Ok(Self {
            worker: WorkerRuntime::new(
                source_id,
                code,
                metadata,
                prefs,
                timeout,
                usage,
                worker_loop,
                DART_WORKER_CONFIG,
            ),
        })
    }

    /// Stops the worker thread, if any. The runtime is fully reusable: the
    /// next `invoke` spawns a fresh worker.
    pub fn stop_worker(&self) {
        self.worker.stop_worker();
    }

    /// Calls a method of the provider instance (`getPopular`, `getDetail`,
    /// `getPageList`, `getFilterList`, `search`, `headers`, `supportsLatest`,
    /// ...) and returns the JSON value produced by the interpreter.
    pub fn invoke(&self, method: &str, args: Vec<JsonValue>) -> Result<JsonValue> {
        self.worker.invoke(method, args)
    }
}

fn worker_loop(
    rx: Receiver<WorkerRequest>,
    source_id: &str,
    code: &str,
    metadata: &JsonValue,
    prefs: Arc<Mutex<SourceSettings>>,
    _timeout: Duration,
    usage: ResourceRegistry,
) -> Result<()> {
    let mut ctx = Context::new();

    let client = crate::tls::blocking_client_builder()
        .timeout(Duration::from_secs(60))
        .build()
        .context("failed to build HTTP client for MangaYomi worker")?;
    let state: StateRef = Rc::new(RefCell::new(BridgeState {
        client,
        dom: MangaYomiDom::default(),
        prefs,
    }));
    let classes = register_bridge(&mut ctx, state);

    let msource = build_msource(&classes, metadata);
    // Same preprocessing as MangaYomi's `DartExtensionService`.
    let code = code.replace("Client(source)", "Client()");
    let result = ctx
        .execute(&code, "main", vec![msource], HashMap::new())
        .map_err(|e| anyhow!("MangaYomi extension main() failed: {e}"))?;
    if matches!(result, Value::Future(_)) {
        ctx.pump_to_completion(result)
            .map_err(|e| anyhow!("MangaYomi extension main() failed to complete: {e}"))?;
    }
    log::debug!("MangaYomi extension worker started");
    if usage.is_active() {
        usage.record_wasm_memory(source_id, context_memory_estimate(&ctx));
    }

    while let Ok(request) = rx.recv() {
        let result = invoke_method(&mut ctx, &request.method, &request.args);
        if result.is_ok() && usage.is_active() {
            usage.record_wasm_memory(source_id, context_memory_estimate(&ctx));
        }
        if request.reply.send(result).is_err() {
            // The caller gave up (timeout); stop the worker so a stuck
            // script does not linger.
            break;
        }
    }
    Ok(())
}

/// Rough resident-memory estimate of the d4rt_rs interpreter, in bytes.
/// d4rt_rs exposes no memory stats, so the heap-owned tables of the global
/// environment (bindings, bridged classes/enums, extensions) are summed
/// instead of the fixed `size_of` footprint of the structs themselves.
fn context_memory_estimate(ctx: &Context) -> u64 {
    let mut total: u64 = 0;
    let env_ref = ctx.env();
    let env = env_ref.borrow();
    total += (std::mem::size_of::<Value>() * env.values.len()) as u64;
    for key in env.values.keys() {
        total += key.len() as u64;
    }
    for key in env.bridged_classes.keys() {
        total += key.len() as u64;
    }
    for key in env.bridged_enums.keys() {
        total += key.len() as u64;
    }
    total += (std::mem::size_of::<usize>() * env.unnamed_extensions.len()) as u64;
    total
}

/// Builds the `MSource` bridged instance passed to `main()` from the
/// `index.json` entry of the extension.
fn build_msource(classes: &BridgeClasses, metadata: &JsonValue) -> Value {
    let n = nmap();
    for key in MSOURCE_KEYS {
        match metadata.get(key) {
            Some(JsonValue::String(s)) => map_set(&n, key, Value::str(s)),
            Some(JsonValue::Bool(b)) => map_set(&n, key, Value::Bool(*b)),
            Some(JsonValue::Number(num)) => {
                if let Some(i) = num.as_i64() {
                    map_set(&n, key, Value::Int(i));
                }
            }
            _ => {}
        }
    }
    wrap(&classes.msource, n)
}

fn invoke_method(ctx: &mut Context, method: &str, args_json: &str) -> Result<String> {
    let args: Vec<JsonValue> = serde_json::from_str(args_json).unwrap_or_default();
    let mut positional: Vec<Value> = args.iter().map(json_to_value).collect();
    // MangaYomi's `search(String query, int page, FilterList filterList)` takes
    // a `FilterList` instance; the source passes the filters as a plain array.
    if method == "search" && positional.len() == 3 {
        let filters = positional.pop().unwrap_or(Value::Null);
        positional.push(filter_list_value(filters));
    }
    let dbg_err = |e: &d4rt_rs::InterpError| {
        let detail = match e {
            d4rt_rs::InterpError::Throw(v) => {
                format!(": THROW={}", d4rt_rs::value::value_to_string(v))
            }
            other => format!(": OTHER={other:?}"),
        };
        anyhow!("extension method `{method}` failed{detail}")
    };
    let result = ctx
        .invoke(method, positional, HashMap::new())
        .map_err(|e| dbg_err(&e))?;
    let result = if matches!(result, Value::Future(_)) {
        ctx.pump_to_completion(result).map_err(|e| dbg_err(&e))?
    } else {
        result
    };
    serde_json::to_string(&result_to_json(&result)).context("failed to serialise extension result")
}

/// Converts a method result to JSON. `MPages` (native representation is the
/// positional pair `[list, hasNextPage]`) becomes `{"list": ..., "hasNextPage": ...}`
/// so the source can map it onto `MangaPageResult`.
fn result_to_json(v: &Value) -> JsonValue {
    if let Value::Bridged(b) = v {
        let b = b.borrow();
        if b.bridged_class.name == "MPages" {
            if let Value::List(pair) = &b.native {
                let pair = pair.borrow();
                if let (Some(list), Some(has_next)) = (pair.first(), pair.get(1)) {
                    return json!({
                        "list": value_to_json(list),
                        "hasNextPage": value_to_json(has_next),
                    });
                }
            }
        }
        return value_to_json(&b.native);
    }
    value_to_json(v)
}

/// Converts a JSON argument into the interpreter's value representation.
fn json_to_value(v: &JsonValue) -> Value {
    match v {
        JsonValue::Null => Value::Null,
        JsonValue::Bool(b) => Value::Bool(*b),
        JsonValue::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else if let Some(f) = n.as_f64() {
                Value::Double(f)
            } else {
                Value::Null
            }
        }
        JsonValue::String(s) => Value::str(s),
        JsonValue::Array(a) => {
            Value::List(Rc::new(RefCell::new(a.iter().map(json_to_value).collect())))
        }
        JsonValue::Object(o) => {
            let m = nmap();
            for (k, val) in o {
                map_set(&m, k, json_to_value(val));
            }
            m
        }
    }
}
