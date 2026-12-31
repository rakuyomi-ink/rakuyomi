use crate::{
    source::wasm_imports::net::{get_building_request, DEFAULT_USER_AGENT},
    util::has_internet_connection,
};
use anyhow::{Context, Result};
use futures::executor;
use reqwest::Method;

use wasm_macros::{aidoku_wasm_function, register_wasm_function};
use wasm_shared::{get_memory, memory_reader::read_values};
use wasmi::{Caller, Linker};

use crate::source::wasm_store::{RequestState, WasmStore};

#[repr(C)]
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Head,
    Delete,
    Patch,
    Options,
    Connect,
    Trace,
}

pub fn register_net_imports(linker: &mut Linker<WasmStore>) -> Result<()> {
    register_wasm_function!(linker, "net", "init", init)?;
    register_wasm_function!(linker, "net", "send", send)?;
    register_wasm_function!(linker, "net", "send_all", send_all)?;
    register_wasm_function!(linker, "net", "set_url", set_url)?;
    register_wasm_function!(linker, "net", "set_header", set_header)?;
    register_wasm_function!(linker, "net", "set_body", set_body)?;
    register_wasm_function!(linker, "net", "set_timeout", set_timeout)?;
    register_wasm_function!(linker, "net", "data_len", data_len)?;
    register_wasm_function!(linker, "net", "read_data", read_data)?;
    register_wasm_function!(linker, "net", "get_url", get_url)?;
    register_wasm_function!(linker, "net", "get_image", get_image)?;
    register_wasm_function!(linker, "net", "get_status_code", get_status_code)?;
    register_wasm_function!(linker, "net", "get_header", get_header)?;
    register_wasm_function!(linker, "net", "html", html)?;
    register_wasm_function!(linker, "net", "set_rate_limit", set_rate_limit)?;

    Ok(())
}

enum ResultContext {
    Success,
    InvalidDescriptor,
    InvalidMethod,
    MissingData,
    RequestError,
    FailedMemoryWrite,
    NotAnImage,
}

impl From<ResultContext> for Result<i32> {
    fn from(result: ResultContext) -> Self {
        Ok(result.into())
    }
}

impl From<ResultContext> for i32 {
    fn from(result: ResultContext) -> Self {
        match result {
            ResultContext::Success => 0,
            ResultContext::InvalidDescriptor => -1,
            ResultContext::InvalidMethod => -3,
            ResultContext::MissingData => -7,
            ResultContext::RequestError => -10,
            ResultContext::FailedMemoryWrite => -11,
            ResultContext::NotAnImage => -12,
        }
    }
}
type FFIResult = Result<i32>;

fn to_method(value: HttpMethod) -> Method {
    match value {
        HttpMethod::Get => Method::GET,
        HttpMethod::Post => Method::POST,
        HttpMethod::Put => Method::PUT,
        HttpMethod::Head => Method::HEAD,
        HttpMethod::Delete => Method::DELETE,
        HttpMethod::Patch => Method::PATCH,
        HttpMethod::Options => Method::OPTIONS,
        HttpMethod::Connect => Method::CONNECT,
        HttpMethod::Trace => Method::TRACE,
    }
}
#[aidoku_wasm_function]
fn init(mut caller: Caller<'_, WasmStore>, method: i32) -> FFIResult {
    let method = match method {
        0 => HttpMethod::Get,
        1 => HttpMethod::Post,
        2 => HttpMethod::Put,
        3 => HttpMethod::Head,
        4 => HttpMethod::Delete,
        5 => HttpMethod::Patch,
        6 => HttpMethod::Options,
        7 => HttpMethod::Connect,
        8 => HttpMethod::Trace,
        _ => return ResultContext::InvalidMethod.into(),
    };
    let wasm_store = caller.data_mut();

    let request_descriptor = wasm_store.create_request();
    let Some(request) = get_building_request(wasm_store, request_descriptor).ok() else {
        return ResultContext::FailedMemoryWrite.into();
    };
    request.method = Some(to_method(method));

    request
        .headers
        .insert("User-Agent".into(), DEFAULT_USER_AGENT.into());

    Ok(request_descriptor as i32)
}

#[aidoku_wasm_function]
fn send(caller: Caller<'_, WasmStore>, request_ptr: i32) -> FFIResult {
    crate::source::wasm_imports::net::send(caller, request_ptr)?;
    ResultContext::Success.into()
}
#[aidoku_wasm_function]
fn send_all(mut caller: Caller<'_, WasmStore>, rd: i32, len: i32) -> FFIResult {
    let Some(memory) = get_memory(&mut caller) else {
        return ResultContext::FailedMemoryWrite.into();
    };

    let ids = {
        let Some(v) = read_values::<i32>(&memory, &caller, rd as usize, len as usize) else {
            return ResultContext::MissingData.into();
        };
        v
    };

    let store = caller.data_mut();
    let cancellation_token = store.context.cancellation_token.clone();

    let has_internet_connection =
        executor::block_on(cancellation_token.run_until_cancelled(has_internet_connection()))
            .context("failed to check internet connection")?;
    if !has_internet_connection {
        anyhow::bail!("no internet connection available");
    }

    for request_descriptor_i32 in ids {
        let Some(request_descriptor_i32) = usize::try_from(request_descriptor_i32).ok() else {
            return ResultContext::InvalidDescriptor.into();
        };
        store.rate_limit_acquire();

        let response_data = crate::source::wasm_imports::net::execute_request(
            &cancellation_token,
            store,
            request_descriptor_i32,
        )?;

        *store
            .get_mut_request(request_descriptor_i32)
            .context("failed to get request state")? = RequestState::Sent(response_data);
    }

    ResultContext::Success.into()
}

#[aidoku_wasm_function]
fn set_url(caller: Caller<'_, WasmStore>, request_ptr: i32, url: Option<String>) -> FFIResult {
    crate::source::wasm_imports::net::set_url(caller, request_ptr, url)?;
    ResultContext::Success.into()
}
#[aidoku_wasm_function]
fn get_url(caller: Caller<'_, WasmStore>, request_ptr: i32) -> Result<i32> {
    crate::source::wasm_imports::net::get_url(caller, request_ptr)
}
#[aidoku_wasm_function]
fn set_header(
    caller: Caller<'_, WasmStore>,
    request_ptr: i32,
    name: Option<String>,
    value: Option<String>,
) -> Result<i32> {
    crate::source::wasm_imports::net::set_header(caller, request_ptr, name, value)?;

    ResultContext::Success.into()
}

#[aidoku_wasm_function]
fn set_body(caller: Caller<'_, WasmStore>, request_ptr: i32, bytes: Option<Vec<u8>>) -> FFIResult {
    crate::source::wasm_imports::net::set_body(caller, request_ptr, bytes)?;
    ResultContext::Success.into()
}

#[aidoku_wasm_function]
fn set_timeout(mut caller: Caller<'_, WasmStore>, request_ptr: i32, value: f64) -> FFIResult {
    let builder = get_building_request(caller.data_mut(), request_ptr.try_into()?)?;
    builder.timeout = Some(value);

    ResultContext::Success.into()
}

#[aidoku_wasm_function]
fn data_len(caller: Caller<'_, WasmStore>, request_ptr: i32) -> Result<i32> {
    crate::source::wasm_imports::net::get_data_size(caller, request_ptr)
}

#[aidoku_wasm_function]
fn read_data(caller: Caller<'_, WasmStore>, request_ptr: i32, buffer: i32, size: i32) -> FFIResult {
    crate::source::wasm_imports::net::get_data(caller, request_ptr, buffer, size)?;
    ResultContext::Success.into()
}

#[aidoku_wasm_function]
fn get_image(mut caller: Caller<'_, WasmStore>, request_ptr: i32) -> FFIResult {
    let wasm_store = caller.data_mut();
    let Some(request_descriptor): Option<usize> = request_ptr.try_into().ok() else {
        return ResultContext::InvalidDescriptor.into();
    };

    let bytes_to_create_image = {
        let Some(request) = wasm_store.get_mut_request(request_descriptor) else {
            return ResultContext::InvalidDescriptor.into();
        };

        let response = match request {
            RequestState::Sent(response) => Some(response),
            _ => None,
        };
        let Some(response) = response else {
            return ResultContext::RequestError.into();
        };

        response
            .body
            .as_ref()
            .context("response body not found")?
            .clone()
    };

    Ok(wasm_store
        .create_image(&bytes_to_create_image)
        .map(|v| v as i32)
        .unwrap_or(ResultContext::NotAnImage.into()))
}
#[aidoku_wasm_function]
fn get_status_code(caller: Caller<'_, WasmStore>, request_ptr: i32) -> Result<i32> {
    crate::source::wasm_imports::net::get_status_code(caller, request_ptr)
}
#[aidoku_wasm_function]
fn get_header(
    caller: Caller<'_, WasmStore>,
    request_ptr: i32,
    name: Option<String>,
) -> Result<i32> {
    crate::source::wasm_imports::net::get_header(caller, request_ptr, name)
}

#[aidoku_wasm_function]
fn html(caller: Caller<'_, WasmStore>, request_ptr: i32) -> Result<i32> {
    crate::source::wasm_imports::net::html(caller, request_ptr)
}
#[aidoku_wasm_function]
fn set_rate_limit(
    mut caller: Caller<'_, WasmStore>,
    permits: i32,
    period: i32,
    unit: i32,
) -> Result<()> {
    let store = caller.data_mut();

    let time_unit = match unit {
        0 => 1,
        1 => 60,
        2 => 3600,
        _ => 0,
    };

    store.set_rate_limit(
        Some(permits.try_into()?),
        Some((period * time_unit).try_into()?),
    );

    Ok(())
}
