#![allow(clippy::too_many_arguments)]

use anyhow::{Context, Result};
use wasm_macros::{aidoku_wasm_function, register_wasm_function};
use wasm_shared::{get_memory, memory_reader::write_bytes};
use wasmi::{Caller, Linker, F64};

use crate::source::wasm_store::{self, Value, WasmStore};

pub fn register_std_imports(linker: &mut Linker<WasmStore>) -> Result<()> {
    register_wasm_function!(linker, "std", "read_buffer", read_buffer)?; // OK. fixed
    register_wasm_function!(linker, "std", "buffer_len", buffer_len)?; // OK
    register_wasm_function!(linker, "std", "destroy", destroy)?; // OK
    register_wasm_function!(linker, "std", "current_date", current_date)?; // OK
    register_wasm_function!(linker, "std", "utc_offset", utc_offset)?; // OK
    register_wasm_function!(linker, "std", "parse_date", parse_date)?; // OK
    register_wasm_function!(linker, "std", "print", print)?; // OK
    linker.func_wrap(
        "std",
        "abort",
        crate::source::wasm_imports::next::env::abort,
    )?;
    Ok(())
}

enum ResultContext {
    InvalidDescriptor,
    InvalidDateString,
}

impl From<ResultContext> for i32 {
    fn from(result: ResultContext) -> i32 {
        match result {
            ResultContext::InvalidDescriptor => -1,
            ResultContext::InvalidDateString => -5,
        }
    }
}

macro_rules! serialize_variant {
    ($value:expr, $unwrap_fn:ident) => {{
        match $value
            .into_iter()
            .map(|v| v.$unwrap_fn().ok())
            .collect::<Option<Vec<_>>>()
        {
            Some(items) => Ok::<Vec<u8>, anyhow::Error>(postcard::to_allocvec(&items)?),
            None => anyhow::bail!("buffer array mixes element types"),
        }
    }};
}
macro_rules! serialize_null {
    ($value:expr) => {{
        Ok::<Vec<u8>, anyhow::Error>(postcard::to_allocvec(
            &$value.into_iter().map(|_| None::<()>).collect::<Vec<_>>(),
        )?)
    }};
}

fn read_buffer_data(caller: &mut Caller<'_, WasmStore>, pointer: usize) -> Result<Vec<u8>> {
    let wasm_store = caller.data_mut();
    let value_ref = wasm_store.get_std_value(pointer).context(-1)?;
    let data = <wasm_store::Value as Clone>::clone(&value_ref);

    Ok(match data {
        Value::String(string) => {
            if wasm_store.is_str_encode(pointer) {
                postcard::to_allocvec(&string).unwrap()
            } else {
                string.to_string().into_bytes()
            }
        }
        Value::Int(value) => postcard::to_allocvec(&value).unwrap(),
        Value::Float(value) => postcard::to_allocvec(&value).unwrap(),
        Value::Bool(value) => postcard::to_allocvec(&value).unwrap(),
        Value::Date(value) => postcard::to_allocvec(&value).unwrap(),
        Value::Vec(value) => value,
        Value::Array(value) => {
            if value.is_empty() {
                return Ok(postcard::to_allocvec(&Vec::<()>::new())?);
            } else {
                let first = value.first().unwrap();
                let bytes = match first {
                    Value::String(_) => serialize_variant!(value, try_unwrap_string),
                    Value::Int(_) => serialize_variant!(value, try_unwrap_int),
                    Value::Float(_) => serialize_variant!(value, try_unwrap_float),
                    Value::Bool(_) => serialize_variant!(value, try_unwrap_bool),
                    Value::Date(_) => serialize_variant!(value, try_unwrap_date),
                    Value::Vec(_) => serialize_variant!(value, try_unwrap_vec),

                    Value::Array(_) => anyhow::bail!("Can't serialize Array"),
                    Value::Object(_) => anyhow::bail!("Can't serialize Object"),
                    Value::HTMLElements(_) => anyhow::bail!("Can't serialize HTMLElements"),

                    Value::Null => serialize_null!(value),

                    Value::NextFilters(_) => serialize_variant!(value, try_unwrap_next_filters),
                    Value::NextManga(_) => serialize_variant!(value, try_unwrap_next_manga),
                    Value::NextChapter(_) => serialize_variant!(value, try_unwrap_next_chapter),
                    Value::NextPageContext(_) => {
                        serialize_variant!(value, try_unwrap_next_page_context)
                    }
                    Value::NextImageResponse(_) => {
                        serialize_variant!(value, try_unwrap_next_image_response)
                    }
                    Value::NextListing(_) => serialize_variant!(value, try_unwrap_next_listing),
                }?;

                return Ok(bytes);
            }
        }
        Value::Object(_) => anyhow::bail!("Can't serialize Object"),
        Value::HTMLElements(_) => anyhow::bail!("Can't serialize HTMLElements"),
        Value::Null => anyhow::bail!("Can't serialize Null"),
        Value::NextFilters(array) => postcard::to_allocvec(&array).unwrap(),
        Value::NextManga(manga) => postcard::to_allocvec(&manga).unwrap(),
        Value::NextChapter(chapter) => postcard::to_allocvec(&chapter).unwrap(),
        Value::NextPageContext(ctx) => postcard::to_allocvec(&ctx).unwrap(),
        Value::NextImageResponse(res) => postcard::to_allocvec(&res).unwrap(),
        Value::NextListing(v) => postcard::to_allocvec(&v).unwrap(),
    })
}

#[aidoku_wasm_function]
fn read_buffer(
    mut caller: Caller<'_, WasmStore>,
    ptr: i32,
    buffer_i32: i32,
    size_i32: i32,
) -> Result<i32> {
    let Some(ptr) = usize::try_from(ptr).ok() else {
        eprintln!("invalid offset");
        return Ok(-1);
    };
    let buffer = read_buffer_data(&mut caller, ptr);

    match buffer {
        Ok(buffer) => {
            let offset: usize = match usize::try_from(buffer_i32) {
                Ok(v) => v,
                Err(_) => {
                    eprintln!("invalid offset");
                    return Ok(-1);
                }
            };

            let size: usize = match usize::try_from(size_i32) {
                Ok(v) => v,
                Err(_) => {
                    eprintln!("invalid size");
                    return Ok(-1);
                }
            };

            let Some(memory) = get_memory(&mut caller) else {
                eprintln!("Memory error");
                return Ok(-1);
            };

            if size <= buffer.len() {
                write_bytes(&memory, &mut caller, &buffer, offset)
                    .context("failed to write bytes to WASM memory")?;
            };
        }
        Err(error) => {
            eprintln!("Error: {error}");

            return Ok(-1);
        }
    };

    Ok(0)
}

#[aidoku_wasm_function]
fn buffer_len(mut caller: Caller<'_, WasmStore>, ptr: i32) -> Result<i32> {
    let Some(ptr) = usize::try_from(ptr).ok() else {
        eprintln!("invalid offset");
        return Ok(-1);
    };

    let buffer = read_buffer_data(&mut caller, ptr);

    Ok(match buffer {
        Ok(buffer) => buffer.len().try_into().unwrap(),
        Err(error) => {
            eprintln!("Get buffer error: {error}");

            return Ok(-1);
        }
    })
}

#[aidoku_wasm_function]
fn destroy(mut caller: Caller<'_, WasmStore>, ptr: i32) -> Result<()> {
    let wasm_store = caller.data_mut();

    wasm_store.remove_std_value(ptr as usize);

    Ok(())
}

#[aidoku_wasm_function]
fn current_date(_caller: Caller<'_, WasmStore>) -> Result<F64> {
    use chrono::Utc;
    Ok((Utc::now().timestamp() as f64).into())
}

#[aidoku_wasm_function]
fn utc_offset(_caller: Caller<'_, WasmStore>) -> Result<i64> {
    use chrono::Local;
    Ok(Local::now().offset().utc_minus_local() as i64)
}

enum ParseTimezone {
    Named(chrono_tz::Tz),
    Local,
}

fn parse_timezone(name: &str) -> ParseTimezone {
    if name == "current" {
        ParseTimezone::Local
    } else {
        ParseTimezone::Named(name.parse().unwrap_or(chrono_tz::UTC))
    }
}

#[aidoku_wasm_function]
fn parse_date(
    _caller: Caller<'_, WasmStore>,
    string: Option<String>,
    format: Option<String>,
    _locale: Option<String>,
    timezone: Option<String>,
) -> Result<F64> {
    let Some(string) = string else {
        return Ok((Into::<i32>::into(ResultContext::InvalidDescriptor) as f64).into());
    };
    let Some(format) = format else {
        return Ok((Into::<i32>::into(ResultContext::InvalidDescriptor) as f64).into());
    };

    let Some(timezone) = timezone else {
        return Ok((Into::<i32>::into(ResultContext::InvalidDescriptor) as f64).into());
    };
    let timezone = parse_timezone(&timezone);
    let format_string = crate::source::wasm_imports::std::swift_dateformat_to_strptime(&format);

    let parsed = match timezone {
        ParseTimezone::Local => crate::source::wasm_imports::std::parse_flexible_datetime(
            &string,
            &format_string,
            chrono::Local,
        ),
        ParseTimezone::Named(timezone) => {
            crate::source::wasm_imports::std::parse_flexible_datetime(
                &string,
                &format_string,
                timezone,
            )
        }
    };

    let Some(date_time) = parsed.ok() else {
        return Ok((Into::<i32>::into(ResultContext::InvalidDateString) as f64).into());
    };
    let timestamp = date_time.timestamp() as f64
        + (date_time.timestamp_subsec_nanos() as f64) / (10f64.powi(9));
    Ok(timestamp.into())
}

#[aidoku_wasm_function]
fn print(caller: Caller<'_, WasmStore>, string: Option<String>) -> Result<()> {
    crate::source::wasm_imports::next::env::print(caller, string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::source::source_settings::SourceSettings;
    use crate::source_manager::SourceManager;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use wasmi::{Engine, Memory, Module, Store};

    const PARSE_DATE_WAT: &str = r#"
    (module
      (import "std" "parse_date"
        (func $parse_date (param i32 i32 i32 i32 i32 i32 i32 i32) (result f64)))
      (memory (export "memory") 1)
      (func (export "call_parse_date")
        (param i32 i32 i32 i32 i32 i32 i32 i32) (result f64)
        local.get 0
        local.get 1
        local.get 2
        local.get 3
        local.get 4
        local.get 5
        local.get 6
        local.get 7
        call $parse_date))
    "#;

    fn setup_store() -> (Engine, Module, Store<WasmStore>) {
        let engine = Engine::default();
        let module = Module::new(
            &engine,
            wat::parse_str(PARSE_DATE_WAT).expect("valid wat module"),
        )
        .expect("module compiles");

        let source_settings = SourceSettings::new(
            "test".to_owned(),
            &[],
            &HashMap::new(),
            &Arc::new(tokio::sync::Mutex::new(SourceManager::new(
                PathBuf::new(),
                HashMap::new(),
                Settings::default(),
            ))),
        )
        .expect("source settings");

        let store = Store::new(&engine, WasmStore::default(source_settings));
        (engine, module, store)
    }

    fn write_string(memory: &Memory, store: &mut Store<WasmStore>, offset: u32, value: &str) {
        memory
            .write(store, offset as usize, value.as_bytes())
            .expect("write string to wasm memory");
    }

    fn call_parse_date(date: &str, format: &str, locale: Option<&str>, timezone: &str) -> f64 {
        let (engine, module, mut store) = setup_store();
        let mut linker = wasmi::Linker::new(&engine);
        register_std_imports(&mut linker).expect("std imports register");
        let instance = linker
            .instantiate_and_start(&mut store, &module)
            .expect("module instantiates");
        let memory = instance
            .get_memory(&store, "memory")
            .expect("exported memory");

        let (date_ptr, format_ptr, timezone_ptr) = (16u32, 128u32, 256u32);
        write_string(&memory, &mut store, date_ptr, date);
        write_string(&memory, &mut store, format_ptr, format);
        write_string(&memory, &mut store, timezone_ptr, timezone);

        let (locale_offset, locale_len) = match locale {
            Some(locale) => {
                write_string(&memory, &mut store, 512u32, locale);
                (512, locale.len() as i32)
            }
            None => (0, 0),
        };

        let call = instance
            .get_typed_func::<(i32, i32, i32, i32, i32, i32, i32, i32), f64>(
                &mut store,
                "call_parse_date",
            )
            .expect("call_parse_date export");
        call.call(
            &mut store,
            (
                date_ptr as i32,
                date.len() as i32,
                format_ptr as i32,
                format.len() as i32,
                locale_offset,
                locale_len,
                timezone_ptr as i32,
                timezone.len() as i32,
            ),
        )
        .expect("parse_date call succeeds")
    }

    struct TzGuard(Option<String>);

    impl TzGuard {
        fn set(value: &str) -> Self {
            let previous = std::env::var("TZ").ok();
            std::env::set_var("TZ", value);
            Self(previous)
        }
    }

    impl Drop for TzGuard {
        fn drop(&mut self) {
            match &self.0 {
                Some(previous) => std::env::set_var("TZ", previous),
                None => std::env::remove_var("TZ"),
            }
        }
    }

    /// aidoku-rs encodes an absent locale as a null pointer with length 0;
    /// `parse_date` must still parse the date instead of returning -1.
    #[test]
    fn parse_date_accepts_absent_locale() {
        let date = "2023-02-27T06:34:03.000Z";
        let format = "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'";
        let timestamp = call_parse_date(date, format, None, "UTC");

        let expected = chrono::DateTime::parse_from_rfc3339(date)
            .expect("rfc3339 oracle")
            .timestamp() as f64;
        assert_eq!(timestamp, expected);
    }

    #[test]
    fn parse_date_scales_fractional_seconds() {
        for (date, format) in [
            ("2023-02-27T06:34:03.123Z", "yyyy-MM-dd'T'HH:mm:ss.SSS'Z'"),
            (
                "2023-02-27T06:34:03.617787+00:00",
                "yyyy-MM-dd'T'HH:mm:ss.SSSSSSXXX",
            ),
        ] {
            let timestamp = call_parse_date(date, format, None, "UTC");
            let oracle = chrono::DateTime::parse_from_rfc3339(date).expect("rfc3339 oracle");
            let expected =
                oracle.timestamp() as f64 + oracle.timestamp_subsec_nanos() as f64 / 10f64.powi(9);
            assert_eq!(timestamp, expected, "fraction mismatch for {date}");
        }
    }

    #[test]
    fn parse_date_honors_iso_offsets() {
        let offset_oracle = chrono::DateTime::parse_from_rfc3339("2023-02-27T06:34:03+09:00")
            .expect("rfc3339 oracle")
            .timestamp() as f64;
        let exactly_iso = call_parse_date(
            "2023-02-27T06:34:03+09:00",
            "yyyy-MM-dd'T'HH:mm:ssXXX",
            None,
            "UTC",
        );
        assert_eq!(exactly_iso, offset_oracle);
        let with_z = call_parse_date(
            "2023-02-27 06:34:03+09:00",
            "yyyy-MM-dd HH:mm:ssZ",
            None,
            "UTC",
        );
        assert_eq!(with_z, offset_oracle);

        let zulu = call_parse_date(
            "2023-02-27T06:34:03Z",
            "yyyy-MM-dd'T'HH:mm:ssXXX",
            None,
            "America/New_York",
        );
        let zulu_oracle = chrono::DateTime::parse_from_rfc3339("2023-02-27T06:34:03Z")
            .expect("rfc3339 oracle")
            .timestamp() as f64;
        assert_eq!(zulu, zulu_oracle);
    }

    #[test]
    fn parse_date_current_uses_local_timezone() {
        let _guard = TzGuard::set("JST-9");
        let timestamp = call_parse_date(
            "2023-02-27T06:34:03",
            "yyyy-MM-dd'T'HH:mm:ss",
            None,
            "current",
        );
        let expected = chrono::DateTime::parse_from_rfc3339("2023-02-26T21:34:03Z")
            .expect("rfc3339 oracle")
            .timestamp() as f64;
        assert_eq!(timestamp, expected);
    }

    #[test]
    fn parse_timezone_current_resolves_to_local() {
        assert!(matches!(parse_timezone("current"), ParseTimezone::Local));
        assert!(matches!(
            parse_timezone("Asia/Tokyo"),
            ParseTimezone::Named(_)
        ));
    }

    #[test]
    fn parse_date_parses_http_date_headers() {
        let date = "Mon, 02 Jun 2025 12:00:00 GMT";
        let timestamp = call_parse_date(
            date,
            "EEE, dd MMM yyyy HH:mm:ss zzz",
            Some("en_US_POSIX"),
            "UTC",
        );
        let expected = chrono::DateTime::parse_from_rfc2822(date)
            .expect("rfc2822 oracle")
            .timestamp() as f64;
        assert_eq!(timestamp, expected);
    }
}
