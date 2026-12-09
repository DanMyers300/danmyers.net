//! Thin WebGL2 helpers and the GLSL shaders for the scene.

use wasm_bindgen::JsValue;
use web_sys::{WebGl2RenderingContext as GL, WebGlProgram, WebGlShader, WebGlVertexArrayObject};

pub fn program(gl: &GL, vs: &str, fs: &str) -> Result<WebGlProgram, JsValue> {
    let v = shader(gl, GL::VERTEX_SHADER, vs)?;
    let f = shader(gl, GL::FRAGMENT_SHADER, fs)?;
    let p = gl.create_program().ok_or("create_program failed")?;
    gl.attach_shader(&p, &v);
    gl.attach_shader(&p, &f);
    gl.link_program(&p);
    if gl.get_program_parameter(&p, GL::LINK_STATUS).as_bool() != Some(true) {
        return Err(gl.get_program_info_log(&p).unwrap_or_default().into());
    }
    Ok(p)
}

fn shader(gl: &GL, kind: u32, src: &str) -> Result<WebGlShader, JsValue> {
    let s = gl.create_shader(kind).ok_or("create_shader failed")?;
    gl.shader_source(&s, src);
    gl.compile_shader(&s);
    if gl.get_shader_parameter(&s, GL::COMPILE_STATUS).as_bool() != Some(true) {
        return Err(gl.get_shader_info_log(&s).unwrap_or_default().into());
    }
    Ok(s)
}

/// Upload interleaved float vertex data. `layout` is (attribute location, component count).
pub fn vao(gl: &GL, data: &[f32], layout: &[(u32, i32)]) -> Result<(WebGlVertexArrayObject, i32), JsValue> {
    let vao = gl.create_vertex_array().ok_or("create_vertex_array failed")?;
    gl.bind_vertex_array(Some(&vao));
    let buf = gl.create_buffer().ok_or("create_buffer failed")?;
    gl.bind_buffer(GL::ARRAY_BUFFER, Some(&buf));
    let arr = js_sys::Float32Array::from(data);
    gl.buffer_data_with_array_buffer_view(GL::ARRAY_BUFFER, &arr, GL::STATIC_DRAW);
    let stride: i32 = layout.iter().map(|l| l.1).sum();
    let mut offset = 0;
    for &(loc, size) in layout {
        gl.enable_vertex_attrib_array(loc);
        gl.vertex_attrib_pointer_with_i32(loc, size, GL::FLOAT, false, stride * 4, offset * 4);
        offset += size;
    }
    gl.bind_vertex_array(None);
    Ok((vao, data.len() as i32 / stride))
}

pub const QUAD: [f32; 24] = [
    -1., -1., 0., 0., 1., -1., 1., 0., 1., 1., 1., 1., //
    -1., -1., 0., 0., 1., 1., 1., 1., -1., 1., 0., 1.,
];

pub const BG_VS: &str = r#"#version 300 es
layout(location=0) in vec2 a_pos;
out vec2 v_uv;
void main(){ v_uv = a_pos * 0.5 + 0.5; gl_Position = vec4(a_pos, 0.0, 1.0); }
"#;

pub const BG_FS: &str = r#"#version 300 es
precision highp float;
in vec2 v_uv;
uniform float u_aspect;
uniform float u_time;
uniform float u_hue;
// Rotate a color's hue by u_hue radians (rotation about the grey axis); the easter-egg themes.
vec3 hue(vec3 c) {
  const vec3 k = vec3(0.57735);
  float ca = cos(u_hue);
  return c * ca + cross(k, c) * sin(u_hue) + k * dot(k, c) * (1.0 - ca);
}
out vec4 o;
void main(){
  vec2 p = (v_uv - 0.5) * vec2(u_aspect, 1.0);
  float r = length(p);
  vec3 c = mix(vec3(0.16, 0.10, 0.36), vec3(0.015, 0.01, 0.05), smoothstep(0.0, 0.95, r));
  c += 0.025 * vec3(0.55, 0.45, 1.0) * sin(v_uv.y * 4.0 + v_uv.x * 1.5 + u_time * 0.25);
  float floor_glow = exp(-pow((v_uv.y - 0.18) * 6.0, 2.0)) * (1.0 - smoothstep(0.0, 0.8, abs(p.x)));
  c += floor_glow * vec3(0.10, 0.07, 0.25);
  o = vec4(hue(c), 1.0);
}
"#;

pub const PARTICLE_VS: &str = r#"#version 300 es
layout(location=0) in vec4 a_seed;
uniform mat4 u_vp;
uniform float u_time;
uniform float u_px;
out float v_a;
void main(){
  vec3 p = a_seed.xyz;
  p.y = mod(p.y + u_time * (0.10 + 0.20 * a_seed.w) + 10.0, 20.0) - 10.0;
  p.x += sin(u_time * 0.3 + a_seed.w * 6.2831) * 0.4;
  gl_Position = u_vp * vec4(p, 1.0);
  gl_PointSize = (1.0 + 3.5 * a_seed.w) * u_px / gl_Position.w;
  v_a = (0.2 + 0.5 * a_seed.w) * (0.55 + 0.45 * sin(u_time * 1.3 + a_seed.w * 40.0));
}
"#;

pub const PARTICLE_FS: &str = r#"#version 300 es
precision highp float;
in float v_a;
uniform float u_hue;
// Rotate a color's hue by u_hue radians (rotation about the grey axis); the easter-egg themes.
vec3 hue(vec3 c) {
  const vec3 k = vec3(0.57735);
  float ca = cos(u_hue);
  return c * ca + cross(k, c) * sin(u_hue) + k * dot(k, c) * (1.0 - ca);
}
out vec4 o;
void main(){
  float d = length(gl_PointCoord - 0.5);
  o = vec4(hue(vec3(0.72, 0.66, 1.0)), smoothstep(0.5, 0.0, d) * v_a);
}
"#;

/// The cube is raymarched as a rounded box in a full-screen pass (vertex shader = BG_VS),
/// which gives soft beveled edges and lets light deepen with the thickness of the glass.
pub const CUBE_FS: &str = r#"#version 300 es
precision highp float;
uniform mat4 u_inv_vp;
uniform mat4 u_inv_model;   // world -> cube space (cube spans -u_extent..u_extent)
uniform vec2 u_res;
uniform float u_extent;
uniform float u_radius;
uniform vec3 u_light;       // key light direction, in cube space
uniform vec3 u_view_up;     // camera up, in cube space (for the top sheen)
uniform vec3 u_glow_pos;    // glow of the +X, +Y, +Z faces
uniform vec3 u_glow_neg;    // glow of the -X, -Y, -Z faces
uniform float u_time;
uniform float u_hue;
// Rotate a color's hue by u_hue radians (rotation about the grey axis); the easter-egg themes.
vec3 hue(vec3 c) {
  const vec3 k = vec3(0.57735);
  float ca = cos(u_hue);
  return c * ca + cross(k, c) * sin(u_hue) + k * dot(k, c) * (1.0 - ca);
}
out vec4 o;

float sdf(vec3 p) {
  vec3 q = abs(p) - vec3(u_extent - u_radius);
  return length(max(q, 0.0)) + min(max(q.x, max(q.y, q.z)), 0.0) - u_radius;
}

vec3 normal_at(vec3 p) {
  const vec2 e = vec2(0.0015, 0.0);
  return normalize(vec3(sdf(p + e.xyy) - sdf(p - e.xyy),
                        sdf(p + e.yxy) - sdf(p - e.yxy),
                        sdf(p + e.yyx) - sdf(p - e.yyx)));
}

float face_glow(vec3 n) {
  vec3 a = abs(n);
  vec3 m = step(a.yzx, a) * step(a.zxy, a);   // one-hot dominant axis
  return dot(m * step(0.0, n), u_glow_pos) + dot(m * step(n, vec3(0.0)), u_glow_neg);
}

void main() {
  vec2 ndc = gl_FragCoord.xy / u_res * 2.0 - 1.0;
  vec4 wn = u_inv_vp * vec4(ndc, -1.0, 1.0); wn /= wn.w;
  vec4 wf = u_inv_vp * vec4(ndc, 1.0, 1.0);  wf /= wf.w;
  vec3 ro = (u_inv_model * wn).xyz;
  vec3 rd = normalize((u_inv_model * wf).xyz - ro);

  // Bounding box (with room for the outer glow) to limit marching.
  float B = u_extent + 0.9;
  vec3 inv = 1.0 / rd;
  vec3 ta = (-B - ro) * inv, tb = (B - ro) * inv;
  vec3 tmin = min(ta, tb), tmax = max(ta, tb);
  float t0 = max(max(tmin.x, tmin.y), tmin.z), t1 = min(min(tmax.x, tmax.y), tmax.z);
  if (t1 < max(t0, 0.0)) discard;
  t0 = max(t0, 0.0);

  float t = t0, min_d = 1e9, t_min = t0;
  bool hit = false;
  for (int i = 0; i < 90; i++) {
    float d = sdf(ro + rd * t);
    if (d < min_d) { min_d = d; t_min = t; }
    if (d < 0.0008) { hit = true; break; }
    t += d;
    if (t > t1) break;
  }

  // Footprint of one pixel at the cube's distance, for a smooth silhouette.
  float px = 2.2 * t_min / u_res.y;
  float halo = exp(-max(min_d, 0.0) * 4.5) * 0.30;
  if (!hit) {
    float edge = 1.0 - smoothstep(0.0, px, min_d);
    o = vec4(hue(vec3(0.50, 0.40, 1.0)), max(halo, edge * 0.6));
    return;
  }

  vec3 p = ro + rd * t;
  vec3 n = normal_at(p);
  vec3 v = -rd;

  // Exit point: march back from the far side of the bounds.
  float tb2 = t1;
  for (int i = 0; i < 90; i++) {
    float d = sdf(ro + rd * tb2);
    if (d < 0.0008) break;
    tb2 -= d;
    if (tb2 < t) break;
  }
  float thick = max(tb2 - t, 0.0) / (2.0 * u_extent);

  float ndv = max(dot(n, v), 0.0);
  float fres = pow(1.0 - ndv, 3.0);
  float diff = max(dot(n, u_light), 0.0);
  float spec = pow(max(dot(reflect(-u_light, n), v), 0.0), 18.0);
  // Bevels catch the light: curvature is where the normal leaves the face axis.
  vec3 an = abs(n);
  float bevel = 1.0 - max(an.x, max(an.y, an.z));
  float top = max(dot(n, u_view_up), 0.0);

  vec3 shallow = vec3(0.58, 0.48, 1.00);
  vec3 deep    = vec3(0.13, 0.07, 0.42);
  float absorb = 1.0 - exp(-thick * 1.7);
  vec3 col = mix(shallow, deep, absorb);
  col *= 0.62 + 0.38 * diff;
  col += 0.18 * top * vec3(0.55, 0.50, 1.0);
  col += fres * vec3(0.50, 0.44, 1.0) * 0.7;
  col += smoothstep(0.05, 0.35, bevel) * vec3(0.30, 0.26, 0.60) * (0.6 + 0.8 * diff);
  col += spec * vec3(0.85, 0.82, 1.0) * 0.55;
  // Slow light drifting through the glass.
  col += 0.06 * vec3(0.6, 0.5, 1.0) * (0.5 + 0.5 * sin(dot(p, vec3(1.3, 0.7, 0.4)) * 1.8 - u_time * 0.6));

  float g = face_glow(n);
  col += g * vec3(0.22, 0.17, 0.50) * (0.6 + 0.4 * ndv);

  float alpha = clamp(0.60 + 0.30 * absorb + 0.25 * fres + 0.4 * spec + 0.1 * g, 0.0, 1.0);
  o = vec4(hue(col), alpha);
}
"#;

pub const LABEL_VS: &str = r#"#version 300 es
layout(location=0) in vec2 a_pos;
layout(location=1) in vec2 a_uv;
uniform mat4 u_mvp;
out vec2 v_uv;
void main(){ v_uv = a_uv; gl_Position = u_mvp * vec4(a_pos, 0.0, 1.0); }
"#;

pub const LABEL_FS: &str = r#"#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform float u_alpha;
uniform float u_hue;
// Rotate a color's hue by u_hue radians (rotation about the grey axis); the easter-egg themes.
vec3 hue(vec3 c) {
  const vec3 k = vec3(0.57735);
  float ca = cos(u_hue);
  return c * ca + cross(k, c) * sin(u_hue) + k * dot(k, c) * (1.0 - ca);
}
out vec4 o;
void main(){ vec4 t = texture(u_tex, v_uv) * u_alpha; o = vec4(max(hue(t.rgb), 0.0), t.a); }
"#;
