#![allow(clippy::too_many_arguments)]

use aidoku::canvas::{Angle, FontWeight, PathOp};
use anyhow::{bail, Context, Result};
use font_kit::properties::{Properties, Weight};
use futures::executor;
use image::{codecs::png::PngEncoder, ColorType, ImageEncoder};
use raqote::{DrawOptions, LineCap, LineJoin, Point, Source, Transform, Vector};
use wasm_shared::get_memory;
use wasmi::{Caller, Linker};

use crate::source::{
    next_reader::read_next,
    wasm_store::{Canvas, ImageData, Value, WasmStore},
};
use wasm_macros::{aidoku_wasm_function, register_wasm_function};

pub fn register_canvas_imports(linker: &mut Linker<WasmStore>) -> Result<()> {
    register_wasm_function!(linker, "canvas", "new_context", new_context)?;
    register_wasm_function!(linker, "canvas", "set_transform", set_transform)?;

    register_wasm_function!(linker, "canvas", "draw_image", draw_image)?;
    register_wasm_function!(linker, "canvas", "copy_image", copy_image)?;
    register_wasm_function!(linker, "canvas", "fill", fill)?;
    register_wasm_function!(linker, "canvas", "stroke", stroke)?;
    register_wasm_function!(linker, "canvas", "draw_text", draw_text)?;

    register_wasm_function!(linker, "canvas", "new_font", new_font)?;
    register_wasm_function!(linker, "canvas", "system_font", system_font)?;
    register_wasm_function!(linker, "canvas", "load_font", load_font)?;

    register_wasm_function!(linker, "canvas", "new_image", new_image)?;
    register_wasm_function!(linker, "canvas", "get_image", get_image)?;
    register_wasm_function!(linker, "canvas", "get_image_data", get_image_data)?;
    register_wasm_function!(linker, "canvas", "get_image_width", get_image_width)?;
    register_wasm_function!(linker, "canvas", "get_image_height", get_image_height)?;

    Ok(())
}

enum ResultContext {
    Success,
    InvalidContext,
    InvalidImagePointer,
    InvalidPath,
    InvalidStyle,
    InvalidString,
    InvalidFont,
    InvalidData,
    FontLoadFailed,
}
impl From<ResultContext> for i32 {
    fn from(result: ResultContext) -> i32 {
        match result {
            ResultContext::Success => 0,
            ResultContext::InvalidContext => -1,
            ResultContext::InvalidImagePointer => -2,
            ResultContext::InvalidPath => -7,
            ResultContext::InvalidStyle => -8,
            ResultContext::InvalidString => -9,
            ResultContext::InvalidFont => -10,
            ResultContext::InvalidData => -11,
            ResultContext::FontLoadFailed => -12,
        }
    }
}

#[aidoku_wasm_function]
fn new_context(mut caller: Caller<'_, WasmStore>, width: f32, height: f32) -> Result<i32> {
    let store = caller.data_mut();
    if width <= 0.0 || height <= 0.0 {
        bail!("Invalid bougus")
    }

    Ok(store.create_canvas(width, height) as i32)
}

#[aidoku_wasm_function]
fn set_transform(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    translate_x: f32,
    translate_y: f32,
    scale_x: f32,
    scale_y: f32,
    rotate: f32,
) -> Result<i32> {
    let store = caller.data_mut();
    let Some(canvas) = store.get_mut_canvas(ctx_id as usize) else {
        return Ok(ResultContext::InvalidContext.into());
    };

    canvas.0.set_transform(
        &Transform::translation(translate_x, translate_y)
            .then_scale(scale_x, scale_y)
            .then_rotate(Angle { radians: rotate }),
    );

    Ok(ResultContext::Success.into())
}
#[aidoku_wasm_function]
fn draw_image(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    img_id: i32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) -> Result<i32> {
    let store = caller.data_mut();
    if store.get_image(img_id as usize).is_none() {
        return Ok(ResultContext::InvalidImagePointer.into());
    }
    let Some((canvas, image)) = store.get_mut_canvas_with_image(ctx_id as usize, img_id as usize)
    else {
        return Ok(ResultContext::InvalidContext.into());
    };

    draw_image_into(canvas, image, x, y, width, height);

    Ok(ResultContext::Success.into())
}

fn draw_image_into(
    canvas: &mut Canvas,
    image: &ImageData,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
) {
    let rq_img = raqote::Image {
        width: image.width,
        height: image.height,
        data: &image.data,
    };
    canvas
        .0
        .draw_image_with_size_at(width, height, x, y, &rq_img, &raqote::DrawOptions::new());
}

#[aidoku_wasm_function]
fn copy_image(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    img_id: i32,
    src_x: f32,
    src_y: f32,
    src_width: f32,
    src_height: f32,
    dst_x: f32,
    dst_y: f32,
    dst_width: f32,
    dst_height: f32,
) -> Result<i32> {
    let store = caller.data_mut();
    if store.get_image(img_id as usize).is_none() {
        return Ok(ResultContext::InvalidImagePointer.into());
    }
    let Some((canvas, image)) = store.get_mut_canvas_with_image(ctx_id as usize, img_id as usize)
    else {
        return Ok(ResultContext::InvalidContext.into());
    };

    copy_image_region(
        canvas,
        image,
        ImageRect {
            x: src_x,
            y: src_y,
            width: src_width,
            height: src_height,
        },
        ImageRect {
            x: dst_x,
            y: dst_y,
            width: dst_width,
            height: dst_height,
        },
    );

    Ok(ResultContext::Success.into())
}

#[derive(Clone, Copy)]
struct ImageRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

fn copy_image_region(canvas: &mut Canvas, image: &ImageData, src: ImageRect, dst: ImageRect) {
    let rq_img = raqote::Image {
        width: image.width,
        height: image.height,
        data: &image.data,
    };

    let scale_x = dst.width / src.width;
    let scale_y = dst.height / src.height;

    let mut clip_path = raqote::PathBuilder::new();
    clip_path.rect(dst.x, dst.y, dst.width, dst.height);
    let clip_path = clip_path.finish();

    canvas.0.push_clip(&clip_path);

    let transform = raqote::Transform::translation(-src.x, -src.y)
        .then_scale(scale_x, scale_y)
        .then_translate(Vector::new(dst.x, dst.y));

    canvas.0.set_transform(&transform);

    canvas
        .0
        .draw_image_at(0.0, 0.0, &rq_img, &raqote::DrawOptions::new());

    canvas.0.set_transform(&raqote::Transform::default());
    canvas.0.pop_clip();
}

fn path_to_raqote_path(path: aidoku::canvas::Path) -> raqote::Path {
    let mut result = raqote::PathBuilder::new();
    for op in path.ops.iter() {
        match op {
            PathOp::MoveTo(point) => result.move_to(point.x, point.y),
            PathOp::LineTo(point) => result.line_to(point.x, point.y),
            PathOp::QuadTo(to, control) => result.quad_to(control.x, control.y, to.x, to.y),
            PathOp::CubicTo(to, c1, c2) => result.cubic_to(c1.x, c1.y, c2.x, c2.y, to.x, to.y),
            PathOp::Arc(to, radius, start, sweep) => {
                result.arc(to.x, to.y, *radius, *start, *sweep)
            }
            PathOp::Close => result.close(),
        }
    }
    result.finish()
}
#[aidoku_wasm_function]
fn fill(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    path_ptr: i32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Result<i32> {
    let memory = {
        let Some(memory) = get_memory(&mut caller) else {
            eprintln!("get memory failed");

            return Ok(-1);
        };
        memory
    };
    let path = {
        let Some(path) = read_next::<aidoku::canvas::Path>(&memory, &caller, path_ptr).ok() else {
            return Ok(ResultContext::InvalidPath.into());
        };
        path
    };

    let store = caller.data_mut();
    let Some(canvas) = &mut store.get_mut_canvas(ctx_id as usize) else {
        return Ok(ResultContext::InvalidContext.into());
    };
    let final_path = path_to_raqote_path(path);
    canvas.0.fill(
        &final_path,
        &Source::Solid(raqote::SolidSource {
            r: r as u8,
            g: g as u8,
            b: b as u8,
            a: (a * 255.0) as u8,
        }),
        &DrawOptions::default(),
    );

    Ok(ResultContext::Success.into())
}
#[aidoku_wasm_function]
fn stroke(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    path_ptr: i32,
    style_ptr: i32,
) -> Result<i32> {
    let memory = {
        let Some(memory) = get_memory(&mut caller) else {
            eprintln!("get memory failed");

            return Ok(-1);
        };
        memory
    };
    let path = {
        let Some(path) = read_next::<aidoku::canvas::Path>(&memory, &caller, path_ptr).ok() else {
            return Ok(ResultContext::InvalidPath.into());
        };
        path
    };
    let style = {
        let Some(style) =
            read_next::<aidoku::canvas::StrokeStyle>(&memory, &caller, style_ptr).ok()
        else {
            return Ok(ResultContext::InvalidStyle.into());
        };
        style
    };

    let store = caller.data_mut();
    let Some(canvas) = &mut store.get_mut_canvas(ctx_id as usize) else {
        return Ok(ResultContext::InvalidContext.into());
    };

    let final_path = path_to_raqote_path(path);

    canvas.0.stroke(
        &final_path,
        &Source::Solid(raqote::SolidSource {
            r: style.color.red as u8,
            g: style.color.green as u8,
            b: style.color.blue as u8,
            a: (style.color.alpha * 255.0) as u8,
        }),
        &raqote::StrokeStyle {
            width: style.width,
            cap: match style.cap {
                aidoku::canvas::LineCap::Butt => LineCap::Butt,
                aidoku::canvas::LineCap::Round => LineCap::Round,
                aidoku::canvas::LineCap::Square => LineCap::Square,
            },
            join: match style.join {
                aidoku::canvas::LineJoin::Miter => LineJoin::Miter,
                aidoku::canvas::LineJoin::Round => LineJoin::Round,
                aidoku::canvas::LineJoin::Bevel => LineJoin::Bevel,
            },
            miter_limit: style.miter_limit,
            dash_array: style.dash_array,
            dash_offset: style.dash_offset,
        },
        &DrawOptions::default(),
    );

    Ok(ResultContext::Success.into())
}
#[aidoku_wasm_function]
fn draw_text(
    mut caller: Caller<'_, WasmStore>,
    ctx_id: i32,
    text: Option<String>,
    size: f32,
    x: f32,
    y: f32,
    font_id: i32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Result<i32> {
    let Some(text) = text else {
        return Ok(ResultContext::InvalidString.into());
    };

    let store = caller.data_mut();
    let Some(font) = store.get_font(font_id as usize) else {
        return Ok(ResultContext::InvalidFont.into());
    };
    let Some(canvas) = &mut store.get_mut_canvas(ctx_id as usize) else {
        return Ok(ResultContext::InvalidContext.into());
    };

    canvas.0.draw_text(
        &font,
        size,
        &text,
        Point::new(x, y),
        &Source::Solid(raqote::SolidSource {
            r: r as u8,
            g: g as u8,
            b: b as u8,
            a: (a * 255.0) as u8,
        }),
        &DrawOptions::default(),
    );

    Ok(ResultContext::Success.into())
}

#[aidoku_wasm_function]
fn new_font(mut caller: Caller<'_, WasmStore>, name: Option<String>) -> Result<i32> {
    let store = caller.data_mut();
    let Some(name) = name else {
        return Ok(ResultContext::InvalidString.into());
    };

    Ok(store
        .create_font(name, None)
        .map(|v| v as i32)
        .unwrap_or(ResultContext::InvalidFont.into()))
}
#[aidoku_wasm_function]
fn system_font(mut caller: Caller<'_, WasmStore>, size: i32) -> Result<i32> {
    let store = caller.data_mut();

    let weight = match aidoku::canvas::FontWeight::from(size as u8) {
        FontWeight::UltraLight => Weight::EXTRA_LIGHT,
        FontWeight::Thin => Weight::THIN,
        FontWeight::Light => Weight::LIGHT,
        FontWeight::Regular => Weight::NORMAL,
        FontWeight::Medium => Weight::MEDIUM,
        FontWeight::Semibold => Weight::SEMIBOLD,
        FontWeight::Bold => Weight::BOLD,
        FontWeight::Heavy => Weight::EXTRA_BOLD,
        FontWeight::Black => Weight::BLACK,
    };

    Ok(store
        .create_font(
            "sans-serif".to_string(),
            Some(Properties::new().weight(weight)),
        )
        .map(|v| v as i32)
        .unwrap_or(ResultContext::InvalidFont.into()))
}
#[aidoku_wasm_function]
fn load_font(mut caller: Caller<'_, WasmStore>, url: Option<String>) -> Result<i32> {
    let Some(url) = url else {
        return Ok(ResultContext::InvalidPath.into());
    };

    let bytes = match executor::block_on(async {
        let client = crate::tls::shared_client(std::time::Duration::from_secs(30), None, None)?;
        let response = client.get(&url).send().await?.error_for_status()?;
        let bytes = response.bytes().await?.to_vec();
        Ok::<Vec<u8>, reqwest::Error>(bytes)
    }) {
        Ok(b) => b,
        Err(_) => return Ok(ResultContext::FontLoadFailed.into()),
    };

    let store = caller.data_mut();
    Ok(store.set_font_online(&bytes) as i32)
}

#[aidoku_wasm_function]
fn new_image(mut caller: Caller<'_, WasmStore>, bytes: Option<Vec<u8>>) -> Result<i32> {
    let store = caller.data_mut();

    let Some(bytes) = bytes else {
        return Ok(ResultContext::InvalidData.into());
    };

    Ok(store
        .create_image(&bytes)
        .map(|v| v as i32)
        .unwrap_or(ResultContext::InvalidData.into()))
}
#[aidoku_wasm_function]
fn get_image(mut caller: Caller<'_, WasmStore>, ctx_id: i32) -> Result<i32> {
    let store = caller.data_mut();
    let Some(canvas) = &mut store.get_mut_canvas(ctx_id as usize) else {
        return Ok(ResultContext::InvalidContext.into());
    };

    let data = canvas.0.get_data();
    let data_vec = data.to_vec();
    let image = crate::source::wasm_store::ImageData {
        raw_byte_len: data_vec.len() * 4,
        data: data_vec,
        width: canvas.0.width(),
        height: canvas.0.height(),
    };

    Ok(store.set_image_data(image) as i32)
}
#[aidoku_wasm_function]
fn get_image_data(mut caller: Caller<'_, WasmStore>, img_id: i32) -> Result<i32> {
    let store = caller.data_mut();
    let Some(image) = store.get_image(img_id as usize) else {
        return Ok(ResultContext::InvalidImagePointer.into());
    };

    let width = image.width as u32;
    let height = image.height as u32;

    let png_data = if width == 0 && height == 0 {
        let mut raw: Vec<u8> = image.data.iter().flat_map(|&b| b.to_le_bytes()).collect();
        raw.truncate(image.raw_byte_len);
        raw
    } else {
        let mut rgba_pixels: Vec<u8> = Vec::with_capacity((width * height * 4) as usize);

        for px in &image.data {
            let a = ((px >> 24) & 0xFF) as u8;
            let r = ((px >> 16) & 0xFF) as u8;
            let g = ((px >> 8) & 0xFF) as u8;
            let b = (px & 0xFF) as u8;

            rgba_pixels.extend_from_slice(&[r, g, b, a]);
        }

        let mut png_data: Vec<u8> = Vec::<u8>::new();
        let encoder = PngEncoder::new(&mut png_data);

        encoder
            .write_image(&rgba_pixels, width, height, ColorType::Rgba8.into())
            .context("PNG encode failed")?;

        png_data
    };

    Ok(store.store_std_value(Value::Vec(png_data).into()) as i32)
}
#[aidoku_wasm_function]
fn get_image_width(mut caller: Caller<'_, WasmStore>, img_id: i32) -> Result<f32> {
    let store = caller.data_mut();
    let Some(image) = store.get_image(img_id as usize) else {
        return Ok(-2.0);
    };

    Ok(image.width as f32)
}

#[aidoku_wasm_function]
fn get_image_height(mut caller: Caller<'_, WasmStore>, img_id: i32) -> Result<f32> {
    let store = caller.data_mut();
    let Some(image) = store.get_image(img_id as usize) else {
        return Ok(-2.0);
    };

    Ok(image.height as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_and_copy_image_render_without_cloning_pixels() {
        let mut canvas = Canvas(raqote::DrawTarget::new(2, 2));
        let image = ImageData {
            data: vec![0xffff0000],
            width: 1,
            height: 1,
            raw_byte_len: 4,
        };

        draw_image_into(&mut canvas, &image, 0.0, 0.0, 1.0, 1.0);
        copy_image_region(
            &mut canvas,
            &image,
            ImageRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            ImageRect {
                x: 1.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        );

        let data = canvas.0.get_data();
        assert_eq!(&data[..2], &[0xffff0000, 0xffff0000]);
    }
}
