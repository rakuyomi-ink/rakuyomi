use anyhow::{anyhow, Context, Result};

use dom_query::Document;
use wasm_macros::{aidoku_wasm_function, register_wasm_function};
use wasmi::{Caller, Linker};

use crate::source::html_element::HTMLElement;
use crate::source::wasm_store::{Value, WasmStore};

pub fn register_html_imports(linker: &mut Linker<WasmStore>) -> Result<()> {
    register_wasm_function!(linker, "html", "parse", parse)?;
    register_wasm_function!(linker, "html", "parse_fragment", parse_fragment)?;
    register_wasm_function!(linker, "html", "parse_with_uri", parse_with_uri)?;
    register_wasm_function!(
        linker,
        "html",
        "parse_fragment_with_uri",
        parse_fragment_with_uri
    )?;

    register_wasm_function!(linker, "html", "select", select)?;
    register_wasm_function!(linker, "html", "attr", attr)?;

    register_wasm_function!(linker, "html", "set_text", set_text)?;
    register_wasm_function!(linker, "html", "set_html", set_html)?;
    register_wasm_function!(linker, "html", "prepend", prepend)?;
    register_wasm_function!(linker, "html", "append", append)?;
    register_wasm_function!(linker, "html", "first", first)?;
    register_wasm_function!(linker, "html", "last", last)?;
    register_wasm_function!(linker, "html", "next", next)?;
    register_wasm_function!(linker, "html", "previous", previous)?;

    register_wasm_function!(linker, "html", "base_uri", base_uri)?;
    register_wasm_function!(linker, "html", "body", body)?;
    register_wasm_function!(linker, "html", "text", text)?;
    register_wasm_function!(linker, "html", "untrimmed_text", untrimmed_text)?;
    register_wasm_function!(linker, "html", "own_text", own_text)?;

    register_wasm_function!(linker, "html", "data", data)?;
    register_wasm_function!(linker, "html", "array", array)?;
    register_wasm_function!(linker, "html", "html", html)?;
    register_wasm_function!(linker, "html", "outer_html", outer_html)?;

    register_wasm_function!(linker, "html", "escape", escape)?;
    register_wasm_function!(linker, "html", "unescape", unescape)?;
    register_wasm_function!(linker, "html", "id", id)?;
    register_wasm_function!(linker, "html", "tag_name", tag_name)?;
    register_wasm_function!(linker, "html", "class_name", class_name)?;
    register_wasm_function!(linker, "html", "has_class", has_class)?;
    register_wasm_function!(linker, "html", "has_attr", has_attr)?;

    Ok(())
}

pub(crate) fn with_first_element(
    caller: &mut Caller<'_, WasmStore>,
    descriptor: i32,
    action: impl FnOnce(&mut WasmStore, &HTMLElement),
) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(descriptor as usize)
        .context("failed to get standard value")?;

    let Some(first_element) = (match std_value.as_ref() {
        Value::HTMLElements(elements) => elements.first(),
        _ => None,
    }) else {
        return Ok(-1);
    };

    action(wasm_store, first_element);

    Ok(0)
}

fn with_single_element(
    caller: &mut Caller<'_, WasmStore>,
    descriptor: usize,
    action: impl FnOnce(&mut WasmStore, &HTMLElement) -> Result<i32>,
) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(descriptor)
        .context("failed to get value from store")?;
    let element = match std_value.as_ref() {
        Value::HTMLElements(elements) if elements.len() == 1 => {
            Some(elements.last().unwrap().clone())
        }
        _ => None,
    }
    .context("expected a single HTMLElement")?;

    action(wasm_store, &element)
}

fn with_elements(
    caller: &mut Caller<'_, WasmStore>,
    descriptor: usize,
    missing_elements_error: &'static str,
    action: impl FnOnce(&mut WasmStore, &[HTMLElement]) -> Result<i32>,
) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(descriptor)
        .context("failed to get value from store")?;
    let elements = match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }
    .context(missing_elements_error)?;

    action(wasm_store, elements)
}

fn text_or_string(
    caller: &mut Caller<'_, WasmStore>,
    descriptor: usize,
    action: impl FnOnce(&mut WasmStore, &str) -> Result<i32>,
) -> Result<i32> {
    let wasm_store = caller.data_mut();
    let text = match wasm_store
        .get_std_value(descriptor)
        .context("failed to get value from store")?
        .as_ref()
    {
        Value::HTMLElements(elements) => {
            let text = elements
                .iter()
                .filter_map(|element| element.text(wasm_store))
                .collect::<Vec<_>>()
                .join(" ");
            Some(text)
        }
        Value::String(s) => Some(s.to_owned()),
        _ => None,
    }
    .context("expected HTMLElements or String value")?;

    action(wasm_store, &text)
}

#[aidoku_wasm_function]
fn parse(caller: Caller<'_, WasmStore>, data: Option<String>) -> Result<i32> {
    parse_with_uri(caller, data, None)
}

#[aidoku_wasm_function]
fn parse_fragment(caller: Caller<'_, WasmStore>, data: Option<String>) -> Result<i32> {
    parse_fragment_with_uri(caller, data, None)
}

#[aidoku_wasm_function]
fn parse_with_uri(
    mut caller: Caller<'_, WasmStore>,
    data: Option<String>,
    base_uri: Option<String>,
) -> Result<i32> {
    let store = caller.data_mut();
    let document = Document::from(data.context("data is required for parse_with_uri")?);

    let node_id = document.root().id;
    let html_element = HTMLElement {
        document: store.set_html(document),
        node_id,
        base_uri,
    };

    Ok(store.store_std_value(Value::from(vec![html_element]).into()) as i32)
}

#[aidoku_wasm_function]
fn parse_fragment_with_uri(
    mut caller: Caller<'_, WasmStore>,
    data: Option<String>,
    base_uri: Option<String>,
) -> Result<i32> {
    let store = caller.data_mut();
    let fragment = Document::fragment(format!(
        "<html><head></head><body>{}</body></html>",
        data.context("data is required for parse_fragment_with_uri")?
    ));
    let node_id = fragment.root().id;
    let html_element = HTMLElement {
        document: store.set_html(fragment),
        node_id,
        base_uri,
    };

    Ok(store.store_std_value(Value::from(vec![html_element]).into()) as i32)
}

#[aidoku_wasm_function]
pub fn select(
    mut caller: Caller<'_, WasmStore>,
    descriptor_i32: i32,
    selector: Option<String>,
) -> Result<i32> {
    let descriptor: usize = descriptor_i32
        .try_into()
        .context("couldn't convert descriptor to i32")?;
    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(descriptor)
        .ok_or_else(|| anyhow!("failed to get value from store"))?;
    let html_elements = match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }
    .context("expected HTMLElements value")?;

    let selector = selector.context("selector is required for select function")?;
    let selected_elements: Vec<_> = html_elements
        .iter()
        .map(|element| element.select_soup(wasm_store, &selector))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .flatten()
        .collect();

    Ok(wasm_store.store_std_value(Value::from(selected_elements).into()) as i32)
}

#[derive(Debug)]
pub struct AttributeNotFound;

impl std::fmt::Display for AttributeNotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "attribute not found")
    }
}

impl std::error::Error for AttributeNotFound {}
#[aidoku_wasm_function]
pub fn attr(
    mut caller: Caller<'_, WasmStore>,
    descriptor_i32: i32,
    selector: Option<String>,
) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;
    let selector = selector.context("selector is required for attr function")?;

    let wasm_store = caller.data_mut();
    let std_value = wasm_store
        .get_std_value(descriptor)
        .context("failed to get standard value")?;
    let elements = match std_value.as_ref() {
        Value::HTMLElements(elements) => Some(elements),
        _ => None,
    }
    .context("expected HTMLElements value")?;

    let attr = elements
        .iter()
        .find_map(|element| element.attr(wasm_store, &selector))
        .context(AttributeNotFound)?
        .to_owned();

    Ok(wasm_store.store_std_value(Value::from(attr).into()) as i32)
}

#[aidoku_wasm_function]
pub fn set_text(
    mut caller: Caller<'_, WasmStore>,
    descriptor: i32,
    text: Option<String>,
) -> Result<i32> {
    let text = text.unwrap_or_default();

    with_first_element(&mut caller, descriptor, |wasm_store, first_element| {
        first_element.set_text(wasm_store, &text);
    })
}

#[aidoku_wasm_function]
pub fn set_html(
    mut caller: Caller<'_, WasmStore>,
    descriptor: i32,
    html: Option<String>,
) -> Result<i32> {
    let html = html.unwrap_or_default();

    with_first_element(&mut caller, descriptor, |wasm_store, first_element| {
        first_element.set_html(wasm_store, &html);
    })
}

#[aidoku_wasm_function]
pub fn prepend(
    mut caller: Caller<'_, WasmStore>,
    descriptor: i32,
    text: Option<String>,
) -> Result<i32> {
    let text = text.unwrap_or_default();

    with_first_element(&mut caller, descriptor, |wasm_store, first_element| {
        first_element.prepend(wasm_store, &text);
    })
}

#[aidoku_wasm_function]
pub fn append(
    mut caller: Caller<'_, WasmStore>,
    descriptor: i32,
    text: Option<String>,
) -> Result<i32> {
    let text = text.unwrap_or_default();

    with_first_element(&mut caller, descriptor, |wasm_store, first_element| {
        first_element.append(wasm_store, &text);
    })
}

#[aidoku_wasm_function]
pub fn first(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let element = elements
                .first()
                .cloned()
                .context("no elements found in HTMLElements")?;

            Ok(wasm_store.store_std_value(Value::from(vec![element]).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn last(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let element = elements
                .last()
                .cloned()
                .context("no elements found in HTMLElements")?;

            Ok(wasm_store.store_std_value(Value::from(vec![element]).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
fn next(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let new_element = element
            .next(wasm_store)
            .context("no next sibling element found")?;

        Ok(wasm_store.store_std_value(Value::from(vec![new_element]).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn previous(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let new_element = element
            .previous(wasm_store)
            .context("no previous sibling element found")?;

        Ok(wasm_store.store_std_value(Value::from(vec![new_element]).into()) as i32)
    })
}

#[aidoku_wasm_function]
pub fn base_uri(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let base_uri = element.base_uri.clone().unwrap_or("".to_owned());

        Ok(wasm_store.store_std_value(Value::from(base_uri).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn body(caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    select(caller, descriptor_i32, Some("body".into()))
}

#[aidoku_wasm_function]
pub fn text(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let text = elements
                .iter()
                .filter_map(|element| element.text(wasm_store))
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_owned();

            Ok(wasm_store.store_std_value(Value::from(text).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn untrimmed_text(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let text = elements
                .iter()
                .filter_map(|element| element.untrimmed_text(wasm_store))
                .collect::<Vec<_>>()
                .join(" ")
                .to_owned();

            Ok(wasm_store.store_std_value(Value::from(text).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn own_text(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected single HTMLElement or String value",
        |wasm_store, elements| {
            let own_text = elements
                .first()
                .and_then(|n| n.own_text(wasm_store))
                .context("expected single HTMLElement or String value")?;

            Ok(wasm_store.store_std_value(Value::String(own_text).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn data(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected single HTMLElement or String value",
        |wasm_store, elements| {
            let data = elements
                .first()
                .and_then(|n| n.data(wasm_store))
                .context("expected single HTMLElement or String value")?;

            Ok(wasm_store.store_std_value(Value::String(data).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
fn array(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let array_value: Vec<Value> = elements
                .iter()
                .map(|element| vec![element.clone()].into())
                .collect();

            Ok(wasm_store.store_std_value(Value::from(array_value).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn html(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let inner_htmls = elements
                .iter()
                .filter_map(|element| element.html(wasm_store))
                .collect::<Vec<_>>()
                .join("\n");

            Ok(wasm_store.store_std_value(Value::from(inner_htmls).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
pub fn outer_html(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_elements(
        &mut caller,
        descriptor,
        "expected HTMLElements value",
        |wasm_store, elements| {
            let htmls = elements
                .iter()
                .filter_map(|element| element.outer_html(wasm_store))
                .collect::<Vec<_>>()
                .join("\n");

            Ok(wasm_store.store_std_value(Value::from(htmls).into()) as i32)
        },
    )
}

#[aidoku_wasm_function]
fn escape(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    text_or_string(&mut caller, descriptor, |wasm_store, text| {
        let escaped = html_escape::encode_safe(text).to_string();

        Ok(wasm_store.store_std_value(Value::from(escaped).into()) as i32)
    })
}

#[aidoku_wasm_function]
fn unescape(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    text_or_string(&mut caller, descriptor, |wasm_store, text| {
        let unescaped = html_escape::decode_html_entities(text).to_string();

        Ok(wasm_store.store_std_value(Value::from(unescaped).into()) as i32)
    })
}

#[aidoku_wasm_function]
pub fn id(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let id = element
            .id(wasm_store)
            .context("element has no id attribute")?
            .to_owned();

        Ok(wasm_store.store_std_value(Value::from(id).into()) as i32)
    })
}

#[aidoku_wasm_function]
pub fn tag_name(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let tag_name = element
            .tag(wasm_store)
            .context("not exists element")?
            .to_owned();

        Ok(wasm_store.store_std_value(Value::from(tag_name).into()) as i32)
    })
}

#[aidoku_wasm_function]
pub fn class_name(mut caller: Caller<'_, WasmStore>, descriptor_i32: i32) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let class_name = element
            .class(wasm_store)
            .context("element has no class attribute")?;

        Ok(wasm_store.store_std_value(Value::from(class_name).into()) as i32)
    })
}

#[aidoku_wasm_function]
pub fn has_class(
    mut caller: Caller<'_, WasmStore>,
    descriptor_i32: i32,
    class_name: Option<String>,
) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;
    let class_name = class_name.context("class_name is required")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let has_class = element
            .has_class(wasm_store, &class_name)
            .unwrap_or_default();

        Ok(if has_class { 1 } else { 0 })
    })
}

#[aidoku_wasm_function]
pub fn has_attr(
    mut caller: Caller<'_, WasmStore>,
    descriptor_i32: i32,
    attr_name: Option<String>,
) -> Result<i32> {
    let descriptor: usize = descriptor_i32.try_into().context("invalid descriptor")?;
    let attr_name = attr_name.context("attr_name is required")?;

    with_single_element(&mut caller, descriptor, |wasm_store, element| {
        let has_attr = element.has_attr(wasm_store, &attr_name).unwrap_or_default();

        Ok(if has_attr { 1 } else { 0 })
    })
}
