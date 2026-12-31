use anyhow::{Context, Result};

use dom_query::Document;
use wasm_macros::{aidoku_wasm_function, register_wasm_function};
use wasmi::{Caller, Linker};

use crate::source::wasm_imports::html as aidoku_html;
use crate::source::{
    html_element::HTMLElement,
    wasm_store::{Value, WasmStore},
};

pub fn register_html_imports(linker: &mut Linker<WasmStore>) -> Result<()> {
    register_wasm_function!(linker, "html", "parse", parse)?;
    register_wasm_function!(linker, "html", "parse_fragment", parse_fragment)?;
    register_wasm_function!(linker, "html", "escape", escape)?;
    register_wasm_function!(linker, "html", "unescape", unescape)?;
    register_wasm_function!(linker, "html", "select", select)?;
    register_wasm_function!(linker, "html", "select_first", select_first)?;
    register_wasm_function!(linker, "html", "attr", attr)?;
    register_wasm_function!(linker, "html", "text", text)?;
    register_wasm_function!(linker, "html", "untrimmed_text", untrimmed_text)?;
    register_wasm_function!(linker, "html", "html", html)?;
    register_wasm_function!(linker, "html", "outer_html", outer_html)?;
    register_wasm_function!(linker, "html", "remove", remove)?;
    register_wasm_function!(linker, "html", "set_text", set_text)?;
    register_wasm_function!(linker, "html", "set_html", set_html)?;
    register_wasm_function!(linker, "html", "prepend", prepend)?;
    register_wasm_function!(linker, "html", "append", append)?;
    register_wasm_function!(linker, "html", "parent", parent)?;
    register_wasm_function!(linker, "html", "kind", kind)?;
    register_wasm_function!(linker, "html", "child_nodes", child_nodes)?;
    register_wasm_function!(linker, "html", "children", children)?;
    register_wasm_function!(linker, "html", "siblings", siblings)?;
    register_wasm_function!(linker, "html", "next", next)?;
    register_wasm_function!(linker, "html", "previous", previous)?;
    register_wasm_function!(linker, "html", "base_uri", base_uri)?;
    register_wasm_function!(linker, "html", "own_text", own_text)?;
    register_wasm_function!(linker, "html", "data", data)?;
    register_wasm_function!(linker, "html", "id", id)?;
    register_wasm_function!(linker, "html", "tag_name", tag_name)?;
    register_wasm_function!(linker, "html", "class_name", class_name)?;
    register_wasm_function!(linker, "html", "has_class", has_class)?;
    register_wasm_function!(linker, "html", "add_class", add_class)?;
    register_wasm_function!(linker, "html", "remove_class", remove_class)?;
    register_wasm_function!(linker, "html", "has_attr", has_attr)?;
    register_wasm_function!(linker, "html", "set_attr", set_attr)?;
    register_wasm_function!(linker, "html", "remove_attr", remove_attr)?;
    register_wasm_function!(linker, "html", "first", first)?;
    register_wasm_function!(linker, "html", "last", last)?;
    register_wasm_function!(linker, "html", "get", get)?;
    register_wasm_function!(linker, "html", "size", size)?;

    Ok(())
}

macro_rules! forward_html_import {
    ($($name:ident),* $(,)?) => {
        $(
            #[aidoku_wasm_function]
            fn $name(caller: Caller<'_, WasmStore>, ptr: i32) -> Result<i32> {
                aidoku_html::$name(caller, ptr)
            }
        )*
    };
}

macro_rules! forward_html_import_with_string_argument {
    ($($name:ident),* $(,)?) => {
        $(
            #[aidoku_wasm_function]
            fn $name(
                caller: Caller<'_, WasmStore>,
                ptr: i32,
                value: Option<String>,
            ) -> Result<i32> {
                aidoku_html::$name(caller, ptr, value)
            }
        )*
    };
}

forward_html_import!(
    text,
    untrimmed_text,
    html,
    outer_html,
    base_uri,
    own_text,
    data,
    id,
    tag_name,
    class_name,
    first,
    last,
);

forward_html_import_with_string_argument!(
    select, set_text, set_html, prepend, append, has_class, has_attr,
);

enum ResultContext {
    InvalidDescriptor,
    InvalidString,
    InvalidQuery,
    #[allow(clippy::enum_variant_names)]
    NoResult,
}

impl From<ResultContext> for i32 {
    fn from(result: ResultContext) -> Self {
        match result {
            ResultContext::InvalidDescriptor => -1,
            ResultContext::InvalidString => -2,
            ResultContext::InvalidQuery => -4,
            ResultContext::NoResult => -5,
        }
    }
}
impl From<ResultContext> for Result<i32> {
    fn from(result: ResultContext) -> Self {
        Ok(result.into())
    }
}
type FFIResult = Result<i32>;

fn store_document(
    caller: &mut Caller<'_, WasmStore>,
    document: Document,
    base_uri: Option<String>,
) -> i32 {
    let node_id = document.root().id;
    let store = caller.data_mut();
    let element = HTMLElement {
        document: store.set_html(document),
        node_id,
        base_uri,
    };

    store.store_std_value(Value::from(vec![element]).into()) as i32
}

#[aidoku_wasm_function]
fn parse(
    mut caller: Caller<'_, WasmStore>,
    data: Option<String>,
    base_uri: Option<String>,
) -> FFIResult {
    let Some(text) = data else {
        return ResultContext::InvalidString.into();
    };
    Ok(store_document(&mut caller, Document::from(text), base_uri))
}

#[aidoku_wasm_function]
fn parse_fragment(
    mut caller: Caller<'_, WasmStore>,
    data: Option<String>,
    base_uri: Option<String>,
) -> FFIResult {
    let Some(text) = data else {
        return ResultContext::InvalidString.into();
    };

    let document = Document::from(format!("<html><head></head><body>{}</body></html>", text));
    Ok(store_document(&mut caller, document, base_uri))
}

#[aidoku_wasm_function]
fn escape(mut caller: Caller<'_, WasmStore>, text: Option<String>) -> Result<i32> {
    let Some(text) = text else {
        return ResultContext::InvalidString.into();
    };
    let escaped = html_escape::encode_safe(&text).to_string();

    let store = caller.data_mut();
    Ok(store.store_std_value(Value::from(escaped).into()) as i32)
}
#[aidoku_wasm_function]
fn unescape(mut caller: Caller<'_, WasmStore>, text: Option<String>) -> Result<i32> {
    let Some(text) = text else {
        return ResultContext::InvalidString.into();
    };
    let escaped = html_escape::decode_html_entities(&text).to_string();

    let store = caller.data_mut();
    Ok(store.store_std_value(Value::from(escaped).into()) as i32)
}
#[aidoku_wasm_function]
fn select_first(
    mut caller: Caller<'_, WasmStore>,
    descriptor: i32,
    selector: Option<String>,
) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let Some(std_value) = wasm_store.get_std_value(descriptor as usize) else {
        return ResultContext::InvalidDescriptor.into();
    };
    let Some(html_elements) = (match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }) else {
        return ResultContext::NoResult.into();
    };

    let Some(selector) = selector else {
        return ResultContext::InvalidQuery.into();
    };

    let mut selected_element = None;
    for el in html_elements.iter() {
        match el.select_soup_first(wasm_store, &selector)? {
            Some(found) => {
                selected_element = Some(found);
                break;
            }
            None => continue,
        }
    }

    let Some(selected_element) = selected_element else {
        return ResultContext::NoResult.into();
    };

    Ok(wasm_store.store_std_value(Value::from(vec![selected_element]).into()) as i32)
}
#[aidoku_wasm_function]
fn attr(caller: Caller<'_, WasmStore>, ptr: i32, selector: Option<String>) -> Result<i32> {
    match aidoku_html::attr(caller, ptr, selector) {
        Ok(v) => Ok(v),
        Err(err) => {
            if err
                .downcast_ref::<aidoku_html::AttributeNotFound>()
                .is_some()
            {
                ResultContext::NoResult.into()
            } else {
                Err(err)
            }
        }
    }
}
#[aidoku_wasm_function]
fn remove(mut caller: Caller<'_, WasmStore>, ptr: i32) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(ptr as usize)
        .context("failed to get standard value")?;

    let Some(elements) = (match std_value.as_ref() {
        Value::HTMLElements(elements) => elements.into(),
        _ => None,
    }) else {
        return Ok(-1);
    };

    for element in elements {
        element.remove(wasm_store);
    }

    Ok(0)
}

fn with_html_elements(
    caller: &mut Caller<'_, WasmStore>,
    ptr: i32,
    action: impl FnOnce(&mut WasmStore, &[HTMLElement]) -> Result<i32>,
) -> Result<i32> {
    let Some(descriptor): Option<usize> = ptr.try_into().ok() else {
        return ResultContext::InvalidDescriptor.into();
    };

    let wasm_store = caller.data_mut();
    let Some(std_value) = wasm_store.get_std_value(descriptor) else {
        return ResultContext::InvalidDescriptor.into();
    };
    let Some(html_elements) = (match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }) else {
        return ResultContext::NoResult.into();
    };

    action(wasm_store, html_elements)
}

#[aidoku_wasm_function]
fn parent(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.parent(wasm_store))
            .collect();

        Ok(wasm_store.store_std_value(Value::from(selected_elements).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn kind(mut caller: Caller<'_, WasmStore>, ptr: i32) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(ptr as usize)
        .context("failed to get standard value")?;
    let Some(html_elements) = (match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }) else {
        return Ok(0);
    };
    let Some(element) = html_elements.first() else {
        return Ok(0);
    };
    let kind = element.kind(wasm_store).unwrap_or(0);
    Ok(if html_elements.len() > 1 && kind == 5 {
        6
    } else {
        kind
    })
}

#[aidoku_wasm_function]
fn child_nodes(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.child_nodes(wasm_store).into_iter().flatten())
            .collect();
        Ok(wasm_store.store_std_value(Value::HTMLElements(selected_elements).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn children(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.children(wasm_store).into_iter().flatten())
            .collect();

        Ok(wasm_store.store_std_value(Value::HTMLElements(selected_elements).into()) as i32)
    })
}
#[aidoku_wasm_function]
fn siblings(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.siblings(wasm_store).into_iter().flatten())
            .collect();

        Ok(wasm_store.store_std_value(Value::HTMLElements(selected_elements).into()) as i32)
    })
}
#[aidoku_wasm_function]
fn next(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.next(wasm_store))
            .collect();

        Ok(wasm_store.store_std_value(Value::from(selected_elements).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn previous(mut caller: Caller<'_, WasmStore>, ptr: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let selected_elements: Vec<_> = html_elements
            .iter()
            .flat_map(|element| element.previous(wasm_store))
            .collect();

        Ok(wasm_store.store_std_value(Value::from(selected_elements).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn add_class(mut caller: Caller<'_, WasmStore>, ptr: i32, name: Option<String>) -> Result<i32> {
    let Some(name) = name else {
        return ResultContext::InvalidString.into();
    };

    aidoku_html::with_first_element(&mut caller, ptr, |wasm_store, first_element| {
        first_element.add_class(wasm_store, &name);
    })
}
#[aidoku_wasm_function]
fn remove_class(mut caller: Caller<'_, WasmStore>, ptr: i32, name: Option<String>) -> Result<i32> {
    let Some(name) = name else {
        return ResultContext::InvalidString.into();
    };

    aidoku_html::with_first_element(&mut caller, ptr, |wasm_store, first_element| {
        first_element.remove_class(wasm_store, &name);
    })
}

#[aidoku_wasm_function]
fn set_attr(
    mut caller: Caller<'_, WasmStore>,
    ptr: i32,
    name: Option<String>,
    value: Option<String>,
) -> Result<i32> {
    let Some(name) = name else {
        return ResultContext::InvalidString.into();
    };
    let Some(value) = value else {
        return ResultContext::InvalidString.into();
    };

    aidoku_html::with_first_element(&mut caller, ptr, |wasm_store, first_element| {
        first_element.set_attr(wasm_store, &name, &value);
    })
}
#[aidoku_wasm_function]
fn remove_attr(mut caller: Caller<'_, WasmStore>, ptr: i32, name: Option<String>) -> Result<i32> {
    let Some(name) = name else {
        return ResultContext::InvalidString.into();
    };

    aidoku_html::with_first_element(&mut caller, ptr, |wasm_store, first_element| {
        first_element.remove_attr(wasm_store, &name);
    })
}

#[aidoku_wasm_function]
fn get(mut caller: Caller<'_, WasmStore>, ptr: i32, index: i32) -> FFIResult {
    with_html_elements(&mut caller, ptr, |wasm_store, html_elements| {
        let len = html_elements.len() as i32;
        if len == 0 {
            return ResultContext::NoResult.into();
        }

        let element = html_elements.get(index as usize);
        if let Some(element) = element {
            Ok(wasm_store.store_std_value(Value::from(vec![element.clone()]).into()) as i32)
        } else {
            ResultContext::NoResult.into()
        }
    })
}

#[aidoku_wasm_function]
fn size(mut caller: Caller<'_, WasmStore>, ptr: i32) -> Result<i32> {
    with_html_elements(&mut caller, ptr, |_, html_elements| {
        Ok(html_elements.len() as i32)
    })
}
