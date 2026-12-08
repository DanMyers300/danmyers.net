//! Renders face labels into textures with a 2D canvas.

use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, Document, HtmlCanvasElement, WebGl2RenderingContext as GL, WebGlTexture};

const SIZE: u32 = 512;

fn fit(ctx: &CanvasRenderingContext2d, text: &str, weight: u32, mut px: f64, max_w: f64) -> Result<(), JsValue> {
    loop {
        ctx.set_font(&format!("{weight} {px}px system-ui, -apple-system, 'Segoe UI', sans-serif"));
        if ctx.measure_text(text)?.width() <= max_w || px <= 12.0 {
            return Ok(());
        }
        px -= 2.0;
    }
}

pub fn label_texture(gl: &GL, doc: &Document, title: &str, sub: &str) -> Result<WebGlTexture, JsValue> {
    let c: HtmlCanvasElement = doc.create_element("canvas")?.dyn_into()?;
    c.set_width(SIZE);
    c.set_height(SIZE);
    let ctx: CanvasRenderingContext2d = c.get_context("2d")?.ok_or("no 2d context")?.dyn_into()?;
    let mid = SIZE as f64 / 2.0;

    ctx.set_text_align("center");
    ctx.set_text_baseline("middle");
    ctx.set_shadow_color("rgba(175, 155, 255, 0.95)");
    ctx.set_shadow_blur(28.0);

    ctx.set_fill_style_str("#f5f2ff");
    fit(&ctx, title, 800, 150.0, 430.0)?;
    ctx.fill_text(title, mid, 222.0)?;

    ctx.set_fill_style_str("rgba(210, 200, 255, 0.85)");
    ctx.fill_rect(mid - 110.0, 298.0, 220.0, 3.0);

    ctx.set_fill_style_str("rgba(225, 218, 255, 0.9)");
    fit(&ctx, sub, 600, 36.0, 440.0)?;
    ctx.fill_text(sub, mid, 348.0)?;

    let tex = gl.create_texture().ok_or("create_texture failed")?;
    gl.bind_texture(GL::TEXTURE_2D, Some(&tex));
    gl.pixel_storei(GL::UNPACK_FLIP_Y_WEBGL, 1);
    gl.pixel_storei(GL::UNPACK_PREMULTIPLY_ALPHA_WEBGL, 1);
    gl.tex_image_2d_with_u32_and_u32_and_html_canvas_element(
        GL::TEXTURE_2D, 0, GL::RGBA as i32, GL::RGBA, GL::UNSIGNED_BYTE, &c,
    )?;
    gl.generate_mipmap(GL::TEXTURE_2D);
    gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_MIN_FILTER, GL::LINEAR_MIPMAP_LINEAR as i32);
    gl.tex_parameteri(GL::TEXTURE_2D, GL::TEXTURE_MAG_FILTER, GL::LINEAR as i32);
    Ok(tex)
}
