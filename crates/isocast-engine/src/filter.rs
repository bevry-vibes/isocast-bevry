//! Effect filters on the GPU. A source or scene gets a canvas for its
//! frame (premultiplied RGBA) and one for each enabled filter, which is a
//! full-screen pass from the canvas before; the last is shown in place of
//! the frame. Images and tables that filters read are loaded once.
//!
//! To add a filter: its settings in `isocast_protocol::filter`, a fragment
//! shader in [`SHADER`] and its entry in [`pass`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::f32::consts::PI;
use std::io::Read;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use isocast_protocol::{
    BackgroundProcessingMode, BackgroundRemovalBackend, ColorCorrection, Crop, CropPad,
    FaceCropMode, FaceModel, Filter, FilterKind, KeyAdjust, MaskMode, MaskRef, Scaling, Scene,
    Scroll, Source, SourceKind,
};
use wgpu::util::DeviceExt;

use crate::Time;
use crate::data::DataStore;
use crate::gpu::{Gpu, GpuFrame, GpuPixels};
use crate::mask::{self, Clock};
use crate::matte::{MASK_SIZE, MatteTracker};
use crate::picture::{self, Picture};
use crate::record::expand_home;
use crate::render::{KERNELS, Layer, Rect, Renderer, scale_method};
use crate::scene::canvas_texture;
use crate::shader::{CompiledShaderPipeline, ShaderCache, ShaderGlobals, ShaderKind};
use crate::spectrum::SpectrumStore;
use crate::vision::{FaceBox, FaceTracker, INPUT_HEIGHT, INPUT_WIDTH};

/// How many vec4 parameters a pass gets.
const PARAMS: usize = 8;

/// Maximum combined VRAM held by `render_delay` buffers in one [`Filters`]
/// instance (1 GiB: fits one 4K60 500 ms delay while bounding stacked,
/// high-fps, or 8K delays).
const MAX_DELAY_BYTES: usize = 1024 * 1024 * 1024;

/// Maximum spare `render_delay` canvases kept per delay pass for reuse.
const MAX_DELAY_SPARES: usize = 2;

/// Maximum `.cube` LUT file size accepted (128 MiB; fits 129³ ASCII tables).
const MAX_CUBE_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum `LUT_3D_SIZE` accepted in `.cube` files.
const MAX_CUBE_SIZE: u32 = 129;

const SHADER: &str = r#"
struct Params {
    v: array<vec4<f32>, 8>,
}

@group(0) @binding(0) var input: texture_2d<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<uniform> params: Params;
// Like `smp` but wrapping around, for scrolling.
@group(0) @binding(3) var wrap: sampler;
// A mask image (premultiplied alpha), and a colour lookup table.
@group(0) @binding(4) var mask: texture_2d<f32>;
@group(0) @binding(5) var lut: texture_3d<f32>;
// The picture before a run of masks, which `combine` adds to or takes
// from.
@group(0) @binding(6) var base: texture_2d<f32>;
// Live audio bands for the `spectrum` filter: 64 normalized values in 16
// vec4s, then [peak, rms, 0, 0].
struct SpectrumBands {
    bands: array<vec4<f32>, 16>,
    meters: vec4<f32>,
}
@group(0) @binding(7) var<uniform> audio_spectrum: SpectrumBands;
// Live normalized crop rectangle for the face_crop filter: left, top,
// width, height.
struct CropRect {
    rect: vec4<f32>,
    // face.x is 1 while the filter chain has a detected face (trickled down
    // from Face Crop or a self-detecting Face Avatar Fallback).
    face: vec4<f32>,
}
@group(0) @binding(8) var<uniform> crop_rect: CropRect;
// Live person alpha mask for the matte filter; red channel holds alpha.
@group(0) @binding(9) var matte_mask: texture_2d<f32>;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle covering the target.
@vertex
fn vs(@builtin(vertex_index) index: u32) -> Varyings {
    let xy = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Varyings;
    out.position = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return out;
}

fn straight(c: vec4<f32>) -> vec4<f32> {
    return select(vec4<f32>(0.0), vec4<f32>(c.rgb / c.a, c.a), c.a > 0.0);
}

fn premultiplied(c: vec4<f32>) -> vec4<f32> {
    let clamped = clamp(c, vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(clamped.rgb * clamped.a, clamped.a);
}

// v0: gamma exponent, contrast factor, brightness, saturation factor;
// v1..v3: rows of the hue rotation; v4: multiply; v5: add; v6.x: opacity.
@fragment
fn color_correction(in: Varyings) -> @location(0) vec4<f32> {
    let c = straight(textureSample(input, smp, in.uv));
    let p = params.v;
    var rgb = pow(max(c.rgb, vec3<f32>(0.0)), vec3<f32>(p[0].x));
    rgb = (rgb - 0.5) * p[0].y + 0.5 + p[0].z;
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    rgb = mix(vec3<f32>(luma), rgb, p[0].w);
    rgb = vec3<f32>(dot(p[1].xyz, rgb), dot(p[2].xyz, rgb), dot(p[3].xyz, rgb));
    rgb = rgb * p[4].rgb + p[5].rgb;
    return premultiplied(vec4<f32>(rgb, c.a * p[4].a * p[6].x));
}

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

// BT.709 Cb and Cr, each −0.5 to 0.5.
fn chroma(rgb: vec3<f32>) -> vec2<f32> {
    let y = dot(rgb, LUMA);
    return vec2<f32>((rgb.b - y) / 1.8556, (rgb.r - y) / 1.5748);
}

fn from_ycbcr(y: f32, c: vec2<f32>) -> vec3<f32> {
    let r = y + 1.5748 * c.y;
    let b = y + 1.8556 * c.x;
    return vec3<f32>(r, (y - 0.2126 * r - 0.0722 * b) / 0.7152, b);
}

// The keys' picture adjustments: (gamma exponent, contrast factor,
// brightness, unused).
fn adjust(rgb: vec3<f32>, p: vec4<f32>) -> vec3<f32> {
    let lifted = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(p.x));
    return (lifted - 0.5) * p.y + 0.5 + p.z;
}

// v0: key Cb, key Cr, similarity, smoothness; v1.x: spill, v1.y: opacity;
// v2: adjustments.
@fragment
fn chroma_key(in: Varyings) -> @location(0) vec4<f32> {
    let c = straight(textureSample(input, smp, in.uv));
    let p = params.v;
    let key = p[0].xy;
    var ch = chroma(c.rgb);
    let d = distance(ch, key);
    let keep = smoothstep(p[0].z, p[0].z + p[0].w, d);
    // Near the key, take the key's direction out of what remains.
    let near = 1.0 - smoothstep(p[0].z, p[0].z + p[0].w + p[1].x, d);
    if (length(key) > 1e-4) {
        let k = normalize(key);
        ch = ch - k * max(dot(ch, k), 0.0) * near;
    }
    let rgb = adjust(from_ycbcr(dot(c.rgb, LUMA), ch), p[2]);
    return premultiplied(vec4<f32>(rgb, c.a * keep * p[1].y));
}

// v0: key RGB, similarity; v1.x: smoothness, v1.y: opacity; v2:
// adjustments.
@fragment
fn color_key(in: Varyings) -> @location(0) vec4<f32> {
    let c = straight(textureSample(input, smp, in.uv));
    let p = params.v;
    let d = distance(c.rgb, p[0].rgb);
    let keep = smoothstep(p[0].w, p[0].w + p[1].x, d);
    return premultiplied(vec4<f32>(adjust(c.rgb, p[2]), c.a * keep * p[1].y));
}

// The input's texel at `at`, clamped to its edges.
fn texel(at: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(input));
    return textureLoad(input, clamp(at, vec2<i32>(0), size - 1), 0);
}

// v0.xy: the output's size; v0.zw: where its top-left is in the input,
// in texels. Outside the input is transparent.
@fragment
fn crop_pad(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v[0];
    let at = floor(in.uv * p.xy) + p.zw;
    let size = vec2<f32>(textureDimensions(input));
    if (any(at < vec2<f32>(0.0)) || any(at >= size)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(input, vec2<i32>(at), 0);
}

// v0.x: method (0 point, 1 bilinear, 2 bicubic, 3 lanczos, 4 area); v0.y:
// the horizontal slope at the centre when undistorting (1: none); v0.zw:
// the output's size.
@fragment
fn scale(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v[0];
    var uv = in.uv;
    if (p.y < 1.0) {
        let x = uv.x * 2.0 - 1.0;
        uv.x = (p.y * x + (1.0 - p.y) * x * x * x + 1.0) * 0.5;
    }
    let size = vec2<f32>(textureDimensions(input));
    let method = i32(p.x + 0.5);
    let reach = size / p.zw * 0.5;
    if (method == 0) {
        return texel(vec2<i32>(floor(uv * size)));
    }
    if (method == 1 || (method == 4 && all(reach <= vec2<f32>(0.5)))) {
        return textureSampleLevel(input, smp, uv, 0.0);
    }
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    if (method == 4) {
        // Every texel the output pixel covers, by how much it covers it.
        let lo = uv * size - reach;
        let hi = uv * size + reach;
        let first = vec2<i32>(floor(lo));
        let count = min(vec2<i32>(ceil(hi)) - first, vec2<i32>(64));
        for (var j = 0; j < count.y; j++) {
            let y = f32(first.y + j);
            let wy = min(y + 1.0, hi.y) - max(y, lo.y);
            for (var i = 0; i < count.x; i++) {
                let x = f32(first.x + i);
                let w = (min(x + 1.0, hi.x) - max(x, lo.x)) * wy;
                sum += texel(first + vec2<i32>(i, j)) * w;
                weight += w;
            }
        }
        return sum / max(weight, 1e-6);
    }
    let at = uv * size - 0.5;
    let base = floor(at);
    let f = at - base;
    let taps = select(2, 3, method == 3);
    for (var j = 1 - taps; j <= taps; j++) {
        for (var i = 1 - taps; i <= taps; i++) {
            let d = vec2<f32>(f32(i), f32(j)) - f;
            var w = cubic(d.x) * cubic(d.y);
            if (method == 3) {
                w = lanczos(d.x) * lanczos(d.y);
            }
            sum += texel(vec2<i32>(base) + vec2<i32>(i, j)) * w;
            weight += w;
        }
    }
    // Sharp kernels overshoot; keep colours valid for their alpha.
    let c = sum / weight;
    let a = clamp(c.a, 0.0, 1.0);
    return vec4<f32>(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(a)), a);
}

// v0.xy: the output's size as a fraction of the input's; v0.zw: the
// shift, in input coordinates; v1.x: 1 to repeat the picture.
@fragment
fn scroll(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v;
    let at = in.uv * p[0].xy + p[0].zw;
    if (p[1].x < 0.5) {
        if (any(at < vec2<f32>(0.0)) || any(at > vec2<f32>(1.0))) {
            return vec4<f32>(0.0);
        }
        return textureSampleLevel(input, smp, at, 0.0);
    }
    return textureSampleLevel(input, wrap, at, 0.0);
}

// v0.x: strength.
@fragment
fn sharpen(in: Varyings) -> @location(0) vec4<f32> {
    let at = vec2<i32>(floor(in.uv * vec2<f32>(textureDimensions(input))));
    let c = texel(at);
    let around = texel(at + vec2<i32>(1, 0)) + texel(at - vec2<i32>(1, 0))
        + texel(at + vec2<i32>(0, 1)) + texel(at - vec2<i32>(0, 1));
    let sharp = c.rgb + (c.rgb * around.a - around.rgb * c.a) * params.v[0].x;
    return vec4<f32>(clamp(sharp, vec3<f32>(0.0), vec3<f32>(c.a)), c.a);
}

// v0.x: mode (0 colour mask, 1 alpha mask, 2 multiply, 3 add, 4
// subtract); v0.y: opacity; v1: colour; v2.xy: the image's scale about
// its centre. `mask` is stored premultiplied so bilinear filtering does not
// introduce dark fringes along transparent edges.
@fragment
fn image_mask(in: Varyings) -> @location(0) vec4<f32> {
    let c = straight(textureSample(input, smp, in.uv));
    let p = params.v;
    let m = textureSampleLevel(mask, smp, (in.uv - 0.5) * p[2].xy + 0.5, 0.0);
    let mode = i32(p[0].x + 0.5);
    let strength = p[0].y;
    var rgb = c.rgb;
    var a = c.a;
    if (mode == 0) {
        let weights = p[1].rgb / max(dot(p[1].rgb, vec3<f32>(1.0)), 1e-6);
        a = a * (1.0 - strength * (1.0 - dot(m.rgb, weights)));
    } else if (mode == 1) {
        a = a * (1.0 - strength * (1.0 - m.a));
    } else {
        let tint = m.rgb * p[1].rgb;
        if (mode == 2) {
            rgb = rgb * (vec3<f32>(1.0 - strength * m.a) + tint * strength);
        } else if (mode == 3) {
            rgb = rgb + tint * strength;
        } else {
            rgb = rgb - tint * strength;
        }
    }
    return premultiplied(vec4<f32>(rgb, a));
}

// v0.x: amount; v0.y: the table's size; v1.xyz, v2.xyz: its domain.
@fragment
fn apply_lut(in: Varyings) -> @location(0) vec4<f32> {
    let c = straight(textureSample(input, smp, in.uv));
    let p = params.v;
    let n = p[0].y;
    let span = max(p[2].xyz - p[1].xyz, vec3<f32>(1e-6));
    let t = clamp((c.rgb - p[1].xyz) / span, vec3<f32>(0.0), vec3<f32>(1.0));
    let graded = textureSampleLevel(lut, smp, t * (n - 1.0) / n + 0.5 / n, 0.0).rgb;
    return premultiplied(vec4<f32>(mix(c.rgb, graded, p[0].x), c.a));
}

// v0: luma max, its smoothing, luma min, its smoothing.
@fragment
fn luma_key(in: Varyings) -> @location(0) vec4<f32> {
    let raw = textureSample(input, smp, in.uv);
    let c = straight(raw);
    let p = params.v[0];
    let y = dot(c.rgb, LUMA);
    let below_max = select(f32(y <= p.x), 1.0 - smoothstep(p.x - p.y, p.x, y), p.y > 0.0);
    let above_min = select(f32(y >= p.z), smoothstep(p.z, p.z + p.w, y), p.w > 0.0);
    return raw * (below_max * above_min);
}

// v0: bars, inner radius, bar length, bar width; v1: rotation turns, glow,
// unused, unused; v2: inner colour; v3: tip colour; v4.x: opacity.
@fragment
fn spectrum(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v;
    let aspect = max(p[5].x, 0.001);
    let scale = vec2<f32>(max(aspect, 1.0), max(1.0 / aspect, 1.0));
    let point = (in.uv - vec2<f32>(0.5)) * 2.0 * scale;
    let radius = length(point);
    let bars = max(p[0].x, 1.0);
    let inner = clamp(p[0].y, 0.05, 0.95);
    let length_max = p[0].z * (1.0 - inner);
    let width = clamp(p[0].w, 0.05, 1.0);
    let turns = fract(atan2(point.y, point.x) * 0.15915494 + p[1].x + 0.5);
    let slot = turns * bars;
    let bar_index = i32(floor(slot)) % i32(bars);
    let q = audio_spectrum.bands[bar_index >> 2];
    let lane = bar_index & 3;
    var level = q.x;
    if (lane == 1) { level = q.y; }
    if (lane == 2) { level = q.z; }
    if (lane == 3) { level = q.w; }
    let frac = fract(slot) - 0.5;
    let aa = max(fwidth(radius), 0.002);
    let aa_angle = max(fwidth(frac), 0.002);
    let outer = inner + length_max * level;
    let radial = smoothstep(inner - aa, inner + aa, radius)
        * (1.0 - smoothstep(outer - aa, outer + aa, radius));
    let angular = 1.0 - smoothstep(width * 0.5 - aa_angle, width * 0.5 + aa_angle, abs(frac));
    let ring = 1.0 - smoothstep(0.0, aa * 1.5, abs(radius - inner));
    let t = clamp((radius - inner) / max(length_max, 1e-4), 0.0, 1.0);
    let tint = mix(p[2], p[3], t);
    let alpha = clamp(radial * angular + ring * p[1].y, 0.0, 1.0) * p[4].x;
    // Overlay the bars on the input picture: a transparent input (a colour
    // source like the ring bubble) yields only the bars, while a camera or
    // face-cropped circle keeps its picture underneath.
    let base = textureSampleLevel(input, smp, in.uv, 0.0);
    return vec4<f32>(tint.rgb * alpha, alpha) + base * (1.0 - alpha);
}

// Circle & Spectrum: pixel-space aspect-correct circle crop plus optional
// radial audio spectrum bars. v0: bars, radius, bar length, bar width;
// v1: rotation turns, glow, spectrum on, unused; v2: low colour;
// v3: high colour; v4.x: opacity.
@fragment
fn circle_spectrum(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v;
    let size = vec2<f32>(textureDimensions(input));
    let half = max(min(size.x, size.y) * 0.5, 1.0);
    let px = (in.uv - vec2<f32>(0.5)) * size / half;
    let radius = length(px);
    let circle = clamp(p[0].y, 0.05, 0.95);
    let aa = max(fwidth(radius), 0.002);
    let mask = 1.0 - smoothstep(circle - aa, circle + aa, radius);
    let base = textureSampleLevel(input, smp, in.uv, 0.0);
    let inside = base * mask;
    let bars = max(p[0].x, 1.0);
    let length_max = p[0].z * (1.0 - circle);
    let width = clamp(p[0].w, 0.05, 1.0);
    let turns = fract(atan2(px.y, px.x) * 0.15915494 + p[1].x + 0.5);
    let slot = turns * bars;
    let bar_index = i32(floor(slot)) % i32(bars);
    let q = audio_spectrum.bands[bar_index >> 2];
    let lane = bar_index & 3;
    var level = q.x;
    if (lane == 1) { level = q.y; }
    if (lane == 2) { level = q.z; }
    if (lane == 3) { level = q.w; }
    let frac = fract(slot) - 0.5;
    let aa_angle = max(fwidth(frac), 0.002);
    let outer = circle + length_max * level;
    let radial = smoothstep(circle - aa, circle + aa, radius)
        * (1.0 - smoothstep(outer - aa, outer + aa, radius));
    let angular = 1.0 - smoothstep(width * 0.5 - aa_angle, width * 0.5 + aa_angle, abs(frac));
    let ring = 1.0 - smoothstep(0.0, aa * 1.5, abs(radius - circle));
    let t = clamp((radius - circle) / max(length_max, 1e-4), 0.0, 1.0);
    let tint = mix(p[2], p[3], t);
    let alpha = select(0.0, clamp(radial * angular + ring * p[1].y, 0.0, 1.0) * p[4].x, p[1].z > 0.5);
    let bars_px = vec4<f32>(tint.rgb * alpha, alpha);
    return bars_px + inside * (1.0 - alpha);
}

// Face Video: square output combining face crop, avatar fallback/use,
// circle crop, optional circle border and radial audio spectrum in the
// same bounds. crop_rect.rect is the normalized square crop in the input
// frame; crop_rect.face.x is 1 while a face is available.
// v0: radius, bars, bar length, bar width;
// v1: rotation turns, glow, spectrum on, border on;
// v2: border width, face detection on, face crop on, fallback avatar on;
// v3: circle crop on, avatar texture ready, unused, unused;
// v4: border colour; v5: inner spectrum colour; v6: tip colour;
// v7.x: spectrum opacity.
@fragment
fn floating_face(in: Varyings) -> @location(0) vec4<f32> {
    let p = params.v;
    let sq = (in.uv - vec2<f32>(0.5)) * 2.0;
    let radius_px = length(sq);
    let circle = clamp(p[0].x, 0.05, 0.95);
    let circle_on = p[3].x > 0.5;
    let aa = max(fwidth(radius_px), 0.002);
    let detection = p[2].y > 0.5;
    let crop = p[2].z > 0.5;
    let fallback = p[2].w > 0.5;
    let avatar_ready = p[3].y > 0.5;
    let has_face = detection && crop_rect.face.x > 0.5;
    let show_avatar = !detection || (!has_face && fallback);
    // With circle crop on, fit the whole picture (face crop, avatar or full
    // frame) into the circle's bounding square: the crop top and bottom meet
    // the circle top and bottom instead of being cut off by the circle.
    let pic_uv = select(in.uv, (in.uv - vec2<f32>(0.5)) / circle + vec2<f32>(0.5), circle_on);
    var pic = vec4<f32>(0.0);
    if (show_avatar) {
        if (avatar_ready) {
            let tex_size = vec2<f32>(textureDimensions(mask));
            let art = tex_size.x / max(tex_size.y, 1.0);
            var uv: vec2<f32>;
            if (art >= 1.0) {
                uv = vec2<f32>(pic_uv.x, (pic_uv.y - 0.5) * art + 0.5);
            } else {
                uv = vec2<f32>((pic_uv.x - 0.5) / art + 0.5, pic_uv.y);
            }
            if (all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0))) {
                pic = premultiplied(textureSampleLevel(mask, smp, uv, 0.0));
            }
        }
    } else if (has_face && crop) {
        let r = crop_rect.rect;
        let uv = r.xy + pic_uv * r.zw;
        pic = textureSampleLevel(input, smp, uv, 0.0);
    } else {
        // Face detection is on but no crop applies: cover-fit the full
        // frame into the circle bounding square without stretching it.
        let tex_size = vec2<f32>(textureDimensions(input));
        let aspect = tex_size.x / max(tex_size.y, 1.0);
        let scale = vec2<f32>(min(1.0, 1.0 / aspect), min(1.0, aspect));
        let uv = (pic_uv - vec2<f32>(0.5)) * scale + vec2<f32>(0.5);
        pic = textureSampleLevel(input, smp, uv, 0.0);
    }
    let circle_mask = select(1.0, 1.0 - smoothstep(circle - aa, circle + aa, radius_px), circle_on);
    let inside = pic * circle_mask;
    let border_on = p[1].w > 0.5 && p[3].x > 0.5;
    let border_width = clamp(p[2].x, 0.0, 0.2);
    let edge = abs(radius_px - circle);
    let stroke = 1.0 - smoothstep(border_width * 0.5 - aa, border_width * 0.5 + aa, edge);
    let border_alpha = select(0.0, stroke * p[4].a, border_on && border_width > 0.0);
    let border_px = vec4<f32>(p[4].rgb * border_alpha, border_alpha);
    var out = inside * (1.0 - border_alpha) + border_px;
    let bars = max(p[0].y, 1.0);
    let length_max = p[0].z * (1.0 - circle);
    let width = clamp(p[0].w, 0.05, 1.0);
    let turns = fract(atan2(sq.y, sq.x) * 0.15915494 + p[1].x + 0.5);
    let slot = turns * bars;
    let bar_index = i32(floor(slot)) % i32(bars);
    let q = audio_spectrum.bands[bar_index >> 2];
    let lane = bar_index & 3;
    var level = q.x;
    if (lane == 1) { level = q.y; }
    if (lane == 2) { level = q.z; }
    if (lane == 3) { level = q.w; }
    let frac = fract(slot) - 0.5;
    let aa_angle = max(fwidth(frac), 0.002);
    let outer = circle + length_max * level;
    let radial = smoothstep(circle - aa, circle + aa, radius_px)
        * (1.0 - smoothstep(outer - aa, outer + aa, radius_px));
    let angular = 1.0 - smoothstep(width * 0.5 - aa_angle, width * 0.5 + aa_angle, abs(frac));
    let ring = 1.0 - smoothstep(0.0, aa * 1.5, abs(radius_px - circle));
    let t = clamp((radius_px - circle) / max(length_max, 1e-4), 0.0, 1.0);
    let tint = mix(p[5], p[6], t);
    let alpha = select(0.0, clamp(radial * angular + ring * p[1].y, 0.0, 1.0) * p[7].x, p[1].z > 0.5);
    let bars_px = vec4<f32>(tint.rgb * alpha, alpha);
    return bars_px + out * (1.0 - alpha);
}

// Face Avatar Fallback: pass the face-cropped picture while the chain's
// trickled face flag is on; otherwise show the preset avatar image (binding
// 4) fitted with the cover scale in v2.xy.
@fragment
fn face_avatar(in: Varyings) -> @location(0) vec4<f32> {
    if (crop_rect.face.x > 0.5) {
        return textureSampleLevel(input, smp, in.uv, 0.0);
    }
    let uv = (in.uv - vec2<f32>(0.5)) * params.v[2].xy + vec2<f32>(0.5);
    let c = textureSampleLevel(mask, smp, uv, 0.0);
    return premultiplied(c);
}

// Background Processing: keep the person sharp using the live mask in
// binding 9. v0.x: edge feather half-width; v0.y: probability threshold;
// v0.z: mode (0 background removal, 1 background blur); v0.w: blur strength.
@fragment
fn matte(in: Varyings) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(input, smp, in.uv, 0.0);
    let raw = textureSampleLevel(matte_mask, smp, in.uv, 0.0).r;
    let feather = max(params.v[0].x, 0.0001);
    let threshold = params.v[0].y;
    let a = smoothstep(threshold - feather, threshold + feather, raw);
    if (params.v[0].z > 0.5) {
        let radius = max(params.v[0].w, 0.0001);
        let size = vec2<f32>(textureDimensions(input));
        let aspect = size.x / max(size.y, 1.0);
        let d = vec2<f32>(radius, radius * aspect);
        var sum = c * 4.0;
        sum += textureSampleLevel(input, smp, in.uv + vec2<f32>(d.x, 0.0), 0.0) * 2.0;
        sum += textureSampleLevel(input, smp, in.uv - vec2<f32>(d.x, 0.0), 0.0) * 2.0;
        sum += textureSampleLevel(input, smp, in.uv + vec2<f32>(0.0, d.y), 0.0) * 2.0;
        sum += textureSampleLevel(input, smp, in.uv - vec2<f32>(0.0, d.y), 0.0) * 2.0;
        sum += textureSampleLevel(input, smp, in.uv + d * vec2<f32>(0.7071, 0.7071), 0.0);
        sum += textureSampleLevel(input, smp, in.uv + d * vec2<f32>(-0.7071, 0.7071), 0.0);
        sum += textureSampleLevel(input, smp, in.uv + d * vec2<f32>(0.7071, -0.7071), 0.0);
        sum += textureSampleLevel(input, smp, in.uv + d * vec2<f32>(-0.7071, -0.7071), 0.0);
        sum += textureSampleLevel(input, smp, in.uv + vec2<f32>(d.x * 2.0, 0.0), 0.0);
        sum += textureSampleLevel(input, smp, in.uv - vec2<f32>(d.x * 2.0, 0.0), 0.0);
        sum += textureSampleLevel(input, smp, in.uv + vec2<f32>(0.0, d.y * 2.0), 0.0);
        sum += textureSampleLevel(input, smp, in.uv - vec2<f32>(0.0, d.y * 2.0), 0.0);
        let blurred = sum / 20.0;
        let rgb = mix(blurred.rgb, c.rgb, a);
        return vec4<f32>(rgb, c.a);
    }
    return vec4<f32>(c.rgb * a, c.a * a);
}

// Background Blur horizontal pass: a 17-tap separable Gaussian.
@fragment
fn blur_h(in: Varyings) -> @location(0) vec4<f32> {
    let radius = max(params.v[0].x, 0.0001);
    let sigma = radius * 0.5;
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var i: i32 = -8; i <= 8; i = i + 1) {
        let x = f32(i) / 4.0;
        let w = exp(-0.5 * x * x);
        let uv = in.uv + vec2<f32>(sigma * x, 0.0);
        sum += textureSampleLevel(input, smp, uv, 0.0) * w;
        weights += w;
    }
    return sum / weights;
}

// Background Blur vertical pass plus sharp-person composite using the live
// mask in binding 9 and the original sharp picture in binding 6 (`base`).
@fragment
fn matte_blur_v(in: Varyings) -> @location(0) vec4<f32> {
    let radius = max(params.v[0].w, 0.0001);
    let size = vec2<f32>(textureDimensions(input));
    let aspect = size.x / max(size.y, 1.0);
    let sigma = radius * 0.5 * aspect;
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var i: i32 = -8; i <= 8; i = i + 1) {
        let x = f32(i) / 4.0;
        let w = exp(-0.5 * x * x);
        let uv = in.uv + vec2<f32>(0.0, sigma * x);
        sum += textureSampleLevel(input, smp, uv, 0.0) * w;
        weights += w;
    }
    let blurred = sum / weights;
    let sharp = textureSampleLevel(base, smp, in.uv, 0.0);
    let raw = textureSampleLevel(matte_mask, smp, in.uv, 0.0).r;
    let feather = max(params.v[0].x, 0.0001);
    let threshold = params.v[0].y;
    let a = smoothstep(threshold - feather, threshold + feather, raw);
    return vec4<f32>(mix(blurred.rgb, sharp.rgb, a), mix(blurred.a, sharp.a, a));
}

// Sample the live crop rectangle stored in binding 8 and stretch it to
// the full output rectangle.
@fragment
fn face_crop(in: Varyings) -> @location(0) vec4<f32> {
    let rect = crop_rect.rect;
    let uv = rect.xy + in.uv * rect.zw;
    if (any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return vec4<f32>(0.0);
    }
    return textureSampleLevel(input, smp, uv, 0.0);
}
"#;

/// The fragment shaders, by entry point.
const PASSES: &[&str] = &[
    "color_correction",
    "chroma_key",
    "color_key",
    "luma_key",
    "crop_pad",
    "scale",
    "scroll",
    "sharpen",
    "image_mask",
    "apply_lut",
    "shape_mask",
    "gradient_mask",
    "source_mask",
    "spectrum",
    "circle_spectrum",
    "floating_face",
    "face_crop",
    "face_avatar",
    "matte",
    "blur_h",
    "matte_blur_v",
];

/// Face tracker ownership and face-state providers across a filter chain.
type FaceChainPlan = (Vec<(usize, bool)>, HashMap<usize, Option<usize>>);

/// The filter passes for targets of one format, and each source's
/// canvases.
pub struct Filters {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    pipelines: HashMap<&'static str, wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    wrap: wgpu::Sampler,
    /// Each chain by source id or `scene:<id>`.
    chains: HashMap<String, Chain>,
    /// When each chain first ran, which moving filters count from.
    started: HashMap<String, Time>,
    /// Images and tables filters read; `asset: None` if one could not be loaded
    /// (its filter is skipped until its file stamp changes).
    assets: HashMap<File, CachedAsset>,
    /// Counts uploaded filter assets so bindings refresh when a file reloads.
    asset_generation: u64,
    scene_assets: Option<Arc<SceneAssets>>,
    /// Bound when a pass reads no image or table.
    blank_image: wgpu::Texture,
    blank_table: wgpu::Texture,
    /// Recent pictures for render delays, by `(owner id, filter key)`; only
    /// kept when drawing over time (not for snapshots).
    delays: Option<HashMap<(String, String), Delay>>,
    /// Whoever applies these filters gives source masks their pictures
    /// ([`Filters::set_mask`]); otherwise source masks are skipped.
    masks_on: bool,
    /// The pictures source masks read, each as last given.
    masks: HashMap<MaskKey, MaskPicture>,
    /// Counts mask canvases made, so bindings of an old one are made
    /// again.
    mask_generation: u64,
    /// Bound for a source mask whose picture hasn't come yet: nothing
    /// shows through it.
    blank_mask: wgpu::Texture,
    /// When the engine's clock started, for mask animations on `clock`.
    epoch: Time,
    /// Off-hot-path WGSL filter pipeline cache (Shader ABI 1).
    shaders: ShaderCache,
    /// Per-`(owner id, filter key)` frame counters for WGSL `globals.frame`.
    shader_frames: HashMap<(String, String), ShaderFrameState>,
    /// Per-`(owner id, filter key)` temporal feedback textures (`prev`),
    /// allocated only when `feedback = true` or the shader references `prev`.
    shader_feedback: HashMap<(String, String), ShaderFeedback>,
    /// Live mixer spectrum bands for the `spectrum` filter.
    spectrum_store: Option<Arc<SpectrumStore>>,
    /// Optional data store for face tracker keys.
    data: Option<Arc<DataStore>>,
    /// Face trackers by source id and filter index.
    trackers: HashMap<(String, usize), TrackerEntry>,
    /// Matte trackers and uploaded masks by source id and filter index.
    matte: HashMap<(String, usize), MatteEntry>,
}

struct ShaderFrameState {
    file: String,
    frame: u32,
    last_at: Option<Time>,
}

struct ShaderFeedback {
    file: String,
    texture: wgpu::Texture,
}

/// The picture a source mask reads: a source's, or a scene's canvas.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MaskKey {
    Source(String),
    Scene(String),
}

impl MaskKey {
    pub fn of(mask: MaskRef<'_>) -> Self {
        match mask {
            MaskRef::Source(id) => Self::Source(id.to_string()),
            MaskRef::Scene(id) => Self::Scene(id.to_string()),
        }
    }
}

/// A mask's picture, premultiplied, on a canvas of its own.
struct MaskPicture {
    texture: wgpu::Texture,
    generation: u64,
    /// The picture's own size (the canvas may be smaller).
    size: (u32, u32),
}

/// One source or scene's filters on the GPU.
#[derive(Default)]
struct Chain {
    /// Its frame, then each pass's output.
    canvases: Vec<wgpu::Texture>,
    /// Each drawing pass's parameters and bindings, kept from frame to
    /// frame (made again when the pass, its file or the canvases change).
    bound: Vec<Option<Bound>>,
}

/// What a pass reads: its parameters, input, and file.
struct Bound {
    entry: &'static str,
    file: Option<File>,
    asset_generation: u64,
    /// The mask canvas it reads (its generation), and the canvas a run of
    /// masks started from.
    mask: u64,
    base: usize,
    last_params: [u8; PARAMS * 16],
    params: wgpu::Buffer,
    spectrum: wgpu::Buffer,
    crop: wgpu::Buffer,
    matte: u64,
    group: wgpu::BindGroup,
}

struct TrackerSpec {
    index: usize,
    threshold: f32,
    detect_fps: u32,
    smoothing: f32,
    hold_ms: u32,
    fallback_hold_ms: u32,
    face_fraction: f32,
    deadband: f32,
    mode: FaceCropMode,
    avatar: bool,
    square: bool,
    reference: Option<String>,
    face_model: FaceModel,
}

struct TrackerEntry {
    tracker: FaceTracker,
    threshold: f32,
    mode: FaceCropMode,
    detect_fps: u32,
    smoothing: f32,
    deadband: f32,
    hold_ms: u32,
    fallback_hold_ms: u32,
    face_fraction: f32,
    pending: Option<PendingVision>,
    last_capture: Option<Instant>,
    last_frame: Option<Instant>,
    /// The stabilized crop target (left, top, width, height), updated
    /// only when the face moves beyond the deadband.
    target: [f32; 4],
    /// Whether the target has been fixed by `locked` mode.
    locked: bool,
    /// Apply the next detected target even inside the deadband (after a
    /// face-fraction or mode change).
    force_target: bool,
    /// The crop shown this frame, eased toward `target`.
    current: [f32; 4],
    /// This tracker belongs to a Face Avatar Fallback filter.
    avatar: bool,
    /// Crop target uses square physical crop (Floating Face).
    square: bool,
    /// Optional reference photo path for "Which face?" selection.
    reference: Option<String>,
    /// Detector/descriptor model (built-in YuNet or Desert Ant Face CLI).
    face_model: FaceModel,
    /// Last frame the tracker reported a face, for the avatar hold time.
    last_face: Option<Instant>,
}

struct PendingVision {
    buffer: wgpu::Buffer,
    result: Receiver<Result<(), wgpu::BufferAsyncError>>,
    row_bytes: u32,
    width: usize,
    height: usize,
    seq: u64,
}

struct MatteEntry {
    tracker: MatteTracker,
    fps: u32,
    temporal: f32,
    backend: BackgroundRemovalBackend,
    pending: Option<PendingVision>,
    last_capture: Option<Instant>,
    mask: Option<wgpu::Texture>,
    mask_generation: u64,
    uploaded: u64,
    next_seq: u64,
    frames: VecDeque<(u64, GpuFrame)>,
    pair: Option<GpuFrame>,
}

/// The pictures a render delay holds back, oldest first, each with the
/// time it was drawn for, and spare canvases to reuse.
#[derive(Default)]
struct Delay {
    held: VecDeque<(Time, wgpu::Texture)>,
    spare: Vec<wgpu::Texture>,
}

impl Delay {
    fn bytes(&self) -> usize {
        self.held
            .iter()
            .map(|(_, t)| texture_bytes(t.width(), t.height()))
            .chain(
                self.spare
                    .iter()
                    .map(|t| texture_bytes(t.width(), t.height())),
            )
            .fold(0usize, usize::saturating_add)
    }
}

fn texture_bytes(width: u32, height: u32) -> usize {
    (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4)
}

/// One filter's pass: its fragment shader, parameters and output size,
/// and the file it reads, if any.
struct Pass {
    entry: &'static str,
    params: [[f32; 4]; PARAMS],
    size: (u32, u32),
    file: Option<File>,
    /// A render delay, which copies instead of drawing.
    delay: Option<Duration>,
    /// A source mask's picture.
    mask: Option<MaskKey>,
    /// The canvas the run of masks it is in started from.
    base: usize,
    /// Custom WGSL shader pass (Shader ABI 1), when `kind` is `FilterKind::Shader`.
    shader: Option<ShaderPass>,
    /// Audio source whose bands this pass reads, for `FilterKind::Spectrum`.
    spectrum: Option<String>,
    /// Live normalized crop rectangle for `FilterKind::FaceCrop`.
    live_rect: [f32; 4],
    /// Filter index whose face-found state this pass reads (trickled down
    /// the chain from Face Crop or a self-detecting Face Avatar Fallback).
    face: Option<usize>,
    /// Matte tracker key for `FilterKind::Matte`.
    matte: Option<usize>,
}

struct ShaderPass {
    file: String,
    compiled: Arc<CompiledShaderPipeline>,
    params: std::collections::BTreeMap<String, serde_json::Value>,
    feedback: bool,
}

/// A file a filter reads, by what it is read as.
#[derive(Clone, PartialEq, Eq, Hash)]
enum File {
    Image(String),
    /// A colour lookup table (.cube or .png).
    Table(String),
}

impl File {
    fn of(filter: &Filter) -> Option<Self> {
        match &filter.kind {
            FilterKind::ImageMask(mask) => Some(Self::Image(mask.path.clone())),
            FilterKind::FaceAvatar(avatar) => Some(Self::Image(avatar.path.clone())),
            FilterKind::FloatingFace(face) if !face.avatar.trim().is_empty() => {
                Some(Self::Image(face.avatar.clone()))
            }
            FilterKind::ApplyLut(lut) => Some(Self::Table(lut.path.clone())),
            _ => None,
        }
    }

    fn path(&self) -> &str {
        let (Self::Image(path) | Self::Table(path)) = self;
        path
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AssetStamp {
    modified: Option<SystemTime>,
    len: u64,
}

fn asset_stamp(file: &File) -> Option<AssetStamp> {
    let meta = std::fs::metadata(expand_home(file.path())).ok()?;
    Some(AssetStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

#[derive(Clone)]
struct DecodedEntry {
    stamp: Option<AssetStamp>,
    decoded: Option<Arc<Decoded>>,
}

struct CachedAsset {
    stamp: Option<AssetStamp>,
    generation: u64,
    asset: Option<Asset>,
}

/// Decoded on the scene thread. A data or layout change keeps the files
/// it already read (including failures while their file stamp is unchanged)
/// out of the frame loop.
#[derive(Default)]
pub(crate) struct SceneAssets(HashMap<File, DecodedEntry>);

impl SceneAssets {
    pub(crate) fn read(scenes: &[Scene], previous: &Self, warn: &dyn Fn(String)) -> Self {
        let mut out = Self::default();
        out.read_filters(
            scenes.iter().flat_map(|scene| &scene.filters),
            "scene",
            previous,
            warn,
        );
        out
    }

    /// Also pre-decode enabled source filter images and LUTs off the
    /// compositor thread.
    pub(crate) fn with_sources(
        mut self,
        sources: &[Source],
        previous: &Self,
        warn: &dyn Fn(String),
    ) -> Self {
        self.read_filters(
            sources.iter().flat_map(|source| &source.filters),
            "source",
            previous,
            warn,
        );
        self
    }

    fn read_filters<'a>(
        &mut self,
        filters: impl Iterator<Item = &'a Filter>,
        owner: &str,
        previous: &Self,
        warn: &dyn Fn(String),
    ) {
        for filter in filters.filter(|f| f.enabled) {
            let Some(file) = File::of(filter) else {
                continue;
            };
            self.0.entry(file.clone()).or_insert_with(|| {
                let stamp = asset_stamp(&file);
                if let Some(prev) = previous.0.get(&file)
                    && prev.stamp == stamp
                {
                    return prev.clone();
                }
                let decoded = match load_asset(&file) {
                    Ok(decoded) => Some(Arc::new(decoded)),
                    Err(err) => {
                        warn(format!("a {owner} filter is skipped: {err:#}"));
                        None
                    }
                };
                DecodedEntry { stamp, decoded }
            });
        }
    }
}

enum Decoded {
    Image(Picture),
    Table {
        size: u32,
        domain: [[f32; 3]; 2],
        rgba: Vec<u8>,
    },
}

impl Decoded {
    fn upload(&self, gpu: &Gpu) -> Result<Asset> {
        Ok(match self {
            Self::Image(image) => {
                Asset::Image(upload_image(gpu, image.width, image.height, &image.rgba)?)
            }
            Self::Table { size, domain, rgba } => Asset::Table {
                texture: upload_table(gpu, *size, rgba)?,
                size: *size,
                domain: *domain,
            },
        })
    }
}

/// A file a filter reads, on the GPU.
enum Asset {
    Image(wgpu::Texture),
    /// A 3D colour table, its size, and the input range it covers.
    Table {
        texture: wgpu::Texture,
        size: u32,
        domain: [[f32; 3]; 2],
    },
}

/// Whether a focus-aware color correction applies now: focus filters run
/// only while another diarized speaker slot is active, and are skipped when
/// nobody speaks or this filter's own slot speaks.
fn focus_applies(filter: &Filter, data: Option<&DataStore>) -> bool {
    let FilterKind::ColorCorrection(settings) = &filter.kind else {
        return true;
    };
    let Some(slot) = settings.focus_speaker else {
        return true;
    };
    let Some(data) = data else {
        return false;
    };
    let active = match &settings.focus_source {
        Some(source) => data
            .get(&format!("speaker.{source}.active"))
            .and_then(|value| value.as_u64()),
        None => data.get("speaker.active").and_then(|value| value.as_u64()),
    }
    .unwrap_or(0);
    active != 0 && active != u64::from(slot)
}

/// Whether the last face sighting is still within the avatar fallback grace.
fn face_grace_active(last_face: Option<Instant>, now: Instant, fallback_hold_ms: u32) -> bool {
    fallback_hold_ms > 0
        && last_face.is_some_and(|seen| {
            now.duration_since(seen) <= Duration::from_millis(u64::from(fallback_hold_ms))
        })
}

impl Filters {
    /// Passes for targets of `format`. `over_time`: frames are drawn one
    /// after another (the program), so render delays hold pictures back;
    /// otherwise (snapshots) they are skipped.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, over_time: bool) -> Self {
        #[cfg(windows)]
        let _build = gpu.pipeline_build_guard();
        #[cfg(windows)]
        let _span = isocast_diagnostics::gpu_startup_span("pipelines.filters");
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("filters"),
            source: wgpu::ShaderSource::Wgsl(format!("{SHADER}{KERNELS}{}", mask::SHADER).into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("filter"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("filter"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let make = |&entry: &&'static str| {
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            (entry, pipeline)
        };
        #[cfg(windows)]
        let pipelines = if gpu.parallel_warmup() {
            std::thread::scope(|scope| {
                let (a, rest) = PASSES.split_at(PASSES.len() / 3);
                let (b, c) = rest.split_at(rest.len() / 2);
                let a = scope.spawn(move || a.iter().map(make).collect::<Vec<_>>());
                let b = scope.spawn(move || b.iter().map(make).collect::<Vec<_>>());
                let mut out: HashMap<_, _> = c.iter().map(make).collect();
                out.extend(a.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
                out.extend(b.join().unwrap_or_else(|p| std::panic::resume_unwind(p)));
                out
            })
        } else {
            PASSES.iter().map(make).collect()
        };
        #[cfg(not(windows))]
        let pipelines = PASSES.iter().map(make).collect();
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("filter"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let wrap = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("filter wrap"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            format,
            layout,
            pipelines,
            sampler,
            wrap,
            chains: HashMap::new(),
            started: HashMap::new(),
            assets: HashMap::new(),
            asset_generation: 0,
            scene_assets: None,
            blank_image: upload_image(gpu, 1, 1, &[255; 4]).expect("1x1 blank image"),
            blank_table: upload_table(gpu, 1, &[255; 4]).expect("1x1x1 blank table"),
            delays: over_time.then(HashMap::new),
            masks_on: false,
            masks: HashMap::new(),
            mask_generation: 0,
            blank_mask: upload_image(gpu, 1, 1, &[0; 4]).expect("1x1 blank mask"),
            epoch: Time::from_nanos(0),
            shaders: ShaderCache::new(gpu, format),
            shader_frames: HashMap::new(),
            shader_feedback: HashMap::new(),
            spectrum_store: None,
            data: None,
            trackers: HashMap::new(),
            matte: HashMap::new(),
        }
    }

    /// Pre-compile any WGSL shader filters in `filters` on background threads
    /// so they are ready without blocking the compositor hot path.
    pub fn prewarm_shaders(&self, gpu: &Gpu, filters: &[Filter]) {
        for filter in filters.iter().filter(|f| f.enabled) {
            if let FilterKind::Shader(shader) = &filter.kind {
                self.shaders.prewarm(gpu, ShaderKind::Filter, &shader.file);
            }
        }
    }

    /// Give the filters the live mixer's spectrum bands for `spectrum`
    /// filters. Snapshots and previews without a mixer keep silence.
    pub fn set_spectrum(&mut self, store: Arc<SpectrumStore>) {
        self.spectrum_store = Some(store);
    }

    /// Whether source masks read pictures given with
    /// [`Filters::set_mask`] (the program and scene snapshots do), or are
    /// skipped (a source's own preview and ISO file). Turning them off
    /// lets go of their pictures.
    pub fn use_masks(&mut self, on: bool) {
        self.masks_on = on;
        if !on {
            self.masks.clear();
        }
    }

    /// The engine's clock started at `epoch` (mask animations on the
    /// `clock` clock run from it).
    pub fn set_epoch(&mut self, epoch: Time) {
        self.epoch = epoch;
    }

    /// `frame` is mask `key`'s picture from now on: drawn (premultiplied)
    /// on the mask's canvas, submitted before the filters that read it.
    /// `most`, the largest picture it masks, caps the canvas: a 4K mask
    /// over a 1080p camera is drawn at 1080p, which is all it can show
    /// and costs a quarter.
    pub fn set_mask(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        key: MaskKey,
        frame: &GpuFrame,
        own: Option<(u32, u32)>,
        most: Option<(u32, u32)>,
    ) {
        // Its own size, which placement (`fit = none`) reads: a scene's
        // canvas size, though a smaller monitor draws it smaller.
        let own = own.unwrap_or((frame.width, frame.height));
        let own = (own.0.max(1), own.1.max(1));
        let drawn = (frame.width.max(1), frame.height.max(1));
        let size = most.map_or(drawn, |(w, h)| {
            (drawn.0.min(w.max(1)), drawn.1.min(h.max(1)))
        });
        let picture = match self.masks.get_mut(&key) {
            Some(picture) if (picture.texture.width(), picture.texture.height()) == size => {
                picture.size = own;
                &self.masks[&key]
            }
            _ => {
                let texture = match canvas_texture(gpu, self.format, size) {
                    Ok(texture) => texture,
                    Err(err) => {
                        isocast_diagnostics::diagnostic!(
                            "warn";
                            "isocastd: mask texture {}×{} skipped: {err:#}",
                            size.0,
                            size.1
                        );
                        return;
                    }
                };
                self.mask_generation += 1;
                self.masks.insert(
                    key.clone(),
                    MaskPicture {
                        texture,
                        generation: self.mask_generation,
                        size: own,
                    },
                );
                &self.masks[&key]
            }
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let layer = Layer::full(frame, size.0, size.1);
        renderer.encode(
            gpu,
            &mut encoder,
            &picture.texture,
            &[layer],
            size,
            wgpu::Color::TRANSPARENT,
        );
        gpu.queue.submit([encoder.finish()]);
    }

    /// Let go of the pictures of masks `keep` says aren't used any more.
    pub fn retain_masks(&mut self, keep: impl Fn(&MaskKey) -> bool) {
        self.masks.retain(|key, _| keep(key));
    }

    /// On a live program, files are decoded on the scene thread. Keep
    /// the GPU upload lazy, so inactive scenes need no GPU textures.
    /// Snapshots resolve files on demand, as they do for source filters.
    pub(crate) fn adopt_scenes(&mut self, scenes: &[Scene], assets: Option<Arc<SceneAssets>>) {
        self.scene_assets = assets;
        // A colon is never valid in a source id.
        let keep_chain = |key: &str| {
            key.strip_prefix("scene:").is_none_or(|id| {
                scenes
                    .iter()
                    .any(|s| s.id == id && s.filters.iter().any(|f| f.enabled))
            })
        };
        let keep_delay = |owner: &str, fkey: &str| {
            owner.strip_prefix("scene:").is_none_or(|id| {
                scenes.iter().any(|s| {
                    s.id == id
                        && s.filters.iter().any(|f| {
                            f.enabled
                                && f.key() == fkey
                                && matches!(f.kind, FilterKind::RenderDelay(_))
                        })
                })
            })
        };
        let keep_shader = |owner: &str, fkey: &str, file: &str| {
            owner.strip_prefix("scene:").is_none_or(|id| {
                scenes.iter().any(|s| {
                    s.id == id
                        && s.filters.iter().any(|f| {
                            f.enabled
                                && f.key() == fkey
                                && matches!(&f.kind, FilterKind::Shader(sh) if sh.file == file)
                        })
                })
            })
        };
        self.chains.retain(|id, _| keep_chain(id));
        self.started.retain(|id, _| keep_chain(id));
        if let Some(delays) = &mut self.delays {
            delays.retain(|(id, fkey), _| keep_delay(id, fkey));
        }
        self.shader_feedback
            .retain(|(id, fkey), fb| keep_shader(id, fkey, &fb.file));
        self.shader_frames
            .retain(|(id, fkey), st| keep_shader(id, fkey, &st.file));
    }

    /// Forget every picture kept from earlier frames: those render delays
    /// hold back, source masks, and what shaders feed on. They start again
    /// from the next.
    pub(crate) fn forget_pictures(&mut self) {
        if let Some(delays) = &mut self.delays {
            delays.clear();
        }
        self.shader_feedback.clear();
        self.shader_frames.clear();
        for entry in self.matte.values_mut() {
            entry.pending = None;
            entry.last_capture = None;
            entry.frames.clear();
            entry.pair = None;
            entry.mask = None;
            entry.mask_generation = 0;
            entry.uploaded = 0;
            entry.tracker.reset(entry.next_seq);
        }
        for entry in self.trackers.values_mut() {
            entry.pending = None;
            entry.last_capture = None;
        }
        self.masks.clear();
    }

    /// Forget delayed frames, shader feedback/counters, and cached mask
    /// pictures for `id` (a source id or `scene:<id>`). Returns `true` if a
    /// cached mask picture was removed.
    pub(crate) fn forget_source(&mut self, id: &str) -> bool {
        if let Some(delays) = &mut self.delays
            && !delays.is_empty()
        {
            delays.retain(|(src, _), _| src != id);
        }
        if !self.shader_feedback.is_empty() {
            self.shader_feedback.retain(|(src, _), _| src != id);
        }
        if !self.shader_frames.is_empty() {
            self.shader_frames.retain(|(src, _), _| src != id);
        }
        self.trackers.retain(|(src, _), _| src != id);
        self.matte.retain(|(src, _), _| src != id);
        let before = self.masks.len();
        if before > 0 {
            let scene_id = id.strip_prefix("scene:");
            self.masks.retain(|key, _| match key {
                MaskKey::Source(src) => src != id,
                MaskKey::Scene(scene) => scene_id != Some(scene.as_str()),
            });
        }
        self.masks.len() != before
    }

    /// Drop canvases, start time, delays, and shader state for `id` once all
    /// of its filters are disabled or produce no passes.
    fn drop_chain(&mut self, id: &str) {
        self.chains.remove(id);
        self.started.remove(id);
        if let Some(delays) = &mut self.delays
            && !delays.is_empty()
        {
            delays.retain(|(src, _), _| src != id);
        }
        if !self.shader_feedback.is_empty() {
            self.shader_feedback.retain(|(src, _), _| src != id);
        }
        if !self.shader_frames.is_empty() {
            self.shader_frames.retain(|(src, _), _| src != id);
        }
        self.trackers.retain(|(src, _), _| src != id);
        self.matte.retain(|(src, _), _| src != id);
    }

    /// Release source filter chains, start times, and render-delay buffers for
    /// sources or delay filters no longer active (leaving `scene:*` keys to
    /// [`Self::adopt_scenes`]).
    pub(crate) fn retain_sources(
        &mut self,
        keep_source: impl Fn(&str) -> bool,
        keep_delay: impl Fn(&str, &str) -> bool,
    ) {
        self.chains
            .retain(|id, _| id.starts_with("scene:") || keep_source(id));
        self.started
            .retain(|id, _| id.starts_with("scene:") || keep_source(id));
        if let Some(delays) = &mut self.delays {
            delays.retain(|(id, fkey), _| id.starts_with("scene:") || keep_delay(id, fkey));
        }
        self.trackers
            .retain(|(id, _), _| id.starts_with("scene:") || keep_source(id));
        self.matte
            .retain(|(id, _), _| id.starts_with("scene:") || keep_source(id));
    }

    /// Release cached GPU filter assets (images and LUTs, including failed
    /// loads) not referenced by any enabled filter in `filters`.
    pub(crate) fn retain_assets<'a>(&mut self, filters: impl IntoIterator<Item = &'a Filter>) {
        if self.assets.is_empty() {
            return;
        }
        let wanted: HashSet<File> = filters
            .into_iter()
            .filter(|f| f.enabled)
            .filter_map(File::of)
            .collect();
        self.assets.retain(|file, _| wanted.contains(file));
    }

    /// Reset WGSL `globals.frame` counters so snapshots stay deterministic.
    pub(crate) fn reset_shader_frames(&mut self) {
        self.shader_frames.clear();
    }

    /// Release transient per-snapshot state (masks, shader frame counters,
    /// feedback, chains, and start times) while keeping compiled pipelines.
    pub(crate) fn reset_snapshot_state(&mut self) {
        self.use_masks(false);
        self.shader_frames.clear();
        self.shader_feedback.clear();
        self.chains.clear();
        self.started.clear();
    }

    /// Release per-source WGSL shader feedback textures, frame counters, and
    /// cached pipeline entries (including failed ones) for sources and shader
    /// files no longer referenced by the active setup (leaving scene filter
    /// keys to [`Self::adopt_scenes`]).
    pub fn retain_shader_state(
        &mut self,
        keep_source: impl Fn(&str) -> bool,
        keep_file: impl Fn(&str) -> bool,
    ) {
        self.shader_feedback.retain(|(src, _), fb| {
            (src.starts_with("scene:") || keep_source(src)) && keep_file(&fb.file)
        });
        self.shader_frames.retain(|(src, _), st| {
            (src.starts_with("scene:") || keep_source(src)) && keep_file(&st.file)
        });
        self.shaders.retain(|_, file| keep_file(file));
    }

    /// `file` on the GPU, loaded on first use and refreshed when its
    /// preloaded (or snapshot) file stamp changes; `None` (said once per
    /// stamp) if it can't be loaded.
    fn asset(&mut self, gpu: &Gpu, file: &File) -> Option<&Asset> {
        let preloaded = self
            .scene_assets
            .as_ref()
            .and_then(|assets| assets.0.get(file));
        let expected_stamp = match preloaded {
            Some(entry) => Some(entry.stamp),
            None if self.delays.is_none() => Some(asset_stamp(file)),
            None => None,
        };
        let needs_load = match self.assets.get(file) {
            None => true,
            Some(cached) => expected_stamp.is_some_and(|stamp| cached.stamp != stamp),
        };
        if needs_load {
            let (stamp, uploaded) = if let Some(entry) = preloaded {
                let uploaded = entry.decoded.as_ref().and_then(|asset| match asset.upload(gpu) {
                    Ok(uploaded) => Some(uploaded),
                    Err(err) => {
                        isocast_diagnostics::diagnostic!("warn"; "isocastd: a filter asset is skipped: {err:#}");
                        None
                    }
                });
                (entry.stamp, uploaded)
            } else {
                let stamp = expected_stamp.unwrap_or_else(|| asset_stamp(file));
                let uploaded = match load_asset(file).and_then(|asset| asset.upload(gpu)) {
                    Ok(asset) => Some(asset),
                    Err(err) => {
                        isocast_diagnostics::diagnostic!("warn"; "isocastd: a filter is skipped: {err:#}");
                        None
                    }
                };
                (stamp, uploaded)
            };
            self.asset_generation = self.asset_generation.wrapping_add(1).max(1);
            self.assets.insert(
                file.clone(),
                CachedAsset {
                    stamp,
                    generation: self.asset_generation,
                    asset: uploaded,
                },
            );
        }
        self.assets
            .get(file)
            .and_then(|cached| cached.asset.as_ref())
    }

    /// Share the engine data store so face trackers can publish face keys.
    pub fn set_data(&mut self, data: Arc<DataStore>) {
        self.data = Some(data);
    }

    fn face_crop_rect(&mut self, id: &str, index: usize, size: (u32, u32)) -> [f32; 4] {
        let Some(entry) = self.trackers.get_mut(&(id.to_string(), index)) else {
            return [0.0, 0.0, 1.0, 1.0];
        };
        let state = entry.tracker.state();
        let now = Instant::now();
        let bbox = state.bbox.filter(|_| {
            state.last_seen.is_some_and(|seen| {
                now.duration_since(seen) <= Duration::from_millis(u64::from(entry.hold_ms))
            })
        });
        if bbox.is_none()
            && entry.fallback_hold_ms > 0
            && face_grace_active(entry.last_face, now, entry.fallback_hold_ms)
        {
            // During startup grace (before any face was found) show a
            // centered square cover crop instead of stretching the frame.
            if entry.square
                && entry.current == [0.0, 0.0, 1.0, 1.0]
                && entry.target == [0.0, 0.0, 1.0, 1.0]
            {
                let goal = floating_face_target_at(None, None, entry.face_fraction, size);
                entry.target = goal;
                entry.current = goal;
            }
            entry.last_frame = Some(now);
            return entry.current;
        }
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let center = bbox
            .zip(state.landmarks)
            .map(|(boxed, landmarks)| landmarks.head_center(&boxed, aspect));
        let goal = if entry.square {
            floating_face_target_at(bbox, center, entry.face_fraction, size)
        } else {
            face_crop_target_at(bbox, center, entry.face_fraction, size)
        };
        let (target, locked) = stabilize_face_target(
            entry.mode,
            entry.target,
            entry.locked,
            goal,
            bbox.is_some(),
            entry.deadband,
            entry.force_target,
        );
        entry.target = target;
        entry.locked = locked;
        entry.force_target = false;
        let dt = entry.last_frame.map_or(1.0 / 30.0, |last| {
            now.duration_since(last).as_secs_f32().clamp(0.001, 0.25)
        });
        entry.last_frame = Some(now);
        let tau = face_crop_time_constant(
            entry.mode,
            entry.smoothing,
            face_crop_error(entry.current, target),
        );
        let alpha = 1.0 - (-dt / tau).exp();
        for (slot, goal) in entry.current.iter_mut().zip(target) {
            let next = *slot + (goal - *slot) * alpha;
            // Settle exactly on the target so a still face stops moving
            // instead of drifting by sub-pixel amounts forever.
            *slot = if (goal - next).abs() < 0.0002 {
                goal
            } else {
                next
            };
        }
        entry.current
    }

    /// Whether the face tracker at `index` currently has a face, held for
    /// its hold time after the last sighting. This is the state trickled down
    /// the ordered filter chain as `crop_rect.face.x`.
    fn face_found(&mut self, id: &str, index: usize) -> bool {
        let now = Instant::now();
        let Some(entry) = self.trackers.get_mut(&(id.to_string(), index)) else {
            return false;
        };
        let fresh_hold = Duration::from_millis(u64::from(entry.hold_ms));
        let state = entry.tracker.state();
        let fresh = state.bbox.is_some()
            && state
                .last_seen
                .is_some_and(|seen| now.duration_since(seen) <= fresh_hold);
        if fresh {
            entry.last_face = Some(now);
            return true;
        }
        face_grace_active(entry.last_face, now, entry.fallback_hold_ms)
    }

    /// Which enabled filters own a detector and which provider each Face
    /// Avatar Fallback reads.
    fn face_chain_plan(filters: &[Filter]) -> FaceChainPlan {
        let mut trackers = Vec::new();
        let mut providers = HashMap::new();
        let mut provider = None;
        for (index, filter) in filters.iter().enumerate().filter(|(_, f)| f.enabled) {
            match &filter.kind {
                FilterKind::FaceCrop(_) => {
                    provider = Some(index);
                    trackers.push((index, false));
                }
                FilterKind::FloatingFace(settings) if settings.face_detection => {
                    provider = Some(index);
                    trackers.push((index, false));
                }
                FilterKind::FaceAvatar(_) => {
                    if let Some(existing) = provider {
                        providers.insert(index, Some(existing));
                    } else {
                        provider = Some(index);
                        trackers.push((index, true));
                        providers.insert(index, Some(index));
                    }
                }
                _ => {}
            }
        }
        (trackers, providers)
    }

    fn prepare_face_trackers(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        id: &str,
        frame: &GpuFrame,
        filters: &[Filter],
    ) {
        // Face Crop always owns a YuNet tracker. Face Avatar Fallback reuses
        // an earlier Face Crop/Fall/Fallback provider in the ordered chain;
        // without a provider it runs its own detector and exposes face-found
        // for later filters.
        let (plan, _) = Self::face_chain_plan(filters);
        let mut active = Vec::new();
        for (index, filter) in filters
            .iter()
            .enumerate()
            .filter(|(_, filter)| filter.enabled)
        {
            match &filter.kind {
                FilterKind::FaceCrop(settings) => {
                    active.push(TrackerSpec {
                        index,
                        threshold: settings.threshold,
                        detect_fps: settings.detect_fps.max(1),
                        smoothing: settings.smoothing,
                        hold_ms: settings.hold_ms,
                        fallback_hold_ms: settings.hold_ms,
                        face_fraction: settings.effective_face_fraction(),
                        deadband: settings.deadband,
                        mode: settings.mode,
                        avatar: false,
                        square: false,
                        reference: None,
                        face_model: FaceModel::Builtin,
                    });
                }
                FilterKind::FaceAvatar(settings) if plan.contains(&(index, true)) => {
                    active.push(TrackerSpec {
                        index,
                        threshold: settings.threshold,
                        detect_fps: settings.detect_fps.max(1),
                        smoothing: 0.12,
                        hold_ms: settings.hold_ms,
                        fallback_hold_ms: settings.hold_ms,
                        face_fraction: 0.62,
                        deadband: 0.03,
                        mode: FaceCropMode::default(),
                        avatar: true,
                        square: false,
                        reference: None,
                        face_model: FaceModel::Builtin,
                    });
                }
                FilterKind::FloatingFace(settings) if settings.face_detection => {
                    active.push(TrackerSpec {
                        index,
                        threshold: settings.threshold,
                        detect_fps: settings.detect_fps.max(1),
                        smoothing: settings.smoothing,
                        hold_ms: settings.hold_ms,
                        fallback_hold_ms: settings.fallback_hold_ms,
                        face_fraction: settings.face_fraction,
                        deadband: settings.deadband,
                        mode: settings.mode,
                        avatar: false,
                        square: true,
                        reference: settings.face_lookup.then(|| settings.avatar.clone()),
                        face_model: settings.face_model,
                    });
                }
                _ => {}
            }
        }
        self.trackers.retain(|(source, index), entry| {
            source.as_str() != id
                || active.iter().any(|spec| {
                    spec.index == *index
                        && entry.avatar == spec.avatar
                        && entry.square == spec.square
                        && entry.reference == spec.reference
                        && entry.face_model == spec.face_model
                        && (entry.threshold - spec.threshold).abs() < f32::EPSILON
                })
        });
        if active.is_empty() {
            return;
        }
        let data = self.data.clone();
        for spec in active {
            let key = (id.to_string(), spec.index);
            let entry = self.trackers.entry(key).or_insert_with(|| TrackerEntry {
                tracker: FaceTracker::spawn(
                    id.to_string(),
                    data.clone(),
                    spec.threshold,
                    spec.reference.clone(),
                    spec.face_model,
                ),
                threshold: spec.threshold,
                mode: spec.mode,
                detect_fps: spec.detect_fps,
                smoothing: spec.smoothing,
                deadband: spec.deadband,
                hold_ms: spec.hold_ms,
                fallback_hold_ms: spec.fallback_hold_ms,
                face_fraction: spec.face_fraction,
                pending: None,
                last_capture: None,
                last_frame: None,
                target: [0.0, 0.0, 1.0, 1.0],
                locked: false,
                force_target: false,
                current: [0.0, 0.0, 1.0, 1.0],
                avatar: spec.avatar,
                square: spec.square,
                reference: spec.reference.clone(),
                face_model: spec.face_model,
                // Start with a grace window so startup detection does not
                // flash the avatar before the first face result arrives.
                last_face: Some(Instant::now()),
            });
            if (entry.face_fraction - spec.face_fraction).abs() > f32::EPSILON {
                entry.face_fraction = spec.face_fraction;
                entry.force_target = true;
                entry.locked = false;
            }
            if entry.mode != spec.mode {
                entry.mode = spec.mode;
                entry.locked = false;
                entry.force_target = true;
            }
            entry.detect_fps = spec.detect_fps;
            entry.smoothing = spec.smoothing;
            entry.deadband = spec.deadband;
            entry.hold_ms = spec.hold_ms;
            entry.fallback_hold_ms = spec.fallback_hold_ms;
        }
        let any_pending = self
            .trackers
            .iter()
            .any(|((source, _), entry)| source.as_str() == id && entry.pending.is_some());
        if any_pending {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        let now = Instant::now();
        for ((source, _), entry) in self.trackers.iter_mut() {
            if source.as_str() != id {
                continue;
            }
            if let Some(pending) = entry.pending.take() {
                match pending.result.try_recv() {
                    Ok(Ok(())) => {
                        let slice = pending.buffer.slice(..);
                        if let Ok(mapped) = slice.get_mapped_range() {
                            let row = pending.row_bytes as usize;
                            let width_bytes = pending.width * 4;
                            let mut bgra = Vec::with_capacity(width_bytes * pending.height);
                            for y in 0..pending.height {
                                let start = y * row;
                                bgra.extend_from_slice(&mapped[start..start + width_bytes]);
                            }
                            drop(mapped);
                            let _ = entry.tracker.submit(bgra);
                        }
                        pending.buffer.unmap();
                    }
                    Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {}
                    Err(mpsc::TryRecvError::Empty) => entry.pending = Some(pending),
                }
            }
            if entry.pending.is_some() {
                continue;
            }
            let interval = Duration::from_secs_f32(1.0 / entry.detect_fps as f32);
            if entry
                .last_capture
                .is_some_and(|last| now.duration_since(last) < interval)
            {
                continue;
            }
            entry.last_capture = Some(now);
            entry.pending = Some(begin_vision_capture(
                gpu,
                renderer,
                frame,
                INPUT_WIDTH as u32,
                INPUT_HEIGHT as u32,
                false,
                0,
            ));
        }
    }

    fn copy_matte_frame(gpu: &Gpu, renderer: &Renderer, frame: &GpuFrame) -> GpuFrame {
        let width = frame.width;
        let height = frame.height;
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("matte delayed frame"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: renderer.format(),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let layer = Layer::full(frame, width, height);
        renderer.encode(
            gpu,
            &mut encoder,
            &texture,
            &[layer],
            (width, height),
            wgpu::Color::TRANSPARENT,
        );
        gpu.queue.submit([encoder.finish()]);
        GpuFrame {
            width,
            height,
            pixels: GpuPixels::Premultiplied(texture),
        }
    }

    fn prepare_matte_trackers(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        id: &str,
        frame: &GpuFrame,
        filters: &[Filter],
    ) -> Option<GpuFrame> {
        let mut active: Vec<(usize, u32, f32, BackgroundRemovalBackend)> = Vec::new();
        for (index, filter) in filters
            .iter()
            .enumerate()
            .filter(|(_, filter)| filter.enabled)
        {
            if let FilterKind::BackgroundProcessing(settings) = &filter.kind {
                active.push((
                    index,
                    settings.fps.max(1),
                    settings.temporal,
                    settings.backend,
                ));
            }
        }
        self.matte.retain(|(source, index), entry| {
            source.as_str() != id
                || active.iter().any(|(i, fps, temporal, backend)| {
                    i == index
                        && entry.fps == *fps
                        && (entry.temporal - *temporal).abs() < f32::EPSILON
                        && entry.backend == *backend
                })
        });
        if active.is_empty() {
            return None;
        }
        for (index, fps, temporal, backend) in active {
            let key = (id.to_string(), index);
            self.matte.entry(key).or_insert_with(|| MatteEntry {
                tracker: MatteTracker::spawn(temporal, backend),
                fps,
                temporal,
                backend,
                pending: None,
                last_capture: None,
                mask: None,
                mask_generation: 0,
                uploaded: 0,
                next_seq: 1,
                frames: VecDeque::new(),
                pair: None,
            });
        }
        let any_pending = self
            .matte
            .iter()
            .any(|((source, _), entry)| source.as_str() == id && entry.pending.is_some());
        if any_pending {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        let now = Instant::now();
        for ((source, _), entry) in self.matte.iter_mut() {
            if source.as_str() != id {
                continue;
            }
            if let Some(pending) = entry.pending.take() {
                match pending.result.try_recv() {
                    Ok(Ok(())) => {
                        let slice = pending.buffer.slice(..);
                        if let Ok(mapped) = slice.get_mapped_range() {
                            let row = pending.row_bytes as usize;
                            let width_bytes = pending.width * 4;
                            let mut bgra = Vec::with_capacity(width_bytes * pending.height);
                            for y in 0..pending.height {
                                let start = y * row;
                                bgra.extend_from_slice(&mapped[start..start + width_bytes]);
                            }
                            drop(mapped);
                            let _ = entry.tracker.submit(pending.seq, bgra);
                        }
                        pending.buffer.unmap();
                    }
                    Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {}
                    Err(mpsc::TryRecvError::Empty) => entry.pending = Some(pending),
                }
            }
            if let Some((alpha, generation)) = entry.tracker.latest(entry.uploaded) {
                let position = entry.frames.iter().position(|(seq, _)| *seq == generation);
                if let Some(position) = position {
                    let size = MASK_SIZE as u32;
                    if entry.mask.is_none() {
                        entry.mask = Some(gpu.device.create_texture(&wgpu::TextureDescriptor {
                            label: Some("matte mask"),
                            size: wgpu::Extent3d {
                                width: size,
                                height: size,
                                depth_or_array_layers: 1,
                            },
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            view_formats: &[],
                        }));
                    }
                    if let Some(texture) = &entry.mask {
                        let mut pixels = vec![0u8; MASK_SIZE * MASK_SIZE * 4];
                        for (index, value) in alpha.iter().enumerate() {
                            let at = index * 4;
                            pixels[at] = *value;
                            pixels[at + 1] = *value;
                            pixels[at + 2] = *value;
                            pixels[at + 3] = 255;
                        }
                        gpu.queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &pixels,
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(size * 4),
                                rows_per_image: Some(size),
                            },
                            wgpu::Extent3d {
                                width: size,
                                height: size,
                                depth_or_array_layers: 1,
                            },
                        );
                    }
                    entry.mask_generation = generation;
                    let mut matched = None;
                    for _ in 0..=position {
                        if let Some((seq, delayed)) = entry.frames.pop_front()
                            && seq == generation
                        {
                            matched = Some(delayed);
                        }
                    }
                    if matched.is_some() {
                        entry.pair = matched;
                    }
                }
                entry.uploaded = generation;
            }
            if entry.pending.is_some() {
                continue;
            }
            let interval = Duration::from_secs_f32(1.0 / entry.fps as f32);
            if entry
                .last_capture
                .is_some_and(|last| now.duration_since(last) < interval)
            {
                continue;
            }
            entry.last_capture = Some(now);
            let (width, height) = entry.tracker.capture_size();
            let seq = entry.next_seq;
            entry.next_seq += 1;
            let delayed = Self::copy_matte_frame(gpu, renderer, frame);
            entry.frames.push_back((seq, delayed));
            while entry.frames.len() > 24 {
                entry.frames.pop_front();
            }
            entry.pending = Some(begin_vision_capture(
                gpu,
                renderer,
                frame,
                width as u32,
                height as u32,
                entry.tracker.letterboxed(),
                seq,
            ));
        }
        self.matte
            .iter()
            .filter(|((source, _), entry)| source.as_str() == id && entry.pair.is_some())
            .max_by_key(|(_, entry)| entry.uploaded)
            .and_then(|(_, entry)| entry.pair.clone())
    }

    /// `frame` of source `id`, shown at `at`, with its enabled `filters`
    /// applied in order; `frame` itself if none is on. `renderer` draws
    /// for targets of this format.
    pub fn apply(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        id: &str,
        frame: GpuFrame,
        filters: &[Filter],
        at: Time,
    ) -> GpuFrame {
        if !filters.iter().any(|filter| filter.enabled) {
            self.drop_chain(id);
            return frame;
        }
        if !filters
            .iter()
            .any(|filter| filter.enabled && focus_applies(filter, self.data.as_deref()))
        {
            return frame;
        }
        self.prepare_face_trackers(gpu, renderer, id, &frame, filters);
        let paired = self.prepare_matte_trackers(gpu, renderer, id, &frame, filters);
        let frame = paired.unwrap_or(frame);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let size = (frame.width, frame.height);
        let Some(texture) = self.encode_chain(
            gpu,
            &mut encoder,
            id,
            size,
            filters,
            at,
            |encoder, target| {
                let layer = Layer::full(&frame, size.0, size.1);
                renderer.encode(
                    gpu,
                    encoder,
                    target,
                    &[layer],
                    size,
                    wgpu::Color::TRANSPARENT,
                );
            },
        ) else {
            return frame;
        };
        gpu.queue.submit([encoder.finish()]);
        GpuFrame {
            width: texture.width(),
            height: texture.height(),
            pixels: GpuPixels::Premultiplied(texture),
        }
    }

    /// Draw the input straight into the first canvas, then run each pass
    /// in the same encoder. With no active passes, leave drawing to the
    /// caller. Scene inputs are already composited with premultiplied alpha.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode_chain(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        id: &str,
        size: (u32, u32),
        filters: &[Filter],
        at: Time,
        draw: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::Texture),
    ) -> Option<wgpu::Texture> {
        let started = match self.started.get(id) {
            Some(&started) => started,
            None => {
                self.started.insert(id.to_string(), at);
                at
            }
        };
        let clock = Clock {
            at,
            started,
            epoch: self.epoch,
            // Snapshots show mask animations as they start.
            still: self.delays.is_none(),
        };
        let mut sizes = vec![size];
        let mut passes: Vec<(String, Pass)> = Vec::new();
        let data = self.data.clone();
        // The canvas a run of masks started from (for `combine`).
        let mut run: Option<usize> = None;
        // Face-found producer for the ordered enabled filter chain, consumed
        // and passed on by later Face Avatar Fallback and other filters.
        let (_, face_plan) = Self::face_chain_plan(filters);
        let mut face_provider: Option<usize> = None;
        let unique_key = |passes: &[(String, Pass)], filter: &Filter, raw_idx: usize| {
            let base = filter.key();
            if passes.iter().any(|(k, _)| k == base) {
                format!("{base}#{raw_idx}")
            } else {
                base.to_string()
            }
        };
        for (raw_idx, filter) in filters
            .iter()
            .enumerate()
            .filter(|(_, filter)| filter.enabled && focus_applies(filter, data.as_deref()))
        {
            let index = raw_idx;
            let size = sizes[sizes.len() - 1];
            if let FilterKind::Shader(shader) = &filter.kind {
                let sync = self.delays.is_none();
                let Some(compiled) =
                    self.shaders
                        .get_or_compile(gpu, ShaderKind::Filter, &shader.file, sync)
                else {
                    continue;
                };
                let fkey = unique_key(&passes, filter, raw_idx);
                run = None;
                sizes.push(size);
                passes.push((
                    fkey,
                    Pass {
                        entry: "shader",
                        params: [[0.0; 4]; PARAMS],
                        size,
                        file: None,
                        delay: None,
                        mask: None,
                        base: 0,
                        shader: Some(ShaderPass {
                            file: shader.file.clone(),
                            compiled,
                            params: shader.params.clone(),
                            feedback: shader.feedback,
                        }),
                        spectrum: None,
                        live_rect: [0.0, 0.0, 1.0, 1.0],
                        face: None,
                        matte: None,
                    },
                ));
                continue;
            }
            let Some(mut pass) = pass(&filter.kind, size, &clock) else {
                continue;
            };
            if let FilterKind::BackgroundProcessing(settings) = &filter.kind
                && settings.mode == BackgroundProcessingMode::Blur
            {
                let base = passes.len();
                let radius = settings.blur;
                let horizontal = Pass {
                    entry: "blur_h",
                    params: [[radius, 0.0, 0.0, 0.0]; PARAMS],
                    size,
                    file: None,
                    delay: None,
                    mask: None,
                    base: 0,
                    shader: None,
                    spectrum: None,
                    live_rect: [0.0, 0.0, 1.0, 1.0],
                    face: None,
                    matte: None,
                };
                sizes.push(size);
                passes.push((String::new(), horizontal));
                let composite = Pass {
                    entry: "matte_blur_v",
                    params: [[settings.feather, settings.threshold, 0.0, radius]; PARAMS],
                    size,
                    file: None,
                    delay: None,
                    mask: None,
                    base,
                    shader: None,
                    spectrum: None,
                    live_rect: [0.0, 0.0, 1.0, 1.0],
                    face: None,
                    matte: Some(index),
                };
                sizes.push(size);
                passes.push((String::new(), composite));
                continue;
            }
            let mut keep_face_provider = true;
            match &filter.kind {
                FilterKind::FaceCrop(_) => {
                    pass.live_rect = self.face_crop_rect(id, index, size);
                    face_provider = Some(index);
                }
                FilterKind::FloatingFace(settings) if settings.face_detection => {
                    pass.live_rect = self.face_crop_rect(id, index, size);
                    face_provider = Some(index);
                }
                FilterKind::FloatingFace(_) => {
                    pass.live_rect = [0.0, 0.0, 1.0, 1.0];
                    pass.face = None;
                    keep_face_provider = false;
                }
                FilterKind::FaceAvatar(_) => {
                    // Reuse the earlier Face Crop/Fallback provider, or this
                    // filter's own tracker when none came before it.
                    face_provider = face_plan.get(&index).copied().flatten();
                }
                _ => {}
            }
            if keep_face_provider {
                pass.face = face_provider;
            }
            if matches!(filter.kind, FilterKind::BackgroundProcessing(_)) {
                pass.matte = Some(index);
            }
            if pass.delay.is_some() && self.delays.is_none() {
                continue;
            }
            if let (Some(key), FilterKind::SourceMask(settings)) = (&pass.mask, &filter.kind) {
                if !self.masks_on {
                    continue;
                }
                // Until its picture comes, the mask (blank) shows nothing.
                let picture = self.masks.get(key);
                let mask_size = picture.map_or((1, 1), |picture| picture.size);
                pass.params = mask::source(settings, size, mask_size, &clock).params;
                // No picture yet: nothing shows, whatever its invert,
                // threshold or combine (it fails closed).
                if picture.is_none() {
                    pass.params[2][1] = 1.0;
                }
            }
            if pass.entry.ends_with("_mask") && pass.entry != "image_mask" {
                pass.base = *run.get_or_insert(sizes.len() - 1);
            } else {
                run = None;
            }
            if let Some(file) = &pass.file {
                match self.asset(gpu, file) {
                    // A missing avatar still lets the face picture render;
                    // other image passes are skipped so size stays unchanged.
                    None if matches!(pass.entry, "floating_face" | "face_avatar") => {
                        pass.file = None;
                    }
                    None => continue,
                    Some(Asset::Image(image)) => {
                        if pass.entry == "floating_face" {
                            pass.params[3][1] = 1.0;
                        } else if pass.params[2] == [0.0; 4] {
                            pass.params[2] = cover(pass.size, (image.width(), image.height()));
                        }
                    }
                    Some(Asset::Table { size, domain, .. }) => {
                        pass.params[0][1] = *size as f32;
                        pass.params[1] = [domain[0][0], domain[0][1], domain[0][2], 0.0];
                        pass.params[2] = [domain[1][0], domain[1][1], domain[1][2], 0.0];
                    }
                }
            }
            let fkey = if pass.delay.is_some() {
                unique_key(&passes, filter, raw_idx)
            } else {
                String::new()
            };
            sizes.push(pass.size);
            passes.push((fkey, pass));
        }
        if passes.is_empty() {
            self.drop_chain(id);
            return None;
        }
        if !self.shader_feedback.is_empty() {
            self.shader_feedback.retain(|(src, fkey), fb| {
                src != id
                    || passes.iter().any(|(k, p)| {
                        k == fkey && p.shader.as_ref().is_some_and(|s| s.file == fb.file)
                    })
            });
        }
        if !self.shader_frames.is_empty() {
            self.shader_frames.retain(|(src, fkey), st| {
                src != id
                    || passes.iter().any(|(k, p)| {
                        k == fkey && p.shader.as_ref().is_some_and(|s| s.file == st.file)
                    })
            });
        }
        if let Some(delays) = &mut self.delays
            && !delays.is_empty()
        {
            delays.retain(|(src, fkey), _| {
                src != id || passes.iter().any(|(k, p)| k == fkey && p.delay.is_some())
            });
        }
        let format = self.format;
        let chain = self.chains.entry(id.to_string()).or_default();
        let fits = chain.canvases.len() == sizes.len()
            && (chain.canvases.iter())
                .zip(&sizes)
                .all(|(canvas, &size)| (canvas.width(), canvas.height()) == size);
        if !fits {
            let made: Result<Vec<wgpu::Texture>> = sizes
                .iter()
                .map(|&size| canvas_texture(gpu, format, size))
                .collect();
            match made {
                Ok(canvases) => {
                    chain.canvases = canvases;
                    chain.bound.clear();
                }
                Err(err) => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: filter chain on {id:?} skipped: {err:#}"
                    );
                    return None;
                }
            }
        }
        let canvases = chain.canvases.clone();
        draw(encoder, &canvases[0]);
        for (i, (fkey, pass)) in passes.iter().enumerate() {
            if let Some(shader) = &pass.shader {
                let key = (id.to_string(), fkey.clone());
                let over_time = self.delays.is_some();
                let (frame_idx, duplicate_at) = match self.shader_frames.get(&key) {
                    Some(st) if st.file == shader.file => {
                        if over_time && st.last_at == Some(at) {
                            (st.frame.wrapping_sub(1), true)
                        } else {
                            (st.frame, false)
                        }
                    }
                    _ => {
                        self.shader_feedback.remove(&key);
                        (0, false)
                    }
                };
                let seconds = clock.at.saturating_since(clock.started).as_secs_f32();
                let (w, h) = pass.size;
                let globals = ShaderGlobals {
                    size: [w as f32, h as f32],
                    texel: [1.0 / (w.max(1) as f32), 1.0 / (h.max(1) as f32)],
                    time: seconds,
                    frame: frame_idx,
                    progress: 0.0,
                };
                let needs_feedback = (shader.feedback || shader.compiled.uses_prev) && over_time;
                if needs_feedback {
                    let fits = self.shader_feedback.get(&key).is_some_and(|fb| {
                        fb.file == shader.file
                            && (fb.texture.width(), fb.texture.height()) == pass.size
                    });
                    // A second draw at the same `at` (e.g. Studio Mode or a
                    // shared scene mask) must reuse frame `at`'s output rather
                    // than feeding `at` back into itself as `prev`.
                    if duplicate_at && fits {
                        let prev = &self.shader_feedback[&key].texture;
                        encoder.copy_texture_to_texture(
                            prev.as_image_copy(),
                            canvases[i + 1].as_image_copy(),
                            canvases[i + 1].size(),
                        );
                        continue;
                    }
                    if !fits {
                        let Ok(fb) = canvas_texture(gpu, format, pass.size) else {
                            self.shader_feedback.remove(&key);
                            self.shaders.encode_filter(
                                gpu,
                                encoder,
                                &shader.compiled,
                                &canvases[i],
                                &self.blank_mask,
                                &canvases[i + 1],
                                globals,
                                &shader.params,
                            );
                            if !duplicate_at {
                                self.shader_frames.insert(
                                    key,
                                    ShaderFrameState {
                                        file: shader.file.clone(),
                                        frame: frame_idx.wrapping_add(1),
                                        last_at: Some(at),
                                    },
                                );
                            }
                            continue;
                        };
                        encoder.copy_texture_to_texture(
                            canvases[i].as_image_copy(),
                            fb.as_image_copy(),
                            canvases[i].size(),
                        );
                        self.shader_feedback.insert(
                            key.clone(),
                            ShaderFeedback {
                                file: shader.file.clone(),
                                texture: fb,
                            },
                        );
                    }
                    let prev_tex = &self
                        .shader_feedback
                        .get(&key)
                        .expect("inserted above")
                        .texture;
                    self.shaders.encode_filter(
                        gpu,
                        encoder,
                        &shader.compiled,
                        &canvases[i],
                        prev_tex,
                        &canvases[i + 1],
                        globals,
                        &shader.params,
                    );
                    encoder.copy_texture_to_texture(
                        canvases[i + 1].as_image_copy(),
                        prev_tex.as_image_copy(),
                        canvases[i + 1].size(),
                    );
                } else {
                    self.shader_feedback.remove(&key);
                    self.shaders.encode_filter(
                        gpu,
                        encoder,
                        &shader.compiled,
                        &canvases[i],
                        &self.blank_mask,
                        &canvases[i + 1],
                        globals,
                        &shader.params,
                    );
                }
                if !duplicate_at {
                    self.shader_frames.insert(
                        key,
                        ShaderFrameState {
                            file: shader.file.clone(),
                            frame: frame_idx.wrapping_add(1),
                            last_at: over_time.then_some(at),
                        },
                    );
                }
                continue;
            }
            match pass.delay {
                Some(delay) => {
                    let key = (id.to_string(), fkey.clone());
                    self.hold_back(gpu, encoder, key, at, delay, &canvases[i], &canvases[i + 1]);
                }
                None => {
                    let group = self.bind(gpu, id, i, pass, &canvases[i], &canvases[pass.base]);
                    encode_pass(
                        encoder,
                        pass.entry,
                        &self.pipelines[pass.entry],
                        &group,
                        &canvases[i + 1],
                    );
                }
            }
        }
        canvases.last().cloned()
    }

    /// Keep a copy of `from`, drawn for `at`, and copy into `to` the
    /// picture held from `delay` earlier (the oldest until there is one),
    /// bounded across all delay passes by [`MAX_DELAY_BYTES`].
    #[allow(clippy::too_many_arguments)]
    fn hold_back(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        key: (String, String),
        at: Time,
        delay: Duration,
        from: &wgpu::Texture,
        to: &wgpu::Texture,
    ) {
        let format = self.format;
        let Some(delays) = self.delays.as_mut() else {
            return;
        };
        let size = (from.width(), from.height());
        let slot_bytes = texture_bytes(size.0, size.1);
        if slot_bytes > MAX_DELAY_BYTES {
            delays.remove(&key);
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), to.size());
            return;
        }
        let fits = |texture: &wgpu::Texture| (texture.width(), texture.height()) == size;
        let due = at - delay;
        let (need_push, reused) = {
            let held = delays.entry(key.clone()).or_default();
            if held.held.iter().any(|(_, texture)| !fits(texture)) {
                *held = Delay::default();
            } else {
                held.spare.retain(fits);
            }
            while held.held.len() > 1 && held.held[1].0 <= due {
                let (_, texture) = held.held.pop_front().expect("two held");
                held.spare.push(texture);
            }
            // A picture is drawn more than once for the same time during a
            // fade; keep one copy.
            let need_push = held.held.back().is_none_or(|(time, _)| *time < at);
            let reused = if need_push { held.spare.pop() } else { None };
            (need_push, reused)
        };
        if need_push {
            let copy = match reused {
                Some(texture) => texture,
                None => {
                    let mut total: usize = delays.values().map(Delay::bytes).sum();
                    let mut recycled = None;
                    while total.saturating_add(slot_bytes) > MAX_DELAY_BYTES {
                        if let Some(spare) = delays.values_mut().find_map(|d| d.spare.pop()) {
                            total =
                                total.saturating_sub(texture_bytes(spare.width(), spare.height()));
                            continue;
                        }
                        let victim = delays
                            .iter()
                            .filter(|(_, d)| !d.held.is_empty())
                            .max_by(|(ak, a), (bk, b)| {
                                a.bytes().cmp(&b.bytes()).then_with(|| ak.cmp(bk))
                            })
                            .map(|(k, _)| k.clone());
                        let Some(victim) = victim else {
                            break;
                        };
                        if let Some((_, tex)) =
                            delays.get_mut(&victim).and_then(|d| d.held.pop_front())
                        {
                            total = total.saturating_sub(texture_bytes(tex.width(), tex.height()));
                            if victim == key
                                && fits(&tex)
                                && total.saturating_add(slot_bytes) <= MAX_DELAY_BYTES
                            {
                                recycled = Some(tex);
                                break;
                            }
                        }
                    }
                    match recycled {
                        Some(texture) => texture,
                        None if total.saturating_add(slot_bytes) > MAX_DELAY_BYTES => {
                            encoder.copy_texture_to_texture(
                                from.as_image_copy(),
                                to.as_image_copy(),
                                to.size(),
                            );
                            return;
                        }
                        None => match canvas_texture(gpu, format, size) {
                            Ok(texture) => texture,
                            Err(err) => {
                                isocast_diagnostics::diagnostic!(
                                    "warn";
                                    "isocastd: render_delay frame copy skipped: {err:#}"
                                );
                                encoder.copy_texture_to_texture(
                                    from.as_image_copy(),
                                    to.as_image_copy(),
                                    to.size(),
                                );
                                return;
                            }
                        },
                    }
                }
            };
            encoder.copy_texture_to_texture(
                from.as_image_copy(),
                copy.as_image_copy(),
                from.size(),
            );
            delays
                .get_mut(&key)
                .expect("inserted above")
                .held
                .push_back((at, copy));
        }
        let held = delays.get_mut(&key).expect("inserted above");
        // The newest picture at least `delay` old; older ones are spare.
        while held.held.len() > 1 && held.held[1].0 <= due {
            let (_, texture) = held.held.pop_front().expect("two held");
            held.spare.push(texture);
        }
        held.spare.truncate(MAX_DELAY_SPARES);
        let shown = held.held.front().map_or(from, |(_, tex)| tex);
        encoder.copy_texture_to_texture(shown.as_image_copy(), to.as_image_copy(), to.size());
    }

    /// What pass `index` of source `id`'s chain reads, with `pass`'s
    /// parameters: kept from the last frame and updated, or made.
    fn bind(
        &mut self,
        gpu: &Gpu,
        id: &str,
        index: usize,
        pass: &Pass,
        from: &wgpu::Texture,
        base: &wgpu::Texture,
    ) -> wgpu::BindGroup {
        let mut uniform = [0u8; PARAMS * 16];
        for (i, v) in pass.params.iter().flatten().enumerate() {
            uniform[i * 4..(i + 1) * 4].copy_from_slice(&v.to_ne_bytes());
        }
        let bands = match (&self.spectrum_store, pass.spectrum.as_deref()) {
            (Some(store), Some(source)) => store.get(source),
            _ => Default::default(),
        };
        let spectrum_uniform: Vec<u8> = bands
            .uniform()
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let face_x = if pass.face.is_some_and(|index| self.face_found(id, index)) {
            1.0f32
        } else {
            0.0f32
        };
        let crop_uniform: Vec<u8> = pass
            .live_rect
            .iter()
            .chain([face_x, 0.0, 0.0, 0.0].iter())
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let matte_generation = pass
            .matte
            .and_then(|index| self.matte.get(&(id.to_string(), index)))
            .filter(|entry| entry.mask.is_some())
            .map_or(0, |entry| entry.mask_generation);
        let asset_generation = pass
            .file
            .as_ref()
            .and_then(|file| self.assets.get(file))
            .map_or(0, |cached| cached.generation);
        let chain = self.chains.get_mut(id).expect("made by apply");
        if chain.bound.len() <= index {
            chain.bound.resize_with(index + 1, || None);
        }
        let mask = pass.mask.as_ref().map(|key| self.masks.get(key));
        let mask_generation = match mask {
            Some(Some(picture)) => picture.generation,
            _ => 0,
        };
        if let Some(bound) = &mut chain.bound[index]
            && bound.entry == pass.entry
            && bound.file == pass.file
            && bound.asset_generation == asset_generation
            && bound.mask == mask_generation
            && bound.base == pass.base
            && bound.matte == matte_generation
        {
            if bound.last_params != uniform {
                gpu.queue.write_buffer(&bound.params, 0, &uniform);
                bound.last_params = uniform;
            }
            gpu.queue
                .write_buffer(&bound.spectrum, 0, &spectrum_uniform);
            gpu.queue.write_buffer(&bound.crop, 0, &crop_uniform);
            return bound.group.clone();
        }
        let params = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("filter"),
                contents: &uniform,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let spectrum = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("filter spectrum"),
                contents: &spectrum_uniform,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let crop = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("filter crop"),
                contents: &crop_uniform,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let input = from.create_view(&Default::default());
        let (mut image, mut table) = (&self.blank_image, &self.blank_table);
        match pass
            .file
            .as_ref()
            .and_then(|file| self.assets.get(file)?.asset.as_ref())
        {
            Some(Asset::Image(texture)) => image = texture,
            Some(Asset::Table { texture, .. }) => table = texture,
            None => {}
        }
        match mask {
            Some(Some(picture)) => image = &picture.texture,
            Some(None) => image = &self.blank_mask,
            None => {}
        }
        let base = base.create_view(&Default::default());
        let image = image.create_view(&Default::default());
        let table = table.create_view(&Default::default());
        let matte_texture = pass
            .matte
            .and_then(|index| self.matte.get(&(id.to_string(), index)))
            .and_then(|entry| entry.mask.as_ref());
        let matte_view = matte_texture
            .unwrap_or(&self.blank_image)
            .create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("filter"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&input),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.wrap),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&image),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&table),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&base),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: spectrum.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: crop.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::TextureView(&matte_view),
                },
            ],
        });
        let chain = self.chains.get_mut(id).expect("made by apply");
        chain.bound[index] = Some(Bound {
            entry: pass.entry,
            file: pass.file.clone(),
            asset_generation,
            mask: mask_generation,
            base: pass.base,
            last_params: uniform,
            params,
            spectrum,
            crop,
            matte: matte_generation,
            group: group.clone(),
        });
        group
    }
}

/// Draw one pass, reading what `group` binds, into `to`.
fn encode_pass(
    encoder: &mut wgpu::CommandEncoder,
    entry: &'static str,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    to: &wgpu::Texture,
) {
    let view = to.create_view(&Default::default());
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(entry),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

/// Whether the output changes over time even when the input is still.
pub(crate) fn moving(filters: &[Filter]) -> bool {
    filters.iter().any(|filter| {
        filter.enabled
            && match &filter.kind {
                FilterKind::Scroll(_)
                | FilterKind::RenderDelay(_)
                | FilterKind::Shader(_)
                | FilterKind::Spectrum(_)
                | FilterKind::CircleSpectrum(_)
                | FilterKind::FloatingFace(_)
                | FilterKind::FaceCrop(_)
                | FilterKind::FaceAvatar(_)
                | FilterKind::BackgroundProcessing(_) => true,
                FilterKind::ShapeMask(mask) => !mask.animations.is_empty(),
                FilterKind::GradientMask(mask) => !mask.animations.is_empty(),
                FilterKind::SourceMask(mask) => !mask.animations.is_empty(),
                // Active-speaker focus changes which frames are dimmed even
                // when their input picture stays still.
                FilterKind::ColorCorrection(settings) => settings.focus_speaker.is_some(),
                _ => false,
            }
    })
}

/// The size of a picture of `size` after `filters` (those that are on).
/// A source's effective video filter chain: a Floating Face source adds its
/// combined synthetic filter before any extra user filters.
pub fn source_render_filters(source: &Source) -> Vec<Filter> {
    let mut filters = Vec::new();
    if let SourceKind::FloatingFace(face) = &source.kind {
        filters.push(face.synthetic_filter());
    }
    filters.extend(source.filters.iter().cloned());
    filters
}

/// Enabled effective video filters of the source.
pub fn enabled_source_filters(source: &Source) -> Vec<Filter> {
    source_render_filters(source)
        .into_iter()
        .filter(|filter| filter.enabled)
        .collect()
}

pub fn output_size(filters: &[Filter], size: (u32, u32)) -> (u32, u32) {
    filters
        .iter()
        .filter(|filter| filter.enabled)
        .fold(size, |size, filter| {
            pass(&filter.kind, size, &Clock::ZERO).map_or(size, |pass| pass.size)
        })
}

/// Where a point of a picture of `size` is once `filters` (all enabled) cut
/// and resized it, both in fractions of the picture: a scale, then an
/// offset, across and down.
pub(crate) fn placed_by(filters: &[Filter], mut size: (u32, u32)) -> [[f64; 2]; 2] {
    let [mut scale, mut offset] = [[1.0; 2], [0.0; 2]];
    for filter in filters {
        let cut = match &filter.kind {
            FilterKind::CropPad(settings) => crop_pad(settings, size),
            kind @ (FilterKind::Scaling(_) | FilterKind::Scroll(_)) => {
                size = pass(kind, size, &Clock::ZERO).map_or(size, |pass| pass.size);
                continue;
            }
            _ => continue,
        };
        let [.., x, y] = cut.params[0].map(f64::from);
        let axes = [(size.0, cut.size.0, x), (size.1, cut.size.1, y)];
        for (i, (whole, kept, from)) in axes.into_iter().enumerate() {
            let grown = f64::from(whole) / f64::from(kept);
            scale[i] *= grown;
            offset[i] = offset[i] * grown - from / f64::from(kept);
        }
        size = cut.size;
    }
    [scale, offset]
}

/// The pass that runs `kind` on a picture of `size` at `clock`; `None` if
/// it would change nothing.
fn pass(kind: &FilterKind, size: (u32, u32), clock: &Clock) -> Option<Pass> {
    let seconds = clock.at.saturating_since(clock.started).as_secs_f64();
    let (entry, params) = match kind {
        FilterKind::ColorCorrection(settings) => ("color_correction", color_correction(settings)),
        FilterKind::ChromaKey(settings) => {
            let [r, g, b] = settings.key_color_type.rgb(&settings.key_color);
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [
                (b - y) / 1.8556,
                (r - y) / 1.5748,
                settings.similarity as f32 / 1000.0,
                settings.smoothness as f32 / 1000.0,
            ];
            params[1] = [settings.spill as f32 / 1000.0, settings.opacity, 0.0, 0.0];
            params[2] = key_adjust(&settings.adjust);
            ("chroma_key", params)
        }
        FilterKind::ColorKey(settings) => {
            let [r, g, b] = settings.key_color_type.rgb(&settings.key_color);
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [r, g, b, settings.similarity as f32 / 1000.0];
            params[1] = [
                settings.smoothness as f32 / 1000.0,
                settings.opacity,
                0.0,
                0.0,
            ];
            params[2] = key_adjust(&settings.adjust);
            ("color_key", params)
        }
        FilterKind::LumaKey(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [
                settings.luma_max,
                settings.luma_max_smooth,
                settings.luma_min,
                settings.luma_min_smooth,
            ];
            ("luma_key", params)
        }
        FilterKind::Sharpen(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0][0] = settings.sharpness * 2.0;
            ("sharpen", params)
        }
        FilterKind::ImageMask(settings) => {
            let mode = match settings.mode {
                MaskMode::AlphaMaskColor => 0.0,
                MaskMode::AlphaMaskAlpha => 1.0,
                MaskMode::BlendMultiply => 2.0,
                MaskMode::BlendAdd => 3.0,
                MaskMode::BlendSubtract => 4.0,
            };
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [mode, settings.opacity, 0.0, 0.0];
            params[1] = settings.color.rgba().unwrap_or([1.0; 4]);
            // Otherwise the image's scale is worked out once it is loaded.
            if settings.stretch {
                params[2] = [1.0, 1.0, 0.0, 0.0];
            }
            return Some(Pass {
                entry: "image_mask",
                params,
                size,
                file: Some(File::Image(settings.path.clone())),
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::ApplyLut(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0][0] = settings.amount;
            return Some(Pass {
                entry: "apply_lut",
                params,
                size,
                file: Some(File::Table(settings.path.clone())),
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::RenderDelay(settings) => {
            if settings.delay_ms == 0 {
                return None;
            }
            return Some(Pass {
                entry: "render_delay",
                params: [[0.0; 4]; PARAMS],
                size,
                file: None,
                delay: Some(Duration::from_millis(settings.delay_ms.into())),
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::CropPad(settings) => return Some(crop_pad(settings, size)),
        FilterKind::Scaling(settings) => return scaling(settings, size),
        FilterKind::Scroll(settings) => return Some(scroll(settings, size, seconds)),
        FilterKind::ShapeMask(settings) => {
            let pass = mask::shape(settings, size, clock);
            (pass.entry, pass.params)
        }
        FilterKind::GradientMask(settings) => {
            let pass = mask::gradient(settings, size, clock);
            (pass.entry, pass.params)
        }
        FilterKind::SourceMask(settings) => {
            let key = MaskKey::of(settings.mask()?);
            return Some(Pass {
                entry: "source_mask",
                params: [[0.0; 4]; PARAMS],
                size,
                file: None,
                delay: None,
                mask: Some(key),
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::BackgroundProcessing(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0][0] = settings.feather;
            params[0][1] = settings.threshold;
            params[0][2] = f32::from(settings.mode == BackgroundProcessingMode::Blur);
            params[0][3] = settings.blur;
            return Some(Pass {
                entry: "matte",
                params,
                size,
                file: None,
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::FaceCrop(_) => {
            return Some(Pass {
                entry: "face_crop",
                params: [[0.0; 4]; PARAMS],
                size,
                file: None,
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::Spectrum(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [
                settings.bars as f32,
                settings.inner_radius,
                settings.bar_length,
                settings.bar_width,
            ];
            params[1] = [settings.rotation / 360.0, settings.glow, 0.0, 0.0];
            params[2] = settings.color_low.rgba().unwrap_or([0.43, 0.77, 1.0, 1.0]);
            params[3] = settings.color_high.rgba().unwrap_or([0.70, 0.53, 1.0, 1.0]);
            params[4][0] = settings.opacity;
            params[5][0] = size.0 as f32 / size.1.max(1) as f32;
            return Some(Pass {
                entry: "spectrum",
                params,
                size,
                file: None,
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: Some(settings.audio_source.clone()),
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::CircleSpectrum(settings) => {
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [
                settings.bars as f32,
                settings.radius,
                settings.bar_length,
                settings.bar_width,
            ];
            params[1] = [
                settings.rotation / 360.0,
                settings.glow,
                if settings.spectrum { 1.0 } else { 0.0 },
                0.0,
            ];
            params[2] = settings.color_low.rgba().unwrap_or([0.43, 0.77, 1.0, 1.0]);
            params[3] = settings.color_high.rgba().unwrap_or([0.70, 0.53, 1.0, 1.0]);
            params[4][0] = settings.opacity;
            return Some(Pass {
                entry: "circle_spectrum",
                params,
                size,
                file: None,
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: Some(settings.audio_source.clone()),
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::FloatingFace(settings) => {
            let side = size.0.min(size.1).max(1);
            let mut params = [[0.0; 4]; PARAMS];
            params[0] = [
                settings.radius,
                settings.bars as f32,
                settings.bar_length,
                settings.bar_width,
            ];
            params[1] = [
                settings.rotation / 360.0,
                settings.glow,
                if settings.spectrum { 1.0 } else { 0.0 },
                if settings.border { 1.0 } else { 0.0 },
            ];
            params[2] = [
                settings.border_width,
                if settings.face_detection { 1.0 } else { 0.0 },
                if settings.face_crop { 1.0 } else { 0.0 },
                if settings.fallback_avatar { 1.0 } else { 0.0 },
            ];
            params[3][0] = if settings.circle_crop { 1.0 } else { 0.0 };
            params[4] = settings.border_color.rgba().unwrap_or([1.0; 4]);
            params[5] = settings.color_low.rgba().unwrap_or([0.43, 0.77, 1.0, 1.0]);
            params[6] = settings.color_high.rgba().unwrap_or([0.70, 0.53, 1.0, 1.0]);
            params[7][0] = settings.opacity;
            return Some(Pass {
                entry: "floating_face",
                params,
                size: (side, side),
                file: (!settings.avatar.trim().is_empty())
                    .then(|| File::Image(settings.avatar.clone())),
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: Some(settings.audio_source.clone()),
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::FaceAvatar(settings) => {
            return Some(Pass {
                entry: "face_avatar",
                params: [[0.0; 4]; PARAMS],
                size,
                file: Some(File::Image(settings.path.clone())),
                delay: None,
                mask: None,
                base: 0,
                shader: None,
                spectrum: None,
                live_rect: [0.0, 0.0, 1.0, 1.0],
                face: None,
                matte: None,
            });
        }
        FilterKind::Shader(_) => return None,
    };
    Some(Pass {
        entry,
        params,
        size,
        file: None,
        delay: None,
        mask: None,
        base: 0,
        shader: None,
        spectrum: None,
        live_rect: [0.0, 0.0, 1.0, 1.0],
        face: None,
        matte: None,
    })
}

/// How an image of `image` size is scaled about its centre to cover a
/// picture of `size`, keeping its shape.
fn cover(size: (u32, u32), image: (u32, u32)) -> [f32; 4] {
    let picture = size.0 as f32 / size.1 as f32;
    let shape = image.0 as f32 / image.1 as f32;
    if shape > picture {
        [picture / shape, 1.0, 0.0, 0.0]
    } else {
        [1.0, shape / picture, 0.0, 0.0]
    }
}

fn load_asset(file: &File) -> Result<Decoded> {
    let path = file.path();
    let full = expand_home(path);
    let shown = full.display();
    if let File::Table(_) = file {
        let (size, domain, rgba) = if path.to_ascii_lowercase().ends_with(".cube") {
            let text =
                read_cube_file(&full).with_context(|| format!("could not read the LUT {shown}"))?;
            parse_cube(&text).with_context(|| format!("{shown} is not a 3D .cube LUT"))?
        } else {
            let picture = first_picture(&full)?;
            let (size, rgba) =
                png_table(&picture).with_context(|| format!("{shown} is not a LUT"))?;
            (size, [[0.0; 3], [1.0; 3]], rgba)
        };
        return Ok(Decoded::Table { size, domain, rgba });
    }
    let mut image = first_picture(&full)?;
    // Premultiply so bilinear sampling in `image_mask` avoids dark halos.
    for px in image.rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    Ok(Decoded::Image(image))
}

fn read_cube_file(path: &std::path::Path) -> Result<String> {
    let meta = std::fs::metadata(path)?;
    anyhow::ensure!(meta.is_file(), "not a regular file");
    anyhow::ensure!(
        meta.len() <= MAX_CUBE_BYTES,
        "LUT file exceeds maximum size of {MAX_CUBE_BYTES} bytes"
    );
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    let file = opts.open(path)?;
    let fd_meta = file.metadata()?;
    anyhow::ensure!(fd_meta.is_file(), "not a regular file");
    anyhow::ensure!(
        fd_meta.len() <= MAX_CUBE_BYTES,
        "LUT file exceeds maximum size of {MAX_CUBE_BYTES} bytes"
    );
    let mut buf = Vec::with_capacity((fd_meta.len() as usize).min(MAX_CUBE_BYTES as usize));
    file.take(MAX_CUBE_BYTES + 1).read_to_end(&mut buf)?;
    anyhow::ensure!(
        buf.len() as u64 <= MAX_CUBE_BYTES,
        "LUT file exceeds maximum size of {MAX_CUBE_BYTES} bytes"
    );
    String::from_utf8(buf).context("LUT file is not valid UTF-8")
}

fn first_picture(path: &std::path::Path) -> Result<Picture> {
    let loaded = picture::load(path, None)?;
    if let Some(warning) = loaded.warning {
        isocast_diagnostics::diagnostic!("warn"; "isocastd: filter {warning}");
    }
    let (picture, _) = loaded
        .frames
        .into_iter()
        .next()
        .context("the image has no frames")?;
    Ok(picture)
}

/// A .cube file's table: its size, domain and RGBA bytes, red fastest.
fn parse_cube(text: &str) -> Result<(u32, [[f32; 3]; 2], Vec<u8>)> {
    fn three<'a>(mut words: impl Iterator<Item = &'a str>) -> Result<[f32; 3]> {
        let mut out = [0.0f32; 3];
        for slot in &mut out {
            let word = words.next().context("expected three numbers")?;
            let value: f32 = word.parse()?;
            if !value.is_finite() {
                bail!("expected finite number, got {word:?}");
            }
            *slot = value;
        }
        if words.next().is_some() {
            bail!("expected three numbers");
        }
        Ok(out)
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let max_rgba_bytes = (MAX_CUBE_SIZE as usize).pow(3) * 4;
    let mut size: Option<u32> = None;
    let mut domain = [[0.0; 3], [1.0; 3]];
    let mut rgba = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with("TITLE") {
            continue;
        }
        let mut words = line.split_whitespace();
        match words.next().unwrap_or_default() {
            "LUT_3D_SIZE" => {
                if size.is_some() {
                    bail!("duplicate LUT_3D_SIZE");
                }
                let n = words.next().context("no size")?.parse::<u32>()?;
                if !(2..=MAX_CUBE_SIZE).contains(&n) {
                    bail!("LUT_3D_SIZE {n} is outside the supported range 2..={MAX_CUBE_SIZE}");
                }
                // Cap reservation by input length so a tiny header cannot
                // allocate the full table up front (minimum row is "0 0 0").
                let hint = (text.len() / 5).min((n as usize).pow(3));
                rgba.reserve(hint.saturating_mul(4).saturating_sub(rgba.len()));
                size = Some(n);
            }
            "LUT_1D_SIZE" => bail!("1D LUTs are not supported"),
            "DOMAIN_MIN" => domain[0] = three(words)?,
            "DOMAIN_MAX" => domain[1] = three(words)?,
            _ => {
                let cap = size.map_or(max_rgba_bytes, |n| (n as usize).pow(3) * 4);
                if rgba.len() >= cap {
                    bail!("too many entries in .cube LUT");
                }
                let [r, g, b] = three(line.split_whitespace())
                    .with_context(|| format!("unexpected line {line:?}"))?;
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba.extend([byte(r), byte(g), byte(b), 255]);
            }
        }
    }
    for (lo, hi) in domain[0].iter().zip(&domain[1]) {
        if lo >= hi {
            bail!("DOMAIN_MIN must be less than DOMAIN_MAX");
        }
    }
    let size = size.context("no LUT_3D_SIZE")?;
    let expected = (size as usize).pow(3);
    if rgba.len() != expected * 4 {
        bail!(
            "a size-{size} table needs {expected} entries, got {}",
            rgba.len() / 4
        );
    }
    Ok((size, domain, rgba))
}

/// A .png LUT's table: tiles of red across and green down, one tile per
/// blue level, left to right and top to bottom (512×512 for 64 levels, or
/// a strip like 1024×32).
fn png_table(picture: &Picture) -> Result<(u32, Vec<u8>)> {
    let (w, h) = (picture.width, picture.height);
    let pixels = u64::from(w) * u64::from(h);
    let size = (f64::from(w) * f64::from(h)).cbrt().round() as u32;
    if !(2..=256).contains(&size)
        || u64::from(size).pow(3) != pixels
        || w % size != 0
        || h % size != 0
    {
        bail!("{w}×{h} holds no cube of colours");
    }
    let needed = (size as usize).pow(3) * 4;
    anyhow::ensure!(picture.rgba.len() >= needed, "truncated LUT image data");
    let across = w / size;
    let mut rgba = Vec::with_capacity(needed);
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let x = (b % across) * size + r;
                let y = (b / across) * size + g;
                let i = ((y * w + x) * 4) as usize;
                rgba.extend([
                    picture.rgba[i],
                    picture.rgba[i + 1],
                    picture.rgba[i + 2],
                    255,
                ]);
            }
        }
    }
    Ok((size, rgba))
}

pub(crate) fn upload_image(
    gpu: &Gpu,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<wgpu::Texture> {
    upload(gpu, (width, height, 1), wgpu::TextureDimension::D2, rgba)
}

fn upload_table(gpu: &Gpu, size: u32, rgba: &[u8]) -> Result<wgpu::Texture> {
    upload(gpu, (size, size, size), wgpu::TextureDimension::D3, rgba)
}

fn upload(
    gpu: &Gpu,
    (width, height, depth): (u32, u32, u32),
    dimension: wgpu::TextureDimension,
    rgba: &[u8],
) -> Result<wgpu::Texture> {
    gpu.create_texture_with_data_checked(
        &wgpu::TextureDescriptor {
            label: Some("filter file"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: depth,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        rgba,
    )
}

fn crop_pad(settings: &CropPad, (width, height): (u32, u32)) -> Pass {
    let max = i64::from(isocast_protocol::MAX_PICTURE_DIMENSION);
    let (width, height) = (i64::from(width), i64::from(height));
    let (x, y, w, h) = match settings.area {
        Some(area) => {
            let reach = |size: u32, edge: i32, whole: i64| match size {
                0 => whole - i64::from(edge),
                size => i64::from(size),
            };
            (
                area.x,
                area.y,
                reach(area.width, area.x, width),
                reach(area.height, area.y, height),
            )
        }
        None => (
            settings.left,
            settings.top,
            width - i64::from(settings.left) - i64::from(settings.right),
            height - i64::from(settings.top) - i64::from(settings.bottom),
        ),
    };
    let size = (w.clamp(1, max) as u32, h.clamp(1, max) as u32);
    let mut params = [[0.0; 4]; PARAMS];
    params[0] = [size.0 as f32, size.1 as f32, x as f32, y as f32];
    Pass {
        entry: "crop_pad",
        params,
        size,
        file: None,
        delay: None,
        mask: None,
        base: 0,
        shader: None,
        spectrum: None,
        live_rect: [0.0, 0.0, 1.0, 1.0],
        face: None,
        matte: None,
    }
}

fn scaling(settings: &Scaling, (width, height): (u32, u32)) -> Option<Pass> {
    let max = isocast_protocol::MAX_PICTURE_DIMENSION;
    let size = match (settings.width, settings.height, settings.ratio()) {
        (Some(w), Some(h), _) => (w.clamp(1, max), h.clamp(1, max)),
        (_, _, Some(ratio)) => {
            let w = ((height as f64 * ratio).round().clamp(1.0, f64::from(max))) as u32;
            (w, height.clamp(1, max))
        }
        _ => return None,
    };
    if size == (width, height) {
        return None;
    }
    let method = scale_method(settings.scale_filter);
    // Narrowing, the middle keeps its proportions if it is squeezed as
    // little as the height is.
    let slope = (height as f32 / size.1 as f32) * (size.0 as f32 / width as f32);
    let slope = if settings.undistort {
        slope.min(1.0)
    } else {
        1.0
    };
    let mut params = [[0.0; 4]; PARAMS];
    params[0] = [method, slope, size.0 as f32, size.1 as f32];
    Some(Pass {
        entry: "scale",
        params,
        size,
        file: None,
        delay: None,
        mask: None,
        base: 0,
        shader: None,
        spectrum: None,
        live_rect: [0.0, 0.0, 1.0, 1.0],
        face: None,
        matte: None,
    })
}

fn scroll(settings: &Scroll, (width, height): (u32, u32), seconds: f64) -> Pass {
    let max = isocast_protocol::MAX_PICTURE_DIMENSION;
    let size = (
        settings.width.unwrap_or(width).clamp(1, max),
        settings.height.unwrap_or(height).clamp(1, max),
    );
    // Moving right shows what was to the left; moving up, what was below.
    let mut x = -f64::from(settings.horizontal_speed) * seconds / f64::from(width);
    let mut y = f64::from(settings.vertical_speed) * seconds / f64::from(height);
    if settings.repeat {
        (x, y) = (x.rem_euclid(1.0), y.rem_euclid(1.0));
    }
    let mut params = [[0.0; 4]; PARAMS];
    params[0] = [
        size.0 as f32 / width as f32,
        size.1 as f32 / height as f32,
        x as f32,
        y as f32,
    ];
    params[1][0] = if settings.repeat { 1.0 } else { 0.0 };
    Pass {
        entry: "scroll",
        params,
        size,
        file: None,
        delay: None,
        mask: None,
        base: 0,
        shader: None,
        spectrum: None,
        live_rect: [0.0, 0.0, 1.0, 1.0],
        face: None,
        matte: None,
    }
}

/// The exponent that `gamma` (above 0 lifts the midtones) raises colours
/// to.
fn gamma_exponent(gamma: f32) -> f32 {
    if gamma >= 0.0 {
        1.0 / (1.0 + gamma)
    } else {
        1.0 - gamma
    }
}

/// How far `contrast` scales colours from middle grey.
fn contrast_factor(contrast: f32) -> f32 {
    if contrast >= 0.0 {
        1.0 + contrast
    } else {
        1.0 / (1.0 - contrast)
    }
}

fn key_adjust(adjust: &KeyAdjust) -> [f32; 4] {
    [
        gamma_exponent(adjust.gamma),
        contrast_factor(adjust.contrast),
        adjust.brightness,
        0.0,
    ]
}

fn color_correction(settings: &ColorCorrection) -> [[f32; 4]; PARAMS] {
    let exponent = gamma_exponent(settings.gamma);
    let factor = contrast_factor(settings.contrast);
    let [h0, h1, h2] = hue_rotation(settings.hue_shift);
    let multiply = settings.color_multiply.rgba().unwrap_or([1.0; 4]);
    let [r, g, b, a] = settings.color_add.rgba().unwrap_or([0.0; 4]);
    let mut params = [[0.0; 4]; PARAMS];
    params[0] = [
        exponent,
        factor,
        settings.brightness,
        1.0 + settings.saturation,
    ];
    params[1] = h0;
    params[2] = h1;
    params[3] = h2;
    params[4] = multiply;
    params[5] = [r * a, g * a, b * a, 0.0];
    params[6][0] = settings.opacity;
    params
}

/// The rows of a rotation by `degrees` about the grey axis of RGB space,
/// which turns hues and keeps greys.
fn hue_rotation(degrees: f32) -> [[f32; 4]; 3] {
    let (sin, cos) = (degrees * PI / 180.0).sin_cos();
    let k = 1.0 / 3.0f32.sqrt();
    let same = cos + (1.0 - cos) / 3.0;
    let ahead = (1.0 - cos) / 3.0 + sin * k;
    let behind = (1.0 - cos) / 3.0 - sin * k;
    [
        [same, behind, ahead, 0.0],
        [ahead, same, behind, 0.0],
        [behind, ahead, same, 0.0],
    ]
}

/// Draw `frame` into a small BGRA texture, copy it to a mappable buffer,
/// and start an asynchronous map. The caller polls later.
/// The crop target after tracking-mode stability rules: `sitting` and
/// `standing` keep the current target until the face moves more than
/// `deadband` (a fraction of the frame) in center or zoom, while `locked`
/// fixes the first face crop.
fn stabilize_face_target(
    mode: FaceCropMode,
    target: [f32; 4],
    locked: bool,
    goal: [f32; 4],
    has_face: bool,
    deadband: f32,
    force: bool,
) -> ([f32; 4], bool) {
    match mode {
        FaceCropMode::Sitting | FaceCropMode::Standing => {
            if force || face_target_moved(target, goal, deadband) {
                (goal, false)
            } else {
                (target, false)
            }
        }
        FaceCropMode::Locked => {
            if !locked && has_face {
                (goal, true)
            } else {
                (target, locked)
            }
        }
    }
}

/// Whether a new face crop target differs from the current one by more
/// than `deadband` in center x, center y, or zoom.
fn face_target_moved(target: [f32; 4], goal: [f32; 4], deadband: f32) -> bool {
    if deadband <= 0.0 {
        return target != goal;
    }
    let center = |rect: [f32; 4]| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5);
    let (cx, cy) = center(target);
    let (gx, gy) = center(goal);
    (gx - cx).abs() > deadband
        || (gy - cy).abs() > deadband
        || (goal[2] - target[2]).abs() > deadband
}

/// Distance between two crop rectangles in normalized frame fractions:
/// the largest of the center shift and zoom change.
fn face_crop_error(current: [f32; 4], target: [f32; 4]) -> f32 {
    let center = |r: [f32; 4]| (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    let (cx, cy) = center(current);
    let (tx, ty) = center(target);
    (tx - cx)
        .abs()
        .max((ty - cy).abs())
        .max((target[2] - current[2]).abs())
        .max((target[3] - current[3]).abs())
}

/// Time constant in seconds for easing from `smoothing` at 30 fps. Smaller
/// `smoothing` values mean a slower, smoother response.
fn face_base_tau(smoothing: f32) -> f32 {
    let s = smoothing.clamp(0.01, 0.99);
    (-1.0 / (30.0 * (1.0 - s).ln())).clamp(0.02, 4.0)
}

/// How slowly the crop should move toward its target. Sitting is deliberately
/// relaxed: a movement of 1% of the frame takes seconds, while a larger
/// posture shift still converges smoothly. Standing is responsive but still
/// slows down for tiny movements.
fn face_crop_time_constant(mode: FaceCropMode, smoothing: f32, movement: f32) -> f32 {
    let base = face_base_tau(smoothing);
    let m = movement.max(0.005);
    let gain = match mode {
        FaceCropMode::Sitting => (0.50 / m).clamp(2.0, 40.0),
        FaceCropMode::Standing => (0.08 / m).clamp(0.5, 4.0),
        FaceCropMode::Locked => 1.0,
    };
    (base * gain).clamp(0.02, 8.0)
}

/// An aspect-preserving zoom in normalized source coordinates around
/// `bbox`: both normalized sides are equal, so the source-shaped output
/// texture keeps the source aspect ratio. Without a face, the whole frame is used.
#[cfg(test)]
fn face_crop_target(bbox: Option<FaceBox>, face_fraction: f32, size: (u32, u32)) -> [f32; 4] {
    face_crop_target_at(bbox, None, face_fraction, size)
}

/// Like [`face_crop_target`], centered on the landmark-derived `center`
/// when available (so sideways faces stay centered), else the box center.
fn face_crop_target_at(
    bbox: Option<FaceBox>,
    center: Option<(f32, f32)>,
    face_fraction: f32,
    _size: (u32, u32),
) -> [f32; 4] {
    let Some(bbox) = bbox else {
        return [0.0, 0.0, 1.0, 1.0];
    };
    let fraction = face_fraction.clamp(0.05, 3.0);
    // Normalized size such that the face fills `fraction` of output height.
    // Keep the whole detected face width inside the crop as a lower bound.
    let zoom = (bbox.height / fraction).max(bbox.width).clamp(0.02, 1.0);
    let (cx, cy) = center.unwrap_or_else(|| bbox.center());
    let left = (cx - zoom * 0.5).clamp(0.0, 1.0 - zoom);
    let top = (cy - zoom * 0.5).clamp(0.0, 1.0 - zoom);
    [left, top, zoom, zoom]
}

fn floating_face_target_at(
    bbox: Option<FaceBox>,
    center: Option<(f32, f32)>,
    face_fraction: f32,
    size: (u32, u32),
) -> [f32; 4] {
    let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let aspect = width / height;
    let max_zoom = aspect.min(1.0).clamp(0.02, 1.0);
    let Some(bbox) = bbox else {
        let zy = max_zoom;
        let zx = (zy / aspect).clamp(0.02, 1.0);
        return [(1.0 - zx) * 0.5, (1.0 - zy) * 0.5, zx, zy];
    };
    let fraction = face_fraction.clamp(0.1, 0.9);
    let needed = bbox.height.max(bbox.width * aspect) / fraction;
    let zy = needed.clamp(0.02, max_zoom);
    let zx = (zy / aspect).clamp(0.02, 1.0);
    let (cx, cy) = center.unwrap_or_else(|| bbox.center());
    let left = (cx - zx * 0.5).clamp(0.0, (1.0 - zx).max(0.0));
    let top = (cy - zy * 0.5).clamp(0.0, (1.0 - zy).max(0.0));
    [left, top, zx, zy]
}

fn begin_vision_capture(
    gpu: &Gpu,
    renderer: &Renderer,
    frame: &GpuFrame,
    width: u32,
    height: u32,
    letterbox: bool,
    seq: u64,
) -> PendingVision {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vision capture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: renderer.format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let row_bytes = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("vision capture readback"),
        size: u64::from(row_bytes) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    if letterbox {
        let scale = (width as f32 / frame.width as f32).min(height as f32 / frame.height as f32);
        let draw_width = frame.width as f32 * scale;
        let draw_height = frame.height as f32 * scale;
        let layer = Layer::rect(
            frame,
            Crop::default(),
            Rect {
                x: (width as f32 - draw_width) * 0.5,
                y: (height as f32 - draw_height) * 0.5,
                width: draw_width,
                height: draw_height,
            },
            1.0,
        );
        renderer.encode(
            gpu,
            &mut encoder,
            &texture,
            &[layer],
            (width, height),
            wgpu::Color::BLACK,
        );
    } else {
        let layer = Layer::full(frame, width, height);
        renderer.encode(
            gpu,
            &mut encoder,
            &texture,
            &[layer],
            (width, height),
            wgpu::Color::BLACK,
        );
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row_bytes),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, result) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |mapped| {
        let _ = tx.send(mapped);
    });
    PendingVision {
        buffer,
        result,
        row_bytes,
        width: width as usize,
        height: height as usize,
        seq,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_keeps_a_circular_shape_on_wide_and_tall_pictures() {
        let kind = FilterKind::Spectrum(isocast_protocol::SpectrumFilter::default());
        let wide = pass(&kind, (1920, 1080), &Clock::ZERO).unwrap();
        assert!((wide.params[5][0] - 1920.0 / 1080.0).abs() < 1e-6);
        let tall = pass(&kind, (1080, 1920), &Clock::ZERO).unwrap();
        assert!((tall.params[5][0] - 1080.0 / 1920.0).abs() < 1e-6);
    }

    #[test]
    fn focus_color_correction_applies_only_while_another_speaker_is_active() {
        let filter: Filter = serde_json::from_value(serde_json::json!({
            "kind": "color_correction",
            "brightness": -0.2,
            "focus_speaker": 1,
            "focus_source": "shared-mic"
        }))
        .unwrap();
        assert!(!focus_applies(&filter, None));
        let data = DataStore::new();
        assert!(!focus_applies(&filter, Some(&data)));
        let mut values = std::collections::BTreeMap::new();
        values.insert(
            "speaker.shared-mic.active".to_string(),
            serde_json::json!(1),
        );
        data.set(values, None).unwrap();
        assert!(!focus_applies(&filter, Some(&data)));
        let mut values = std::collections::BTreeMap::new();
        values.insert(
            "speaker.shared-mic.active".to_string(),
            serde_json::json!(2),
        );
        data.set(values, None).unwrap();
        assert!(focus_applies(&filter, Some(&data)));
        let mut values = std::collections::BTreeMap::new();
        values.insert(
            "speaker.shared-mic.active".to_string(),
            serde_json::json!(0),
        );
        data.set(values, None).unwrap();
        assert!(!focus_applies(&filter, Some(&data)));
        let global: Filter = serde_json::from_value(serde_json::json!({
            "kind": "color_correction",
            "focus_speaker": 2
        }))
        .unwrap();
        let mut values = std::collections::BTreeMap::new();
        values.insert("speaker.active".to_string(), serde_json::json!(1));
        data.set(values, None).unwrap();
        assert!(focus_applies(&global, Some(&data)));
    }

    #[test]
    fn face_crop_preserves_the_source_aspect_and_stays_inside_the_frame() {
        let bbox = FaceBox {
            x: 0.35,
            y: 0.25,
            width: 0.20,
            height: 0.40,
        };
        let rect = face_crop_target(Some(bbox), 0.5, (1280, 720));
        let pixel_width = rect[2] * 1280.0;
        let pixel_height = rect[3] * 720.0;
        assert!(
            (pixel_width / pixel_height - 1280.0 / 720.0).abs() < 0.001,
            "{rect:?}"
        );
        assert!((rect[2] - rect[3]).abs() < 1e-5, "{rect:?}");
        let (cx, cy) = bbox.center();
        assert!((rect[0] + rect[2] * 0.5 - cx).abs() < 1e-5, "{rect:?}");
        assert!((rect[1] + rect[3] * 0.5 - cy).abs() < 1e-5, "{rect:?}");
        let edge = face_crop_target(
            Some(FaceBox {
                x: 0.0,
                y: 0.0,
                width: 0.20,
                height: 0.40,
            }),
            0.9,
            (1280, 720),
        );
        assert!(edge[0] >= 0.0 && edge[1] >= 0.0, "{edge:?}");
        assert!(edge[0] + edge[2] <= 1.000_01, "{edge:?}");
        assert!(edge[1] + edge[3] <= 1.000_01, "{edge:?}");
        let no_face = face_crop_target(None, 0.6, (1280, 720));
        assert_eq!(no_face, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn face_crop_sitting_mode_ignores_small_detector_jitter() {
        let base = FaceBox {
            x: 0.35,
            y: 0.25,
            width: 0.20,
            height: 0.40,
        };
        let goal = face_crop_target(Some(base), 0.6, (1280, 720));
        let (target, locked) = stabilize_face_target(
            FaceCropMode::Sitting,
            [0.0, 0.0, 1.0, 1.0],
            false,
            goal,
            true,
            0.03,
            false,
        );
        assert_eq!(target, goal);
        for (dx, dy, dw, dh) in [
            (0.008, -0.006, 0.010, -0.008),
            (-0.009, 0.007, -0.010, 0.009),
            (0.004, 0.005, 0.005, 0.004),
        ] {
            let noisy = FaceBox {
                x: base.x + dx,
                y: base.y + dy,
                width: base.width + dw,
                height: base.height + dh,
            };
            let noisy_goal = face_crop_target(Some(noisy), 0.6, (1280, 720));
            let (next, _) = stabilize_face_target(
                FaceCropMode::Sitting,
                target,
                locked,
                noisy_goal,
                true,
                0.03,
                false,
            );
            assert_eq!(next, target, "jitter {noisy:?} -> {noisy_goal:?}");
        }
        let moved = FaceBox {
            x: base.x + 0.10,
            ..base
        };
        let moved_goal = face_crop_target(Some(moved), 0.6, (1280, 720));
        let (next, _) = stabilize_face_target(
            FaceCropMode::Sitting,
            target,
            locked,
            moved_goal,
            true,
            0.03,
            false,
        );
        assert_eq!(next, moved_goal);
        // A changed face fraction applies inside the deadband.
        let (forced, _) = stabilize_face_target(
            FaceCropMode::Sitting,
            target,
            locked,
            goal,
            true,
            0.03,
            true,
        );
        assert_eq!(forced, goal);
    }

    #[test]
    fn face_crop_locked_mode_keeps_first_crop() {
        let base = FaceBox {
            x: 0.35,
            y: 0.25,
            width: 0.20,
            height: 0.40,
        };
        let goal = face_crop_target(Some(base), 0.6, (1280, 720));
        let full = [0.0, 0.0, 1.0, 1.0];
        let (target, locked) =
            stabilize_face_target(FaceCropMode::Locked, full, false, goal, false, 0.03, false);
        assert_eq!(target, full);
        assert!(!locked);
        let (target, locked) =
            stabilize_face_target(FaceCropMode::Locked, full, false, goal, true, 0.03, false);
        assert_eq!(target, goal);
        assert!(locked);
        let moved = FaceBox {
            x: base.x + 0.20,
            ..base
        };
        let moved_goal = face_crop_target(Some(moved), 0.6, (1280, 720));
        let (target, locked) = stabilize_face_target(
            FaceCropMode::Locked,
            target,
            locked,
            moved_goal,
            true,
            0.03,
            false,
        );
        assert_eq!(target, goal);
        assert!(locked);
        let (target, locked) = stabilize_face_target(
            FaceCropMode::Locked,
            target,
            locked,
            full,
            false,
            0.03,
            false,
        );
        assert_eq!(target, goal);
        assert!(locked);
    }

    #[test]
    fn face_crop_sitting_is_slower_than_standing_and_scales_with_movement() {
        let small = face_crop_time_constant(FaceCropMode::Sitting, 0.2, 0.01);
        let medium = face_crop_time_constant(FaceCropMode::Sitting, 0.2, 0.04);
        let large = face_crop_time_constant(FaceCropMode::Sitting, 0.2, 0.20);
        assert!(
            small > 2.0,
            "small sitting movement should take seconds: {small}"
        );
        assert!(small > medium && medium > large, "{small} {medium} {large}");
        let standing_small = face_crop_time_constant(FaceCropMode::Standing, 0.2, 0.01);
        let standing_large = face_crop_time_constant(FaceCropMode::Standing, 0.2, 0.20);
        assert!(standing_small < small, "{standing_small} < {small}");
        assert!(
            standing_large < standing_small,
            "{standing_large} < {standing_small}"
        );
        assert!(
            face_crop_time_constant(FaceCropMode::Locked, 0.2, 0.2) < 1.0,
            "locked uses the base smoothing"
        );
    }

    #[test]
    fn face_crop_zoom_presets_zoom_in_and_out_monotonically() {
        let bbox = Some(FaceBox {
            x: 0.40,
            y: 0.25,
            width: 0.15,
            height: 0.40,
        });
        let eyes = face_crop_target_at(bbox, None, 2.5, (1280, 720));
        let toes = face_crop_target_at(bbox, None, 0.07, (1280, 720));
        assert!(eyes[2] < toes[2], "{eyes:?} {toes:?}");
        assert!((eyes[2] - 0.40 / 2.5).abs() < 1e-4, "{eyes:?}");
        assert!((toes[2] - 1.0).abs() < 1e-4, "{toes:?}");
        let default = isocast_protocol::FaceCropFilter::default().effective_face_fraction();
        assert_eq!(default, 0.6);
        let preset = isocast_protocol::FaceCropFilter {
            zoom: isocast_protocol::FaceCropZoom::Shoulders,
            face_fraction: 0.62,
            ..Default::default()
        };
        assert_eq!(preset.effective_face_fraction(), 0.6);
    }

    #[test]
    fn face_crop_center_uses_landmark_center_when_given() {
        let bbox = FaceBox {
            x: 0.30,
            y: 0.30,
            width: 0.15,
            height: 0.20,
        };
        let boxed = face_crop_target_at(Some(bbox), None, 0.4, (1280, 720));
        let centered = face_crop_target_at(Some(bbox), Some((0.45, 0.40)), 0.4, (1280, 720));
        let center_x = |r: [f32; 4]| r[0] + r[2] * 0.5;
        assert!((center_x(centered) - 0.45).abs() < 0.001);
        assert!(center_x(centered) > center_x(boxed) + 0.05);
    }

    #[test]
    fn extreme_crop_pad_scaling_and_scroll_stay_within_picture_limit() {
        let max = isocast_protocol::MAX_PICTURE_DIMENSION;
        let pad = crop_pad(
            &CropPad {
                left: i32::MIN,
                top: -50_000,
                right: i32::MIN,
                bottom: -50_000,
                area: None,
            },
            (1920, 1080),
        );
        assert_eq!(pad.size, (max, max));

        let wide_scale = scaling(
            &Scaling {
                width: None,
                height: None,
                aspect: Some("1000:1".into()),
                scale_filter: isocast_protocol::ScaleFilter::Bicubic,
                undistort: false,
            },
            (1920, 1080),
        )
        .unwrap();
        assert_eq!(wide_scale.size, (max, 1080));

        let big_scroll = scroll(
            &Scroll {
                horizontal_speed: 10.0,
                vertical_speed: 0.0,
                width: Some(50_000),
                height: Some(50_000),
                repeat: true,
            },
            (1920, 1080),
            1.0,
        );
        assert_eq!(big_scroll.size, (max, max));
    }

    fn turn(degrees: f32, rgb: [f32; 3]) -> [f32; 3] {
        hue_rotation(degrees).map(|row| row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2])
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    #[ignore = "requires a native GPU; run under the hardware lock"]
    fn scene_filters_key_the_composite_before_it_is_nested() -> Result<()> {
        use crate::compiled::{NodeIds, compile};
        use crate::draw_list::DrawList;
        use crate::render::read_png;
        use serde_json::json;

        let full = json!({"x":0, "y":0, "width":32, "height":16});
        let scenes: Vec<Scene> = serde_json::from_value(json!([
            {"id":"inner", "items":[
                {"rect":full, "style":{"background":"#ff0000"}},
                {"rect":{"x":0,"y":0,"width":16,"height":16}, "style":{"background":"#00ff00"}}
            ], "filters":[
                {"kind":"luma_key", "enabled":false, "luma_min":0.99},
                {"kind":"color_key", "key_color_type":"green"},
                {"kind":"color_correction", "color_multiply":"#ff0000", "color_add":"#0000ff"}
            ]},
            {"id":"outer", "items":[
                {"rect":full, "style":{"background":"#ffff00"}},
                {"rect":full, "scene":"inner"}
            ]}
        ]))?;
        let gpu = Gpu::new()?;
        let renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8Unorm);
        let mut filters = Filters::new(&gpu, renderer.format(), false);
        let compiled = compile(
            scenes.into(),
            (32, 16),
            &mut NodeIds::default(),
            None,
            &[],
            &mut |_| None,
        );
        let at = Time::from_nanos(0);
        let mut list = DrawList::new(&gpu, &renderer, Arc::new(compiled), at);
        let target = renderer.png_target(&gpu, 16, 8)?;
        let view = target.create_view(&Default::default());
        // The key cuts through BOTH layers, revealing black on program
        // or the parent's yellow. Grading first would turn green blue.
        for (scene, left) in [(0, [0, 0, 0, 255]), (1, [255, 255, 0, 255])] {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            list.upload(&mut encoder);
            list.encode(
                &gpu,
                &renderer,
                &mut encoder,
                scene,
                &view,
                &mut filters,
                at,
            );
            let png = read_png(&gpu, encoder, &target)?;
            let image = image::load_from_memory(&png)?.to_rgba8();
            assert_eq!(image.get_pixel(4, 4).0, left);
            assert_eq!(image.get_pixel(12, 4).0, [255, 0, 255, 255]);
        }
        Ok(())
    }

    #[test]
    fn filter_shaders_are_valid_wgsl() {
        let source = format!("{SHADER}{KERNELS}{}", mask::SHADER);
        let module = wgpu::naga::front::wgsl::parse_str(&source).expect("filter WGSL parses");
        wgpu::naga::valid::Validator::new(
            wgpu::naga::valid::ValidationFlags::all(),
            wgpu::naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .expect("filter WGSL validates");
    }

    #[test]
    fn hue_rotation_turns_colours_and_keeps_greys() {
        assert!(close(turn(0.0, [0.2, 0.5, 0.9]), [0.2, 0.5, 0.9]));
        // A third of the way round, red becomes green and green blue.
        assert!(close(turn(120.0, [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
        assert!(close(turn(120.0, [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]));
        assert!(close(turn(73.0, [0.4, 0.4, 0.4]), [0.4, 0.4, 0.4]));
    }

    #[test]
    fn avatar_fallback_grace_ignores_brief_detection_gaps_but_not_long_losses() {
        let now = Instant::now();
        assert!(face_grace_active(
            Some(now - Duration::from_millis(2_900)),
            now,
            3000
        ));
        assert!(face_grace_active(Some(now), now, 3000));
        assert!(!face_grace_active(
            Some(now - Duration::from_millis(3_100)),
            now,
            3000
        ));
        assert!(!face_grace_active(Some(now), now, 0));
        assert!(!face_grace_active(None, now, 3000));
    }

    #[test]
    fn background_processing_passes_removal_and_blur_modes() {
        let removal: Filter = serde_json::from_value(serde_json::json!({
            "kind": "background_processing"
        }))
        .unwrap();
        let removal_pass = pass(&removal.kind, (640, 360), &Clock::ZERO).unwrap();
        assert_eq!(removal_pass.entry, "matte");
        assert_eq!(removal_pass.params[0][2], 0.0);
        assert_eq!(removal_pass.params[0][3], 0.005);
        let blur: Filter = serde_json::from_value(serde_json::json!({
            "kind": "background_processing", "mode": "blur", "blur": 0.12
        }))
        .unwrap();
        let blur_pass = pass(&blur.kind, (640, 360), &Clock::ZERO).unwrap();
        assert_eq!(blur_pass.params[0][2], 1.0);
        assert!((blur_pass.params[0][3] - 0.12).abs() < 1e-6);
    }

    #[test]
    fn floating_face_outputs_a_square_with_a_physical_square_crop() {
        let filter: Filter = serde_json::from_value(serde_json::json!({
            "kind": "floating_face", "avatar": "avatar.jpeg"
        }))
        .unwrap();
        let wide = pass(&filter.kind, (1280, 720), &Clock::ZERO).unwrap();
        assert_eq!(wide.size, (720, 720));
        let tall = pass(&filter.kind, (720, 1280), &Clock::ZERO).unwrap();
        assert_eq!(tall.size, (720, 720));
        assert!((wide.params[0][0] - 0.74).abs() < 1e-6);
        assert_eq!(wide.params[2][1], 1.0);
        assert_eq!(wide.params[3][0], 1.0);

        let bbox = FaceBox {
            x: 0.35,
            y: 0.25,
            width: 0.20,
            height: 0.40,
        };
        let rect = floating_face_target_at(Some(bbox), None, 0.5, (1280, 720));
        let pixel_width = rect[2] * 1280.0;
        let pixel_height = rect[3] * 720.0;
        assert!((pixel_width - pixel_height).abs() < 0.01, "{rect:?}");
        assert!(rect[2] > 0.0 && rect[3] > 0.0);
        assert!(rect[0] >= 0.0 && rect[1] >= 0.0);
        assert!(rect[0] + rect[2] <= 1.0 + 1e-5 && rect[1] + rect[3] <= 1.0 + 1e-5);
        assert!(rect[3] >= bbox.height / 0.5 - 1e-4, "{rect:?}");
        let full = floating_face_target_at(None, None, 0.5, (1280, 720));
        assert!((full[2] * 1280.0 - full[3] * 720.0).abs() < 0.01);
        assert!((full[0] + full[2] * 0.5 - 0.5).abs() < 1e-5);
        assert!((full[1] + full[3] * 0.5 - 0.5).abs() < 1e-5);
    }

    #[test]
    fn floating_face_source_prepends_its_synthetic_filter() {
        let setup = isocast_protocol::Setup::from_toml(
            r#"
version = 1
name = "Floating face source"

[canvas]
width = 1920
height = 1080
fps = 30

[[sources]]
id = "camera"
kind = "test_pattern"
width = 1280
height = 720

[[sources]]
id = "face"
kind = "floating_face"
source = "camera"
avatar = "avatar.jpeg"
face_detection = false

[recording]
folder = "/tmp"
program = { encoder = { codec = "hevc", quality = 70 } }
iso = { enabled = false, encoder = { codec = "hevc", quality = 70 } }

[[scenes]]
id = "main"
items = []
"#,
        )
        .unwrap();
        let source = setup.source("face").unwrap();
        let filters = source_render_filters(source);
        assert!(matches!(filters[0].kind, FilterKind::FloatingFace(_)));
        assert_eq!(filters.len(), 1);
        assert_eq!(enabled_source_filters(source).len(), 1);
        assert_eq!(output_size(&filters, (1280, 720)), (720, 720));
        // Face detection off: no tracker, and the pass knows it.
        let (trackers, _) = Filters::face_chain_plan(&filters);
        assert!(trackers.is_empty());
        let settings = match &filters[0].kind {
            FilterKind::FloatingFace(settings) => settings,
            _ => unreachable!(),
        };
        assert!(!settings.face_detection);
    }

    #[test]
    fn face_avatar_fallback_trickles_face_state_along_filter_chain() {
        let filter = |kind: &str| -> Filter {
            let value = if kind == "face_avatar" {
                serde_json::json!({ "kind": kind, "path": "avatar.jpeg" })
            } else {
                serde_json::json!({ "kind": kind })
            };
            serde_json::from_value(value).unwrap()
        };
        let crop = filter("face_crop");
        let avatar = filter("face_avatar");
        let circle = filter("circle_spectrum");

        let (trackers, providers) =
            Filters::face_chain_plan(&[crop.clone(), avatar.clone(), circle.clone()]);
        assert_eq!(trackers, vec![(0, false)]);
        assert_eq!(providers.get(&1), Some(&Some(0)));

        let (trackers, providers) = Filters::face_chain_plan(&[avatar.clone(), circle]);
        assert_eq!(trackers, vec![(0, true)]);
        assert_eq!(providers.get(&0), Some(&Some(0)));

        let mut disabled = crop;
        disabled.enabled = false;
        let (trackers, providers) = Filters::face_chain_plan(&[disabled, avatar]);
        assert_eq!(trackers, vec![(1, true)]);
        assert_eq!(providers.get(&1), Some(&Some(1)));
    }

    #[test]
    fn parse_cube_handles_bom_and_rejects_overflow_duplicates_and_bad_domain() {
        let rows = "0 0 0\n".repeat(8);
        let valid = format!("\u{feff}TITLE \"t\"\nLUT_3D_SIZE 2\n{rows}");
        let (size, domain, rgba) = parse_cube(&valid).expect("valid 2x2x2 cube with BOM");
        assert_eq!(size, 2);
        assert_eq!(domain, [[0.0; 3], [1.0; 3]]);
        assert_eq!(rgba.len(), 32);

        for bad in [
            "LUT_3D_SIZE 1626\n".to_string(),
            "LUT_3D_SIZE 4294967295\n".to_string(),
            "LUT_3D_SIZE 130\n".to_string(),
            format!("LUT_3D_SIZE 2\nLUT_3D_SIZE 2\n{rows}"),
            format!("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0.5 0\nDOMAIN_MAX 1 0.5 1\n{rows}"),
            format!("LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX NaN 1 1\n{rows}"),
            format!("LUT_3D_SIZE 2\nNaN 0 0\n{}", "0 0 0\n".repeat(7)),
            format!("LUT_3D_SIZE 2\ninf 0 0\n{}", "0 0 0\n".repeat(7)),
            format!("LUT_3D_SIZE 2\n{rows}0 0 0\n"),
        ] {
            assert!(parse_cube(&bad).is_err(), "expected error for {bad:?}");
        }

        let dir = tempfile::tempdir().unwrap();
        assert!(read_cube_file(dir.path()).is_err());
        #[cfg(unix)]
        assert!(read_cube_file(std::path::Path::new("/dev/null")).is_err());
    }
}
