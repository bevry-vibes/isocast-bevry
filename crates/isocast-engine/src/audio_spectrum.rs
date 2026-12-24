//! CPU rendering for Audio Spectrum sources: one or more spectrum layers
//! drawn from the mixer's live FFT bands into a transparent BGRA frame.

use isocast_protocol::{AudioSpectrumOption, AudioSpectrumSource, AudioSpectrumStyle};

use crate::spectrum::{BANDS, Bands};

/// Draw every configured layer of `source` from `bands` onto `pixels`
/// (BGRA, `stride` bytes per row) for a `width`×`height` picture.
pub(crate) fn draw(
    source: &AudioSpectrumSource,
    bands: &Bands,
    width: u32,
    height: u32,
    pixels: &mut [u8],
    stride: usize,
) {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return;
    }
    for y in 0..h {
        let start = y * stride;
        let end = (start + w * 4).min(pixels.len());
        if start < pixels.len() {
            pixels[start..end].fill(0);
        }
    }
    for option in &source.spectra {
        draw_layer(option, bands, w, h, pixels, stride);
    }
}

fn color_rgba(color: &isocast_protocol::Color) -> [f32; 3] {
    let [r, g, b, _] = color.rgba().unwrap_or([1.0, 1.0, 1.0, 1.0]);
    [r, g, b]
}

fn mix(low: [f32; 3], high: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        low[0] + (high[0] - low[0]) * t,
        low[1] + (high[1] - low[1]) * t,
        low[2] + (high[2] - low[2]) * t,
    ]
}

/// Interpolate the 64 live bands across `bars` displayed slots.
fn level_at(bands: &Bands, bars: u32, index: u32) -> f32 {
    let count = bars.max(1) as f32;
    let pos = if bars <= 1 {
        0.0
    } else {
        index as f32 * (BANDS as f32 - 1.0) / (count - 1.0)
    };
    let lo = (pos.floor() as usize).min(BANDS - 1);
    let hi = (lo + 1).min(BANDS - 1);
    let f = pos - lo as f32;
    let a = bands.values[lo];
    let b = bands.values[hi];
    (a + (b - a) * f).clamp(0.0, 1.0)
}

fn blend(pixels: &mut [u8], stride: usize, x: usize, y: usize, rgb: [f32; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let i = y * stride + x * 4;
    if i + 3 >= pixels.len() {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let da = f32::from(pixels[i + 3]) / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    let combine = |src: f32, dst: u8| {
        ((src * a + (f32::from(dst) / 255.0) * da * (1.0 - a)) / out_a).clamp(0.0, 1.0)
    };
    let r = combine(rgb[0], pixels[i + 2]);
    let g = combine(rgb[1], pixels[i + 1]);
    let b = combine(rgb[2], pixels[i]);
    pixels[i] = (b * 255.0).round() as u8;
    pixels[i + 1] = (g * 255.0).round() as u8;
    pixels[i + 2] = (r * 255.0).round() as u8;
    pixels[i + 3] = (out_a * 255.0).round() as u8;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    pixels: &mut [u8],
    stride: usize,
    w: usize,
    h: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    low: [f32; 3],
    high: [f32; 3],
    opacity: f32,
    vertical: bool,
) {
    let x0 = x0.clamp(0.0, w as f32);
    let x1 = x1.clamp(0.0, w as f32);
    let y0 = y0.clamp(0.0, h as f32);
    let y1 = y1.clamp(0.0, h as f32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let span = if vertical { y1 - y0 } else { x1 - x0 };
    if span <= 0.0 {
        return;
    }
    let xs = x0.floor() as usize;
    let xe = x1.ceil() as usize;
    let ys = y0.floor() as usize;
    let ye = y1.ceil() as usize;
    for y in ys..ye.min(h) {
        let cov_y = ((y as f32 + 1.0).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
        if cov_y <= 0.0 {
            continue;
        }
        for x in xs..xe.min(w) {
            let cov_x = ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
            if cov_x <= 0.0 {
                continue;
            }
            let t = if vertical {
                ((y as f32 + 0.5) - y0) / span
            } else {
                ((x as f32 + 0.5) - x0) / span
            };
            blend(
                pixels,
                stride,
                x,
                y,
                mix(low, high, t),
                opacity * cov_x * cov_y,
            );
        }
    }
}

fn draw_layer(
    option: &AudioSpectrumOption,
    bands: &Bands,
    w: usize,
    h: usize,
    pixels: &mut [u8],
    stride: usize,
) {
    let low = color_rgba(&option.color_low);
    let high = color_rgba(&option.color_high);
    let opacity = option.opacity.clamp(0.0, 1.0);
    let bars = option.bars.clamp(1, 128);
    let length = option.bar_length.clamp(0.0, 1.0);
    let width = option.bar_width.clamp(0.0, 1.0);
    match option.style {
        AudioSpectrumStyle::Bars => {
            let slot = w as f32 / bars as f32;
            let bar = (slot * width).max(1.0);
            for i in 0..bars {
                let level = level_at(bands, bars, i);
                if level <= 0.001 {
                    continue;
                }
                let hgt = level * length * h as f32;
                let x = i as f32 * slot + (slot - bar) * 0.5;
                fill_rect(
                    pixels,
                    stride,
                    w,
                    h,
                    x,
                    h as f32 - hgt,
                    x + bar,
                    h as f32,
                    high,
                    low,
                    opacity,
                    true,
                );
            }
        }
        AudioSpectrumStyle::Mirrored => {
            let slot = w as f32 / bars as f32;
            let bar = (slot * width).max(1.0);
            let middle = h as f32 * 0.5;
            for i in 0..bars {
                let level = level_at(bands, bars, i);
                if level <= 0.001 {
                    continue;
                }
                let half = (level * length * h as f32 * 0.5).min(middle);
                let x = i as f32 * slot + (slot - bar) * 0.5;
                fill_rect(
                    pixels,
                    stride,
                    w,
                    h,
                    x,
                    middle - half,
                    x + bar,
                    middle,
                    high,
                    low,
                    opacity,
                    true,
                );
                fill_rect(
                    pixels,
                    stride,
                    w,
                    h,
                    x,
                    middle,
                    x + bar,
                    middle + half,
                    low,
                    high,
                    opacity,
                    true,
                );
            }
        }
        AudioSpectrumStyle::Horizontal => {
            let slot = h as f32 / bars as f32;
            let bar = (slot * width).max(1.0);
            for i in 0..bars {
                let level = level_at(bands, bars, i);
                if level <= 0.001 {
                    continue;
                }
                let len = level * length * w as f32;
                let y = i as f32 * slot + (slot - bar) * 0.5;
                fill_rect(
                    pixels,
                    stride,
                    w,
                    h,
                    0.0,
                    y,
                    len,
                    y + bar,
                    low,
                    high,
                    opacity,
                    false,
                );
            }
        }
        AudioSpectrumStyle::Wave => {
            let middle = h as f32 * 0.5;
            let thickness = ((w as f32 / bars as f32) * width).max(1.0);
            for x in 0..w {
                let t = if w <= 1 {
                    0.0
                } else {
                    x as f32 / (w - 1) as f32
                };
                let pos = t * (bars as f32 - 1.0);
                let lo = pos.floor() as u32;
                let a = level_at(bands, bars, lo);
                let b = level_at(bands, bars, (lo + 1).min(bars - 1));
                let level = a + (b - a) * (pos - lo as f32);
                let half = level * length * h as f32 * 0.5;
                if half <= 0.01 {
                    continue;
                }
                let color = mix(low, high, level);
                fill_rect(
                    pixels,
                    stride,
                    w,
                    h,
                    x as f32,
                    middle - half,
                    x as f32 + 1.0,
                    middle + half,
                    color,
                    color,
                    opacity,
                    true,
                );
                // Soft cap at the wave's outer edge.
                if thickness > 1.0 {
                    fill_rect(
                        pixels,
                        stride,
                        w,
                        h,
                        x as f32,
                        middle - half - thickness * 0.25,
                        x as f32 + 1.0,
                        middle - half + thickness * 0.25,
                        high,
                        high,
                        opacity,
                        true,
                    );
                }
            }
        }
        AudioSpectrumStyle::Circular => {
            let half = (w.min(h) as f32) * 0.5;
            if half <= 0.0 {
                return;
            }
            let cx = w as f32 * 0.5;
            let cy = h as f32 * 0.5;
            let inner = option.inner_radius.clamp(0.05, 0.95);
            let length_max = length * (1.0 - inner);
            let ring = option.glow.clamp(0.0, 1.0);
            let turns0 = option.rotation / 360.0;
            let aa = 1.5 / half;
            for y in 0..h {
                for x in 0..w {
                    let dx = (x as f32 + 0.5 - cx) / half;
                    let dy = (y as f32 + 0.5 - cy) / half;
                    let radius = (dx * dx + dy * dy).sqrt();
                    if radius > inner + length_max + aa * 2.0 {
                        continue;
                    }
                    let turns = (dy.atan2(dx) / std::f32::consts::TAU + turns0 + 0.5).fract();
                    let slot = turns * bars as f32;
                    let index = (slot.floor() as i32).rem_euclid(bars as i32) as u32;
                    let frac = slot.fract() - 0.5;
                    let level = level_at(bands, bars, index);
                    let outer = inner + length_max * level;
                    let radial = smoothstep(inner - aa, inner + aa, radius)
                        * (1.0 - smoothstep(outer - aa, outer + aa, radius));
                    let angular = 1.0 - smoothstep(width * 0.5 - aa, width * 0.5 + aa, frac.abs());
                    let glow = 1.0 - smoothstep(0.0, aa * 1.5, (radius - inner).abs());
                    let alpha = (radial * angular + glow * ring).clamp(0.0, 1.0) * opacity;
                    if alpha <= 0.001 {
                        continue;
                    }
                    let t = ((radius - inner) / length_max.max(1e-4)).clamp(0.0, 1.0);
                    blend(pixels, stride, x, y, mix(low, high, t), alpha);
                }
            }
        }
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return f32::from(x >= edge1);
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use isocast_protocol::{AudioSpectrumOption, AudioSpectrumStyle};

    fn bands(level: f32) -> Bands {
        Bands {
            values: [level; BANDS],
            peak: level,
            rms: level,
        }
    }

    fn source(style: AudioSpectrumStyle) -> AudioSpectrumSource {
        AudioSpectrumSource {
            audio_source: "mic".into(),
            width: Some(64),
            height: Some(48),
            spectra: vec![AudioSpectrumOption {
                style,
                bars: 16,
                bar_width: 0.7,
                bar_length: 0.8,
                inner_radius: 0.4,
                ..Default::default()
            }],
        }
    }

    #[test]
    fn each_style_draws_visible_premultiplied_pixels() {
        for style in [
            AudioSpectrumStyle::Bars,
            AudioSpectrumStyle::Mirrored,
            AudioSpectrumStyle::Horizontal,
            AudioSpectrumStyle::Wave,
            AudioSpectrumStyle::Circular,
        ] {
            let source = source(style);
            let mut pixels = vec![0u8; 64 * 48 * 4];
            draw(&source, &bands(1.0), 64, 48, &mut pixels, 64 * 4);
            assert!(
                pixels.iter().skip(3).step_by(4).any(|&a| a > 0),
                "{style:?} drew nothing"
            );
        }
    }

    #[test]
    fn silent_bands_leave_the_picture_transparent() {
        let source = source(AudioSpectrumStyle::Bars);
        let mut pixels = vec![0u8; 64 * 48 * 4];
        draw(&source, &bands(0.0), 64, 48, &mut pixels, 64 * 4);
        assert!(pixels.iter().all(|&v| v == 0));
    }

    #[test]
    fn several_layers_composite_in_order() {
        let mut source = source(AudioSpectrumStyle::Bars);
        source.spectra.push(AudioSpectrumOption {
            style: AudioSpectrumStyle::Horizontal,
            bars: 8,
            opacity: 0.5,
            color_low: isocast_protocol::Color("#ff0000".into()),
            color_high: isocast_protocol::Color("#ff0000".into()),
            ..Default::default()
        });
        let mut pixels = vec![0u8; 64 * 48 * 4];
        draw(&source, &bands(1.0), 64, 48, &mut pixels, 64 * 4);
        let nonempty = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 0)
            .count();
        assert!(nonempty > 100, "only {nonempty} pixels drawn");
        assert!(pixels.iter().skip(3).step_by(4).any(|&a| a > 0));
    }
}
