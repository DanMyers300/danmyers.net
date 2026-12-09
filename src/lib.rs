//! danmyers.net: a single translucent, spinning cube menu in the spirit of a console boot screen.
//! Drag to spin it, click (tap) a labelled face to open its panel on this page.
//! Arrow keys roll to a face, Enter opens it.

mod audio;
mod gl;
mod text;

use std::{cell::RefCell, f32::consts::FRAC_PI_2, rc::Rc};

use glam::{Mat4, Quat, Vec3, Vec4};
use wasm_bindgen::{prelude::*, JsCast};
use web_sys::{
    Document, HtmlCanvasElement, HtmlElement, KeyboardEvent, PointerEvent,
    WebGl2RenderingContext as GL, WebGlProgram, WebGlTexture, WebGlVertexArrayObject,
};

/// Faces: 0 = top (+Y), 1 = right (+X), 2 = bottom (-Y), 3 = left (-X), 4 = front (+Z), 5 = back (-Z).
/// A labelled face that opens an overlay panel (the `<section>` with this `id`) on the same page.
struct Panel {
    face: usize,
    id: &'static str,
    title: &'static str,
    sub: &'static str,
}

/// The faces with links; the rest are blank. The first is the default for Enter.
const PANELS: [Panel; 5] = [
    Panel { face: 4, id: "profile", title: "Profile", sub: "Dan Myers" },
    Panel { face: 1, id: "resume", title: "Resume", sub: "Experience & skills" },
    Panel { face: 3, id: "contact", title: "Contact", sub: "Get in touch" },
    Panel { face: 0, id: "projects", title: "Projects", sub: "Things I've built" },
    Panel { face: 2, id: "site", title: "This site", sub: "How it works" },
];

/// The back face is the easter egg: clicking it cycles the scene through these color themes
/// (name, hue rotation in degrees from the original violet).
const SECRET_FACE: usize = 5;
const THEMES: [(&str, f32); 6] = [
    ("Violet", 0.0),
    ("Ocean", -60.0),
    ("Mint", -110.0),
    ("Gold", 160.0),
    ("Ember", 120.0),
    ("Rose", 70.0),
];
const THEME_KEY: &str = "cube-theme";
const TOAST_SECS: f64 = 2.6;

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn panel_on(face: usize) -> Option<usize> {
    PANELS.iter().position(|p| p.face == face)
}
const FACE_NORMALS: [Vec3; 6] = [Vec3::Y, Vec3::X, Vec3::NEG_Y, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z];

/// Half the cube's edge length.
const EXTENT: f32 = 1.2;
/// Corner/edge rounding radius.
const RADIUS: f32 = 0.34;
const IDLE_SECS: f64 = 12.0;
const OPEN_SECS: f32 = 0.6;
/// Radians of rotation per pixel dragged.
const DRAG_SPEED: f32 = 0.008;
/// Pointer travel (px) below which a press counts as a click, not a drag.
const CLICK_SLOP: f32 = 6.0;

/// Rotation that turns `face` straight toward the viewer.
fn face_quat(face: usize) -> Quat {
    match face {
        0 => Quat::from_rotation_x(FRAC_PI_2),
        1 => Quat::from_rotation_y(-FRAC_PI_2),
        2 => Quat::from_rotation_x(-FRAC_PI_2),
        3 => Quat::from_rotation_y(FRAC_PI_2),
        5 => Quat::from_rotation_y(std::f32::consts::PI),
        _ => Quat::IDENTITY,
    }
}

/// The "up" direction for a label on a face (normal `n`, centered at `center`), chosen so the
/// text reads upright on screen however the cube is turned.
fn label_up(n: Vec3, center: Vec3, eye: Vec3, vp: &Mat4) -> Vec3 {
    let ray = center - eye;
    let screen = |p: Vec3| vp.project_point3(p);
    let c = screen(center);
    // The in-face direction that lands along a screen axis: where the face plane meets the
    // plane through the eye, the center and that camera axis.
    let along = |axis: Vec3, pick: fn(Vec3) -> f32| {
        let d = n.cross(ray.cross(axis)).normalize_or_zero();
        if pick(screen(center + d * 0.01) - c) >= 0.0 { d } else { -d }
    };
    let up = along(Vec3::Y, |v| v.y);
    let right = along(Vec3::X, |v| v.x);

    // On steep faces those two aren't perpendicular, so split the difference:
    // average the angle of "up" with the angle of "right" turned a quarter.
    let (e1, e2) = n.any_orthonormal_pair();
    let angle = |v: Vec3| v.dot(e2).atan2(v.dot(e1));
    let a_up = angle(up);
    let a_from_right = angle(n.cross(right));
    let mut diff = a_from_right - a_up;
    diff = (diff + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    let a = a_up + 0.5 * diff;
    e1 * a.cos() + e2 * a.sin()
}

/// OpenGL-style right-handed perspective projection.
fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov_y / 2.0).tan();
    let nf = 1.0 / (near - far);
    Mat4::from_cols(
        Vec4::new(f / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, f, 0.0, 0.0),
        Vec4::new(0.0, 0.0, (far + near) * nf, -1.0),
        Vec4::new(0.0, 0.0, 2.0 * far * near * nf, 0.0),
    )
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The world-space angular velocity the cube settles into when left alone.
fn idle_spin() -> Vec3 {
    Vec3::new(0.35, 1.0, 0.2).normalize() * 0.5
}

struct Renderer {
    bg: WebGlProgram,
    particles: WebGlProgram,
    cube: WebGlProgram,
    label_prog: WebGlProgram,
    quad_vao: WebGlVertexArrayObject,
    bg_vao: WebGlVertexArrayObject,
    particle_vao: WebGlVertexArrayObject,
    particle_count: i32,
    /// (face, label texture) for each labelled face.
    labels: Vec<(usize, WebGlTexture)>,
}

impl Renderer {
    fn new(gl: &GL, doc: &Document) -> Result<Self, JsValue> {
        let rnd = || js_sys::Math::random() as f32;

        let (quad_vao, _) = gl::vao(gl, &gl::QUAD, &[(0, 2), (1, 2)])?;
        let (bg_vao, _) = gl::vao(gl, &[-1., -1., 3., -1., -1., 3.], &[(0, 2)])?;

        let mut seeds = Vec::new();
        for _ in 0..260 {
            seeds.extend_from_slice(&[rnd() * 24.0 - 12.0, rnd() * 20.0 - 10.0, -14.0 + rnd() * 15.0, rnd()]);
        }
        let (particle_vao, particle_count) = gl::vao(gl, &seeds, &[(0, 4)])?;

        let mut labels = PANELS
            .iter()
            .map(|p| Ok((p.face, text::label_texture(gl, doc, p.title, p.sub)?)))
            .collect::<Result<Vec<_>, JsValue>>()?;
        labels.push((SECRET_FACE, text::label_texture(gl, doc, "?", "you found it")?));

        Ok(Self {
            bg: gl::program(gl, gl::BG_VS, gl::BG_FS)?,
            particles: gl::program(gl, gl::PARTICLE_VS, gl::PARTICLE_FS)?,
            cube: gl::program(gl, gl::BG_VS, gl::CUBE_FS)?,
            label_prog: gl::program(gl, gl::LABEL_VS, gl::LABEL_FS)?,
            quad_vao,
            bg_vao,
            particle_vao,
            particle_count,
            labels,
        })
    }
}

struct Drag {
    id: i32,
    last: (f32, f32),
    travel: f32,
    moved_at: f64,
}

struct App {
    canvas: HtmlCanvasElement,
    gl: GL,
    r: Renderer,
    body: HtmlElement,
    audio: audio::Audio,

    orient: Quat,
    /// World-space angular velocity (axis * rad/s) used when not snapping or dragging.
    spin: Vec3,
    /// Face the cube is rolling to (keyboard or click).
    snap: Option<usize>,
    hover: Option<usize>,
    drag: Option<Drag>,
    face_glow: [f32; 6],
    /// Zoom-in progress toward a panel, 0..=1.
    open_t: f32,
    /// The panel being zoomed into or shown; `None` while zooming back out.
    opening: Option<usize>,
    /// The panel's overlay is showing.
    shown: bool,
    /// (section, close button) per panel.
    panels: Vec<(HtmlElement, HtmlElement)>,
    /// Current color theme (index into `THEMES`) and the hue being eased toward it, in radians.
    theme: usize,
    hue: f32,
    toast: HtmlElement,
    toast_until: f64,
    time: f64,
    last_input: f64,
    /// Inverse view-projection of the last frame, for picking.
    inv_vp: Mat4,
    scale: f32,
}

impl App {
    fn touch(&mut self) {
        self.last_input = self.time;
    }

    /// Roll the cube so `face` faces the viewer.
    fn snap_to(&mut self, face: usize) {
        self.touch();
        if self.opening.is_some() || self.snap == Some(face) {
            return;
        }
        self.snap = Some(face);
        self.audio.blip();
    }

    /// Zoom into a panel's face, then show its overlay.
    fn open(&mut self, panel: usize) {
        if self.opening.is_some() {
            return;
        }
        self.touch();
        self.snap = Some(PANELS[panel].face);
        self.opening = Some(panel);
        self.audio.confirm();
        let _ = self.body.class_list().add_1("leaving");
    }

    fn show(&mut self, panel: usize) {
        self.shown = true;
        let (section, close) = &self.panels[panel];
        section.set_hidden(false);
        let _ = close.focus();
    }

    /// The easter egg: switch to the next color theme and say so.
    fn next_theme(&mut self) {
        self.touch();
        self.snap = Some(SECRET_FACE);
        self.theme = (self.theme + 1) % THEMES.len();
        if let Some(s) = storage() {
            let _ = s.set_item(THEME_KEY, &self.theme.to_string());
        }
        self.audio.confirm();
        self.toast.set_text_content(Some(&format!("You found the secret side \u{b7} {} theme", THEMES[self.theme].0)));
        let _ = self.toast.class_list().add_1("show");
        self.toast_until = self.time + TOAST_SECS;
    }

    /// Hide the open panel and zoom back out to the cube.
    fn close(&mut self) {
        let Some(panel) = self.opening.take() else { return };
        self.touch();
        self.shown = false;
        self.panels[panel].0.set_hidden(true);
        let _ = self.body.class_list().remove_1("leaving");
    }

    /// Which face is under the given client pixel, if any.
    fn pick(&self, x: f32, y: f32) -> Option<usize> {
        let (w, h) = (self.canvas.client_width() as f32, self.canvas.client_height() as f32);
        let ndc = (2.0 * x / w - 1.0, 1.0 - 2.0 * y / h);
        let near = self.inv_vp.project_point3(Vec3::new(ndc.0, ndc.1, -1.0));
        let far = self.inv_vp.project_point3(Vec3::new(ndc.0, ndc.1, 1.0));
        // Into cube space.
        let inv = self.orient.inverse();
        let o = inv * (near / self.scale);
        let d = inv * ((far - near) / self.scale);

        let (mut t_enter, mut t_exit, mut axis) = (f32::NEG_INFINITY, f32::INFINITY, 0);
        for k in 0..3 {
            if d[k].abs() < 1e-8 {
                if o[k].abs() > EXTENT {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-EXTENT - o[k]) / d[k], (EXTENT - o[k]) / d[k]);
            let (lo, hi) = (a.min(b), a.max(b));
            if lo > t_enter {
                t_enter = lo;
                axis = k;
            }
            t_exit = t_exit.min(hi);
        }
        if t_enter > t_exit || t_exit < 0.0 {
            return None;
        }
        let mut n = Vec3::ZERO;
        n[axis] = -d[axis].signum();
        FACE_NORMALS.iter().position(|f| f.dot(n) > 0.5)
    }

    fn update_cursor(&self) {
        let cursor = if self.drag.as_ref().is_some_and(|d| d.travel > CLICK_SLOP) {
            "grabbing"
        } else if self.hover.is_some_and(|f| f == SECRET_FACE || panel_on(f).is_some()) {
            "pointer"
        } else if self.hover.is_some() {
            "grab"
        } else {
            "default"
        };
        let _ = self.canvas.style().set_property("cursor", cursor);
    }

    fn update(&mut self, dt: f32) {
        // Ease the hue toward the theme's, the short way round.
        let target = THEMES[self.theme].1.to_radians();
        let d = (target - self.hue + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        self.hue += d * (1.0 - (-dt * 4.0).exp());
        if self.toast_until > 0.0 && self.time > self.toast_until {
            self.toast_until = 0.0;
            let _ = self.toast.class_list().remove_1("show");
        }

        let step = dt / OPEN_SECS;
        self.open_t = (self.open_t + if self.opening.is_some() { step } else { -step }).clamp(0.0, 1.0);
        if let Some(panel) = self.opening {
            if self.open_t >= 1.0 && !self.shown {
                self.show(panel);
            }
        } else if self.snap.is_some() && self.drag.is_none() && self.time - self.last_input > IDLE_SECS {
            // Left alone for a while: let go and drift back into the idle spin.
            self.snap = None;
            self.spin = Vec3::ZERO;
        }

        if self.drag.is_some() {
            // The pointer handlers rotate the cube directly.
        } else if let Some(face) = self.snap {
            let k = 1.0 - (-dt * 7.0).exp();
            self.orient = self.orient.slerp(face_quat(face), k).normalize();
            self.spin = Vec3::ZERO;
        } else {
            // Fling inertia easing back to the idle spin.
            let k = 1.0 - (-dt * 1.5).exp();
            self.spin += (idle_spin() - self.spin) * k;
            self.orient = (Quat::from_scaled_axis(self.spin * dt) * self.orient).normalize();
        }

        let k = 1.0 - (-dt * 10.0).exp();
        let lit = self.snap.or(self.hover);
        for (i, g) in self.face_glow.iter_mut().enumerate() {
            let target = match (lit == Some(i), self.hover == Some(i)) {
                (true, true) => 1.0,
                (true, false) | (false, true) => 0.75,
                _ => 0.0,
            };
            *g += (target - *g) * k;
        }
    }

    fn render(&mut self) {
        let t = self.time as f32;

        // Keep the drawing buffer matched to the display size.
        let dpr = web_sys::window().unwrap().device_pixel_ratio().min(2.0);
        let (w, h) = (
            (self.canvas.client_width() as f64 * dpr) as u32,
            (self.canvas.client_height() as f64 * dpr) as u32,
        );
        if w == 0 || h == 0 {
            return;
        }
        if self.canvas.width() != w || self.canvas.height() != h {
            self.canvas.set_width(w);
            self.canvas.set_height(h);
        }
        let aspect = w as f32 / h as f32;

        // Back the camera off on narrow screens so the cube fits.
        let dist = 7.2 * (1.0f32).max(0.85 / aspect);
        let eye = Vec3::new(0.0, 0.0, dist);
        let vp = perspective(38f32.to_radians(), aspect, 0.1, 100.0) * Mat4::from_translation(-eye);
        self.inv_vp = vp.inverse();

        let open_t = ease_in_out(self.open_t);
        let breathe = 1.0 + 0.015 * (t * 1.4).sin();
        self.scale = breathe * (1.0 + 1.4 * open_t);
        let model = Mat4::from_scale(Vec3::splat(self.scale)) * Mat4::from_quat(self.orient);

        let gl = &self.gl;
        let r = &self.r;
        gl.viewport(0, 0, w as i32, h as i32);
        gl.disable(GL::DEPTH_TEST);
        gl.disable(GL::CULL_FACE);
        gl.disable(GL::BLEND);

        // Background.
        gl.use_program(Some(&r.bg));
        gl.uniform1f(gl.get_uniform_location(&r.bg, "u_aspect").as_ref(), aspect);
        gl.uniform1f(gl.get_uniform_location(&r.bg, "u_time").as_ref(), t);
        gl.uniform1f(gl.get_uniform_location(&r.bg, "u_hue").as_ref(), self.hue);
        gl.bind_vertex_array(Some(&r.bg_vao));
        gl.draw_arrays(GL::TRIANGLES, 0, 3);

        // Floating motes.
        gl.enable(GL::BLEND);
        gl.blend_func(GL::SRC_ALPHA, GL::ONE);
        gl.use_program(Some(&r.particles));
        gl.uniform_matrix4fv_with_f32_array(gl.get_uniform_location(&r.particles, "u_vp").as_ref(), false, &vp.to_cols_array());
        gl.uniform1f(gl.get_uniform_location(&r.particles, "u_time").as_ref(), t);
        gl.uniform1f(gl.get_uniform_location(&r.particles, "u_hue").as_ref(), self.hue);
        gl.uniform1f(gl.get_uniform_location(&r.particles, "u_px").as_ref(), h as f32 * 0.012);
        gl.bind_vertex_array(Some(&r.particle_vao));
        gl.draw_arrays(GL::POINTS, 0, r.particle_count);

        // The cube, raymarched in a full-screen pass.
        let g = self.face_glow;
        let inv_orient = self.orient.inverse();
        let light = inv_orient * Vec3::new(-0.45, 0.8, 0.55).normalize();
        let up = inv_orient * Vec3::Y;
        gl.blend_func(GL::SRC_ALPHA, GL::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(&r.cube));
        let u = |name: &str| gl.get_uniform_location(&r.cube, name);
        gl.uniform_matrix4fv_with_f32_array(u("u_inv_vp").as_ref(), false, &self.inv_vp.to_cols_array());
        gl.uniform_matrix4fv_with_f32_array(u("u_inv_model").as_ref(), false, &model.inverse().to_cols_array());
        gl.uniform2f(u("u_res").as_ref(), w as f32, h as f32);
        gl.uniform1f(u("u_extent").as_ref(), EXTENT);
        gl.uniform1f(u("u_radius").as_ref(), RADIUS);
        gl.uniform3f(u("u_light").as_ref(), light.x, light.y, light.z);
        gl.uniform3f(u("u_view_up").as_ref(), up.x, up.y, up.z);
        gl.uniform3f(u("u_glow_pos").as_ref(), g[1], g[0], g[4]);
        gl.uniform3f(u("u_glow_neg").as_ref(), g[3], g[2], g[5]);
        gl.uniform1f(u("u_time").as_ref(), t);
        gl.uniform1f(u("u_hue").as_ref(), self.hue);
        gl.bind_vertex_array(Some(&r.bg_vao));
        gl.draw_arrays(GL::TRIANGLES, 0, 3);
        gl.enable(GL::CULL_FACE);
        gl.cull_face(GL::BACK);

        // Labels on the panel faces (ones facing away are skipped).
        gl.blend_func(GL::ONE, GL::ONE_MINUS_SRC_ALPHA);
        gl.use_program(Some(&r.label_prog));
        let u_mvp = gl.get_uniform_location(&r.label_prog, "u_mvp");
        let u_alpha = gl.get_uniform_location(&r.label_prog, "u_alpha");
        gl.uniform1i(gl.get_uniform_location(&r.label_prog, "u_tex").as_ref(), 0);
        gl.uniform1f(gl.get_uniform_location(&r.label_prog, "u_hue").as_ref(), self.hue);
        gl.active_texture(GL::TEXTURE0);
        gl.bind_vertex_array(Some(&r.quad_vao));
        for &(face, ref tex) in &r.labels {
            let n = self.orient * FACE_NORMALS[face];
            if n.dot(eye - self.scale * EXTENT * n) <= 0.0 {
                continue;
            }
            let center = n * (EXTENT + 0.01) * self.scale;
            let up = label_up(n, center, eye, &vp);
            let basis = Mat4::from_cols(up.cross(n).extend(0.0), up.extend(0.0), n.extend(0.0), Vec4::W);
            let m = Mat4::from_translation(center)
                * basis
                * Mat4::from_scale(Vec3::splat((EXTENT - RADIUS) * 1.05 * self.scale));
            gl.uniform_matrix4fv_with_f32_array(u_mvp.as_ref(), false, &(vp * m).to_cols_array());
            gl.uniform1f(u_alpha.as_ref(), (0.7 + 0.3 * g[face]) * (1.0 - open_t));
            gl.bind_texture(GL::TEXTURE_2D, Some(tex));
            gl.draw_arrays(GL::TRIANGLES, 0, 6);
        }
    }
}

fn listen<E: JsCast>(target: &web_sys::EventTarget, kind: &str, mut f: impl FnMut(E) + 'static) -> Result<(), JsValue> {
    let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| f(e.unchecked_into()));
    target.add_event_listener_with_callback(kind, cb.as_ref().unchecked_ref())?;
    cb.forget();
    Ok(())
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let doc = window.document().ok_or("no document")?;
    let body = doc.body().ok_or("no body")?;

    let canvas: HtmlCanvasElement = doc.get_element_by_id("gl").ok_or("missing #gl canvas")?.dyn_into()?;
    // Per panel: its visually hidden link, its overlay section, and the section's close button.
    let mut links = Vec::new();
    let mut panels = Vec::new();
    for p in &PANELS {
        let el = |id: String| -> Result<HtmlElement, JsValue> {
            Ok(doc.get_element_by_id(&id).ok_or(format!("missing #{id}"))?.dyn_into()?)
        };
        let section = el(p.id.to_string())?;
        let close: HtmlElement = section.query_selector(".close")?.ok_or(format!("missing #{} .close", p.id))?.dyn_into()?;
        links.push(el(format!("{}-link", p.id))?);
        panels.push((section, close));
    }

    let opts = js_sys::Object::new();
    js_sys::Reflect::set(&opts, &"antialias".into(), &true.into())?;
    js_sys::Reflect::set(&opts, &"alpha".into(), &false.into())?;
    let gl: GL = canvas
        .get_context_with_context_options("webgl2", &opts)?
        .ok_or("WebGL2 is not available in this browser")?
        .dyn_into()?;

    let r = Renderer::new(&gl, &doc)?;
    let toast: HtmlElement = doc.get_element_by_id("toast").ok_or("missing #toast")?.dyn_into()?;
    let theme = storage()
        .and_then(|s| s.get_item(THEME_KEY).ok().flatten())
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&i| i < THEMES.len())
        .unwrap_or(0);

    let app = Rc::new(RefCell::new(App {
        canvas: canvas.clone(),
        gl,
        r,
        body: body.clone(),
        audio: audio::Audio::default(),
        orient: Quat::IDENTITY,
        spin: idle_spin(),
        snap: None,
        hover: None,
        drag: None,
        face_glow: [0.0; 6],
        open_t: 0.0,
        opening: None,
        shown: false,
        panels: panels.clone(),
        theme,
        hue: THEMES[theme].1.to_radians(),
        toast,
        toast_until: 0.0,
        time: 0.0,
        last_input: 0.0,
        inv_vp: Mat4::IDENTITY,
        scale: 1.0,
    }));

    // Dragging and clicking the cube.
    {
        let app = app.clone();
        listen(&canvas, "pointerdown", move |e: PointerEvent| {
            if !e.is_primary() {
                return;
            }
            let mut a = app.borrow_mut();
            a.audio.wake();
            a.touch();
            let (x, y) = (e.client_x() as f32, e.client_y() as f32);
            let _ = a.canvas.set_pointer_capture(e.pointer_id());
            a.drag = Some(Drag { id: e.pointer_id(), last: (x, y), travel: 0.0, moved_at: a.time });
            a.hover = a.pick(x, y);
        })?;
    }
    {
        let app = app.clone();
        listen(&canvas, "pointermove", move |e: PointerEvent| {
            let mut a = app.borrow_mut();
            let (x, y) = (e.client_x() as f32, e.client_y() as f32);
            let mut drag_moved = false;
            if let Some(drag) = a.drag.as_mut().filter(|d| d.id == e.pointer_id()) {
                let (dx, dy) = (x - drag.last.0, y - drag.last.1);
                drag.last = (x, y);
                drag.travel += dx.hypot(dy);
                if drag.travel > CLICK_SLOP && a.opening.is_none() {
                    // Rotate about screen axes: horizontal drag spins around Y, vertical around X.
                    let rot = Vec3::new(dy, dx, 0.0) * DRAG_SPEED;
                    a.orient = (Quat::from_scaled_axis(rot) * a.orient).normalize();
                    // Fling velocity, smoothed over the last few moves.
                    let per_sec = rot * 60.0;
                    a.spin = a.spin * 0.6 + per_sec * 0.4;
                    a.snap = None;
                    a.touch();
                    drag_moved = true;
                }
            } else if e.pointer_type() == "mouse" {
                a.hover = a.pick(x, y);
            }
            if drag_moved {
                let now = a.time;
                if let Some(d) = a.drag.as_mut() {
                    d.moved_at = now;
                }
            }
            a.update_cursor();
        })?;
    }
    {
        let app = app.clone();
        listen(&canvas, "pointerup", move |e: PointerEvent| {
            let mut a = app.borrow_mut();
            let Some(drag) = a.drag.take().filter(|d| d.id == e.pointer_id()) else { return };
            let (x, y) = (e.client_x() as f32, e.client_y() as f32);
            if a.time - drag.moved_at > 0.08 {
                // Held still before letting go: no fling.
                a.spin = Vec3::ZERO;
            }
            if drag.travel <= CLICK_SLOP {
                a.spin = Vec3::ZERO;
                if let Some(face) = a.pick(x, y) {
                    match panel_on(face) {
                        Some(panel) => a.open(panel),
                        None if face == SECRET_FACE => a.next_theme(),
                        None => a.snap_to(face),
                    }
                }
            }
            a.hover = if e.pointer_type() == "mouse" { a.pick(x, y) } else { None };
            a.update_cursor();
        })?;
    }
    {
        let app = app.clone();
        listen(&canvas, "pointercancel", move |_: PointerEvent| {
            let mut a = app.borrow_mut();
            a.drag = None;
            a.update_cursor();
        })?;
    }
    {
        let app = app.clone();
        listen(&canvas, "pointerleave", move |_: PointerEvent| {
            let mut a = app.borrow_mut();
            if a.drag.is_none() {
                a.hover = None;
                a.update_cursor();
            }
        })?;
    }

    // Keyboard: arrows roll to a face, Enter opens it, Escape closes the open panel.
    {
        let app = app.clone();
        listen(&window, "keydown", move |e: KeyboardEvent| {
            if e.ctrl_key() || e.meta_key() || e.alt_key() {
                return;
            }
            let mut a = app.borrow_mut();
            if a.opening.is_some() {
                // Leave other keys alone so the overlay's own controls work.
                if e.key() == "Escape" {
                    e.prevent_default();
                    a.close();
                }
                return;
            }
            let face = match e.key().as_str() {
                "ArrowUp" | "w" | "W" => 0,
                "ArrowRight" | "d" | "D" => 1,
                "ArrowDown" | "s" | "S" => 2,
                "ArrowLeft" | "a" | "A" => 3,
                "Enter" | " " => {
                    e.prevent_default();
                    a.audio.wake();
                    match a.snap {
                        Some(SECRET_FACE) => a.next_theme(),
                        Some(f) => match panel_on(f) {
                            Some(panel) => a.open(panel),
                            None => a.snap_to(PANELS[0].face),
                        },
                        None => a.snap_to(PANELS[0].face),
                    }
                    return;
                }
                "Escape" => {
                    a.snap = None;
                    a.spin = Vec3::ZERO;
                    return;
                }
                _ => return,
            };
            e.prevent_default();
            a.audio.wake();
            a.snap_to(face);
        })?;
    }

    for (i, (link, (section, close))) in links.iter().zip(&panels).enumerate() {
        // Tabbing onto a panel's hidden link rolls the cube to its face;
        // activating it opens the panel without leaving the page.
        {
            let app = app.clone();
            listen(link, "focus", move |_: web_sys::FocusEvent| app.borrow_mut().snap_to(PANELS[i].face))?;
        }
        {
            let app = app.clone();
            listen(link, "click", move |e: web_sys::MouseEvent| {
                e.prevent_default();
                let mut a = app.borrow_mut();
                a.audio.wake();
                a.open(i);
            })?;
        }
        // Closing: the close button, or a click on the backdrop around the card.
        {
            let app = app.clone();
            listen(close, "click", move |_: web_sys::MouseEvent| app.borrow_mut().close())?;
        }
        {
            let app = app.clone();
            let backdrop = JsValue::from(section.clone());
            listen(section, "click", move |e: web_sys::MouseEvent| {
                if e.target().is_some_and(|t| JsValue::from(t) == backdrop) {
                    app.borrow_mut().close();
                }
            })?;
        }
    }

    // Animation loop.
    let frame: Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>> = Rc::new(RefCell::new(None));
    let frame_handle = frame.clone();
    let mut last: Option<f64> = None;
    *frame.borrow_mut() = Some(Closure::new(move |now_ms: f64| {
        let now = now_ms / 1000.0;
        let dt = last.map_or(0.0, |l| (now - l).clamp(0.0, 0.1)) as f32;
        last = Some(now);
        {
            let mut a = app.borrow_mut();
            a.time += dt as f64;
            a.update(dt);
            a.render();
        }
        let w = web_sys::window().unwrap();
        let _ = w.request_animation_frame(frame_handle.borrow().as_ref().unwrap().as_ref().unchecked_ref());
    }));
    window.request_animation_frame(frame.borrow().as_ref().unwrap().as_ref().unchecked_ref())?;

    Ok(())
}
