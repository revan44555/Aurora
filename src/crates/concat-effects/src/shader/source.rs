// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! WGSL host contract, colour libraries, and fragment shader source strings.

pub(super) const EFFECT_HEAD: &str = r#"// ── the host's half of the contract; see concat-effects/src/shader.rs ──
struct Frame {
    /// The layer's size in pixels. Aligned to 16 so the block is 32 bytes:
    /// OpenGL ES binds uniforms in whole 16s, and wgpu refuses a pipeline
    /// whose uniform is not, so every effect failed on a phone with no
    /// Vulkan. The offsets are unchanged.
    @align(16) size: vec2<f32>,
    /// Seconds into the timeline.
    time: f32,
    /// How much of the effect to keep over the untouched layer.
    intensity: f32,
    /// Seconds since this layer's own clip began - zero at its first
    /// frame, however far into the timeline that is. A one-shot look
    /// times itself to this instead of `time`, so it plays the same
    /// whether the clip starts at zero or at the twenty-minute mark; a
    /// looping one can still read `time` for a phase nothing needs to
    /// reset. A layer clip's effects over the stack count from that
    /// clip's start too. Layers with no clip of their own - a synthesized
    /// ground - carry zero here always, which reads as "just started"
    /// forever; a look that only loops is unaffected.
    clip_time: f32,
    /// How long this layer's own clip runs, in seconds, so a look can time
    /// itself to the clip's end as `clip_time` times it to its start.
    /// Zero where there is no clip of its own (see `clip_time`), and a
    /// look reads zero as "no end known".
    clip_length: f32,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(1) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(1) var<uniform> params: Params;
@group(2) @binding(0) var lut_texture: texture_3d<f32>;
@group(2) @binding(1) var lut_sampler: sampler;
@group(3) @binding(0) var reveal_texture: texture_2d<f32>;
@group(3) @binding(1) var reveal_sampler: sampler;

/// A title's per-word reveal order at `uv`, 0..1 - the word painted there,
/// 0 for the first and 1 for the last, and 0 wherever no word was. A
/// pass over anything but a title reads the identity map here, which is
/// 0 everywhere: `reveal_order(uv) <= progress` is then always true, so a
/// package built on it is a no-op off a title with no special casing.
fn reveal_order(uv: vec2<f32>) -> f32 {
    return textureSampleLevel(reveal_texture, reveal_sampler, uv, 0.0).r;
}
"#;

/// An effect's `sample` under the scene-linear contract.
///
/// Every `sample` here, and a transition's `from_at` and `to_at`, reads
/// at level 0 rather than with `textureSample`'s implicit derivatives.
/// The pictures have one level, so the pixels are the same, but a package
/// is free to sample in a loop that runs as long as a knob says - a blur's
/// taps - and Direct3D's FXC refuses a derivative in such a loop
/// (X3570). Refused, the shader never built on Windows, and the card
/// cache's trial of it lost the device (#548).
pub(super) const EFFECT_SAMPLE_LINEAR: &str = r#"
/// The layer's colour at `uv`, straight alpha, in the working space as it
/// is: linear light on Rec. 709 primaries, extended - negative in a channel
/// outside Rec. 709's gamut, above 1.0 in a highlight - with 1.0 the white
/// of an SDR picture (203 nits).
fn sample(uv: vec2<f32>) -> vec4<f32> {
    return into_space(textureSampleLevel(source, source_sampler, uv, 0.0));
}

/// A colour of the layer as the texture holds it, in the space `sample`
/// hands it over in: here, as it is.
fn into_space(c: vec4<f32>) -> vec4<f32> {
    return c;
}
"#;

/// An effect's `sample` under the scene-linear contract in the display
/// space.
pub(super) const EFFECT_SAMPLE_DISPLAY: &str = r#"
/// The layer's colour at `uv`, straight alpha, in the display encoding
/// (see `to_display`): the picture a look drawn by eye on an SDR display
/// reads, not clipped at white.
fn sample(uv: vec2<f32>) -> vec4<f32> {
    return into_space(textureSampleLevel(source, source_sampler, uv, 0.0));
}

/// A colour of the layer as the texture holds it, in the space `sample`
/// hands it over in: here, the display encoding.
fn into_space(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(to_display(c.rgb), c.a);
}
"#;

/// An effect's `sample` under the scene-linear contract in log.
pub(super) const EFFECT_SAMPLE_LOG: &str = r#"
/// The layer's colour at `uv`, straight alpha, in log (see `to_log`): the
/// space a table made for ACEScct reads, and where every level of light,
/// far past white, has a place between 0 and 1.
fn sample(uv: vec2<f32>) -> vec4<f32> {
    return into_space(textureSampleLevel(source, source_sampler, uv, 0.0));
}

/// A colour of the layer as the texture holds it, in the space `sample`
/// hands it over in: here, log.
fn into_space(c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(to_log(c.rgb), c.a);
}
"#;

/// What every format 2 effect can read besides `sample`, in whichever
/// space it asked for (`into_space`).
pub(super) const EFFECT_SAMPLE_PREMULTIPLIED: &str = r#"
/// The layer at `uv` as `sample` reads it, but with each of the four
/// pixels it lies among premultiplied by its alpha before they are mixed,
/// and handed back premultiplied: what a blur or an average sums, so that
/// a transparent pixel's colour never bleeds into the pixels beside it.
/// Where the four are as opaque as each other - all of an opaque picture -
/// it is the one fetch. Read without derivatives, so the reading may turn
/// on what it reads.
fn sample_premultiplied(uv: vec2<f32>) -> vec4<f32> {
    let c = into_space(textureSampleLevel(source, source_sampler, uv, 0.0));
    if (abs(c.a - round(c.a)) < 1e-4) {
        return vec4<f32>(c.rgb * c.a, c.a);
    }
    let p = uv * frame.size - vec2<f32>(0.5);
    let f = fract(p);
    let first = vec2<i32>(floor(p));
    let last = vec2<i32>(frame.size) - vec2<i32>(1);
    var mixed = vec4<f32>(0.0);
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            let at = clamp(first + vec2<i32>(x, y), vec2<i32>(0), last);
            let t = into_space(textureLoad(source, at, 0));
            let w = select(1.0 - f.x, f.x, x == 1) * select(1.0 - f.y, f.y, y == 1);
            mixed += vec4<f32>(t.rgb * t.a, t.a) * w;
        }
    }
    return mixed;
}
"#;

/// What a transition's shader binds: the outgoing picture and the incoming
/// one at group 0, the frame block - its spare slot the progress - and the
/// parameters at group 1, the table at group 2, and no reveal map.
pub(super) const TRANSITION_HEAD: &str = r#"// ── the host's half of a transition; see concat-effects/src/shader.rs ──
struct Frame {
    /// The layer's size in pixels.
    size: vec2<f32>,
    /// Seconds into the timeline.
    time: f32,
    /// How far through the cut, 0 the outgoing picture, 1 the incoming one.
    progress: f32,
}

@group(0) @binding(0) var from_texture: texture_2d<f32>;
@group(0) @binding(1) var from_sampler: sampler;
@group(0) @binding(2) var to_texture: texture_2d<f32>;
@group(0) @binding(3) var to_sampler: sampler;
@group(1) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(1) var<uniform> params: Params;
@group(2) @binding(0) var lut_texture: texture_3d<f32>;
@group(2) @binding(1) var lut_sampler: sampler;

/// What the shared helpers read: the outgoing picture, so `soften` and its
/// like work on the from-side with no wiring by the author.
fn sample(uv: vec2<f32>) -> vec4<f32> {
    return from_at(uv);
}
"#;

/// A transition's two pictures under the scene-linear contract.
pub(super) const TRANSITION_SAMPLE_LINEAR: &str = r#"
/// The outgoing picture's colour at `uv`, straight alpha, in the working
/// space as it is (see an effect's `sample`).
fn from_at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(from_texture, from_sampler, uv, 0.0);
}

/// The incoming picture's colour at `uv`, likewise.
fn to_at(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(to_texture, to_sampler, uv, 0.0);
}
"#;

/// What every shader is given whatever it is and whichever contract it
/// keeps: they read only the frame's size and the table, which both heads
/// declare. (`hash` is each edition's own: see the libraries.)
pub(super) const BASICS: &str = r#"
/// One pixel, as a fraction of the layer.
fn texel() -> vec2<f32> {
    return vec2<f32>(1.0, 1.0) / frame.size;
}

/// Luminance, by Rec. 709's weights: the primaries the working space is on.
fn luma(rgb: vec3<f32>) -> f32 {
    return dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
}

/// The package's look-up table applied to a colour in `0..1` - the identity
/// when the package ships none, so the call is always safe. Sampled at the
/// texel centres, so the table's ends land on black and white exactly.
fn lut(rgb: vec3<f32>) -> vec3<f32> {
    let n = f32(textureDimensions(lut_texture).x);
    let uvw = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * (n - 1.0) / n + vec3<f32>(0.5 / n);
    return textureSampleLevel(lut_texture, lut_sampler, uvw, 0.0).rgb;
}
"#;

/// The display-space library (format 2, `space = "display"`): the grading
/// helpers the looks are built from, safe past white.
pub(super) const DISPLAY_LIBRARY: &str = r#"
// ── the display-space library (format 2, `space = "display"`) ──
//
// A look drawn by eye on an SDR picture is maths on the display encoding,
// and this is the format 1 grading library for it, with one difference:
// nothing clips. Between black and white every helper computes what its
// format 1 twin did, so a look ported here reads as it did on SDR; past
// white a curve carries a highlight on rather than bending it back, and a
// blend treats it as the brightest thing there.

/// `over` screened onto `base`: both inverted, multiplied, inverted back -
/// light added the way two projectors add it. A level of `base` beyond
/// white stays beyond it by as much.
fn screen(base: vec3<f32>, over: vec3<f32>) -> vec3<f32> {
    let b = min(base, vec3<f32>(1.0));
    return vec3<f32>(1.0) - (vec3<f32>(1.0) - b) * (vec3<f32>(1.0) - over) + (base - b);
}

/// Saturation about luminance: 1 as shot, 0 grey, above 1 richer.
fn saturation(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    return mix(vec3<f32>(luma(rgb)), rgb, amount);
}

/// Vibrance: the muted colours saturated more than the vivid ones, so a
/// face does not go orange before a sky goes blue. 0 as shot.
fn vibrance(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    let mx = max(max(rgb.r, rgb.g), rgb.b);
    let mn = min(min(rgb.r, rgb.g), rgb.b);
    return saturation(rgb, 1.0 + amount * max(1.0 - (mx - mn), 0.0));
}

/// Contrast about middle grey (0.5 here, 0.19 of the light): 1 as shot.
fn contrast(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    return (rgb - vec3<f32>(0.5)) * amount + vec3<f32>(0.5);
}

/// An S-curve: shadows down, highlights up, the midtones held. 0 as shot,
/// 1 the whole curve. The curve spans black to white; beyond them a level
/// is left where it is, so a highlight is not bent back down.
fn s_curve(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(c, c * c * (vec3<f32>(3.0) - 2.0 * c), amount) + (rgb - c);
}

/// A fade: the blacks lifted to `lift` and the rest compressed to fit,
/// which is what an old print and every faded look does.
fn fade(rgb: vec3<f32>, lift: f32) -> vec3<f32> {
    return rgb * (1.0 - lift) + vec3<f32>(lift);
}

/// Lift, gamma, gain: the three-way grade. Lift moves the shadows, gain
/// scales the highlights, gamma bends the midtones; (0, 1, 1) in every
/// channel is as shot.
fn lift_gamma_gain(rgb: vec3<f32>, lift: vec3<f32>, gamma: vec3<f32>, gain: vec3<f32>) -> vec3<f32> {
    let lifted = rgb * (vec3<f32>(1.0) - lift) + lift;
    let gained = max(lifted * gain, vec3<f32>(0.0));
    return pow(gained, vec3<f32>(1.0) / max(gamma, vec3<f32>(0.01)));
}

/// How much of a pixel is shadow, highlight or midtone, by luminance:
/// the weights a tint on one end of the picture and not the other needs.
fn shadows(rgb: vec3<f32>) -> f32 {
    return 1.0 - smoothstep(0.0, 0.6, luma(rgb));
}
fn highlights(rgb: vec3<f32>) -> f32 {
    return smoothstep(0.4, 1.0, luma(rgb));
}
fn midtones(rgb: vec3<f32>) -> f32 {
    return 1.0 - min(abs(luma(rgb) - 0.5) * 2.0, 1.0);
}

/// A split tone: one tint into the shadows and another into the
/// highlights, each a signed offset per channel, so zero is as shot.
fn split_tone(rgb: vec3<f32>, shadow: vec3<f32>, highlight: vec3<f32>, amount: f32) -> vec3<f32> {
    return rgb + (shadow * shadows(rgb) + highlight * highlights(rgb)) * amount;
}

/// A tint over the midtones alone, the same signed offset.
fn tint_midtones(rgb: vec3<f32>, tint: vec3<f32>, amount: f32) -> vec3<f32> {
    return rgb + tint * midtones(rgb) * amount;
}

/// The colour of black-body light at `k` kelvin.
fn kelvin(k: f32) -> vec3<f32> {
    let t = clamp(k, 1000.0, 40000.0) / 100.0;
    var r: f32;
    var g: f32;
    var b: f32;
    if (t <= 66.0) {
        r = 1.0;
        g = clamp((99.4708 * log(t) - 161.1196) / 255.0, 0.0, 1.0);
        if (t <= 19.0) {
            b = 0.0;
        } else {
            b = clamp((138.5177 * log(t - 10.0) - 305.0448) / 255.0, 0.0, 1.0);
        }
    } else {
        r = clamp(329.6987 * pow(t - 60.0, -0.1332) / 255.0, 0.0, 1.0);
        g = clamp(288.1222 * pow(t - 60.0, -0.0755) / 255.0, 0.0, 1.0);
        b = 1.0;
    }
    return vec3<f32>(r, g, b);
}

/// White balance: the picture as if lit at `k` kelvin while the camera
/// was set for daylight. 6500 is as shot.
fn white_balance(rgb: vec3<f32>, k: f32) -> vec3<f32> {
    let tint = kelvin(k) / kelvin(6500.0);
    return rgb * (tint / max(luma(tint), 0.001));
}

/// A vignette: the corners darkened by `amount` from a clear middle.
fn vignette(rgb: vec3<f32>, uv: vec2<f32>, amount: f32) -> vec3<f32> {
    let d = distance(uv, vec2<f32>(0.5)) * 1.4142;
    return rgb * (1.0 - smoothstep(0.35, 1.1, d) * amount);
}

/// Black and white through a coloured filter: the channel weights, made
/// to sum to one. A red filter darkens skies and lightens skin.
fn mono(rgb: vec3<f32>, weights: vec3<f32>) -> vec3<f32> {
    let w = weights / max(weights.r + weights.g + weights.b, 0.001);
    return vec3<f32>(dot(rgb, w));
}

/// A matte: the blacks lifted to `black` and the whites pulled down to
/// `white`, the range between them kept in proportion. The print look
/// every faded, milky and instant-camera grade is built on; (0, 1) is as
/// shot.
fn matte(rgb: vec3<f32>, black: f32, white: f32) -> vec3<f32> {
    return rgb * (white - black) + vec3<f32>(black);
}

/// A film curve: a toe that rolls the shadows into black by `toe` and a
/// shoulder that rolls the highlights into white by `shoulder`, both
/// `0..1`, the midtones left on the line. Unlike a contrast, it never
/// clips: it compresses the ends the way a negative does. The curve spans
/// black to white; a highlight beyond white is carried on above it.
fn film_curve(rgb: vec3<f32>, toe: f32, shoulder: f32) -> vec3<f32> {
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let t = mix(c, c * c, vec3<f32>(toe) * (vec3<f32>(1.0) - c));
    let curved = mix(t, vec3<f32>(1.0) - (vec3<f32>(1.0) - t) * (vec3<f32>(1.0) - t), vec3<f32>(shoulder) * t);
    return curved + (rgb - c);
}

/// Every hue turned by `degrees`, brightness held: a rotation in the
/// YIQ plane, the same for every pixel. YIQ is built on Rec. 601's luma,
/// not `luma`'s Rec. 709: its rows and their inverse only undo each other
/// with the weights they were made with, so a turn of nothing is the
/// colour it was.
fn hue_rotate(rgb: vec3<f32>, degrees: f32) -> vec3<f32> {
    let a = radians(degrees);
    let y = dot(rgb, vec3<f32>(0.299, 0.587, 0.114));
    let i = dot(rgb, vec3<f32>(0.596, -0.274, -0.322));
    let q = dot(rgb, vec3<f32>(0.211, -0.523, 0.312));
    let i2 = i * cos(a) - q * sin(a);
    let q2 = i * sin(a) + q * cos(a);
    return vec3<f32>(
        y + 0.956 * i2 + 0.621 * q2,
        y - 0.272 * i2 - 0.647 * q2,
        y - 1.106 * i2 + 1.703 * q2,
    );
}

/// One band of hues adjusted and the rest untouched: the band `width`
/// degrees around `centre` has its hue turned by `turn` degrees, its
/// saturation scaled by `sat` and its brightness by `lum`, weighted by
/// `hue_mask` so the edges of the band blend. What a grading panel's HSL
/// sliders do, and what keeps a sky change off a face.
fn hsl_band(rgb: vec3<f32>, centre: f32, width: f32, turn: f32, sat: f32, lum: f32) -> vec3<f32> {
    let w = hue_mask(rgb, centre, width);
    var out = hue_rotate(rgb, turn);
    out = saturation(out, sat);
    out = out * lum;
    return mix(rgb, out, w);
}

/// Halation: the brights above `threshold` gathered from `radius` pixels
/// around, tinted, and screened back over the picture by `amount`. The
/// glow around a lamp on film, and the bloom every soft look leans on.
fn halation(uv: vec2<f32>, rgb: vec3<f32>, threshold: f32, radius: f32, tint: vec3<f32>, amount: f32) -> vec3<f32> {
    let t = texel() * radius * 0.5;
    var sum = vec3<f32>(0.0);
    for (var y: i32 = -2; y <= 2; y++) {
        for (var x: i32 = -2; x <= 2; x++) {
            let s = sample_premultiplied(uv + vec2<f32>(f32(x), f32(y)) * t);
            let bright = smoothstep(threshold, 1.0, luma(s.rgb / max(s.a, 1e-6)));
            sum += s.rgb * bright;
        }
    }
    // Light past white glows past white: only the floor is held.
    let glow = max(sum / 25.0 * tint * amount, vec3<f32>(0.0));
    return screen(rgb, glow);
}

// ── targeting and texture: the taps a look takes around a pixel, and the
// bands of colour it singles out.

/// Hue in degrees, 0..360; 0 for a grey.
fn hue_of(rgb: vec3<f32>) -> f32 {
    let mx = max(max(rgb.r, rgb.g), rgb.b);
    let mn = min(min(rgb.r, rgb.g), rgb.b);
    let d = mx - mn;
    if (d < 0.0001) {
        return 0.0;
    }
    var h: f32;
    if (mx == rgb.r) {
        h = (rgb.g - rgb.b) / d;
    } else if (mx == rgb.g) {
        h = 2.0 + (rgb.b - rgb.r) / d;
    } else {
        h = 4.0 + (rgb.r - rgb.g) / d;
    }
    return fract(h / 6.0) * 360.0;
}

/// Chroma, 0..1: how far from grey.
fn chroma_of(rgb: vec3<f32>) -> f32 {
    return max(max(rgb.r, rgb.g), rgb.b) - min(min(rgb.r, rgb.g), rgb.b);
}

/// How much a pixel belongs to the hues within `width` degrees of
/// `centre`, weighted by chroma so a grey belongs to no band.
fn hue_mask(rgb: vec3<f32>, centre: f32, width: f32) -> f32 {
    let d = abs(fract((hue_of(rgb) - centre) / 360.0 + 0.5) * 360.0 - 180.0);
    return (1.0 - smoothstep(width * 0.5, width, d)) * smoothstep(0.0, 0.25, chroma_of(rgb));
}

/// The weight of skin: the orange band, a warm tan to a pale cheek.
fn skin_mask(rgb: vec3<f32>) -> f32 {
    return hue_mask(rgb, 25.0, 40.0);
}

/// The layer averaged over a square of taps `radius` pixels across: a
/// bloom, a soft denoise, the blur an unsharp mask subtracts. The taps are
/// summed premultiplied, so a transparent pixel's colour never bleeds into
/// the picture beside it, and the average is handed back straight.
fn soften(uv: vec2<f32>, radius: f32) -> vec3<f32> {
    let t = texel() * radius * 0.5;
    var sum = vec4<f32>(0.0);
    for (var y: i32 = -2; y <= 2; y++) {
        for (var x: i32 = -2; x <= 2; x++) {
            sum += sample_premultiplied(uv + vec2<f32>(f32(x), f32(y)) * t);
        }
    }
    return sum.rgb / max(sum.a, 1e-6);
}

/// Grain: noise that changes every frame, centred on zero, `amount` as a
/// fraction of the range. Seeded by the pixel and the frame's time, so the
/// monitor and the export show the same grain on the same frame.
fn grain_at(uv: vec2<f32>, amount: f32) -> vec3<f32> {
    let n = hash(floor(uv * frame.size), fract(frame.time * 7.31)) - 0.5;
    return vec3<f32>(n * amount);
}

/// The strength of an edge at `uv`: Sobel on luminance, 0..1.
fn edge_at(uv: vec2<f32>) -> f32 {
    let t = texel();
    let tl = luma(sample(uv + vec2<f32>(-t.x, -t.y)).rgb);
    let tc = luma(sample(uv + vec2<f32>(0.0, -t.y)).rgb);
    let tr = luma(sample(uv + vec2<f32>(t.x, -t.y)).rgb);
    let ml = luma(sample(uv + vec2<f32>(-t.x, 0.0)).rgb);
    let mr = luma(sample(uv + vec2<f32>(t.x, 0.0)).rgb);
    let bl = luma(sample(uv + vec2<f32>(-t.x, t.y)).rgb);
    let bc = luma(sample(uv + vec2<f32>(0.0, t.y)).rgb);
    let br = luma(sample(uv + vec2<f32>(t.x, t.y)).rgb);
    let gx = (tr + 2.0 * mr + br) - (tl + 2.0 * ml + bl);
    let gy = (bl + 2.0 * bc + br) - (tl + 2.0 * tc + tr);
    return clamp(sqrt(gx * gx + gy * gy), 0.0, 1.0);
}
"#;

/// What every format 2 shader is given beside its library: the display
/// encoding - a look's space, and where a linear shader goes to do a sum
/// an eye drew - and a hash every GPU agrees on.
pub(super) const FORMAT2_BASICS: &str = r#"
/// A hash in 0..1 from a point and a seed, for grain and dither: the bits
/// of all three mixed in integer arithmetic, so every GPU - and the
/// software one an export may run on - draws the same number, where the
/// last bits of a sine do not agree. Whole numbers make the steadiest
/// points: a pixel, a slice, a cell.
fn hash(p: vec2<f32>, seed: f32) -> f32 {
    var h = bitcast<u32>(p.x) ^ (bitcast<u32>(p.y) * 0x9e3779b9u) ^ (bitcast<u32>(seed) * 0x85ebca6bu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

/// Light into the display encoding: BT.1886's 2.4 gamma, the curve an SDR
/// picture is written in, so SDR white is 1.0 and middle grey 0.49 - but
/// extended rather than clipped: a highlight climbs past 1.0, and a channel
/// negative outside Rec. 709's gamut stays negative.
fn to_display(rgb: vec3<f32>) -> vec3<f32> {
    return sign(rgb) * pow(abs(rgb), vec3<f32>(1.0 / 2.4));
}

/// The display encoding back into light.
fn from_display(encoded: vec3<f32>) -> vec3<f32> {
    return sign(encoded) * pow(abs(encoded), vec3<f32>(2.4));
}

/// A wheel's puck as the colour it pushes towards: the hue at its angle -
/// red at the top, then clockwise yellow, green, cyan, blue, magenta, as the
/// wheel is drawn - as far from grey as the puck is from the middle, with no
/// brightness of its own, so a push towards it turns a colour and leaves
/// its light. `wheel` is a wheel knob: its puck in x and y.
fn wheel_hue(wheel: vec3<f32>) -> vec3<f32> {
    let reach = min(length(wheel.xy), 1.0);
    if (reach < 1e-5) {
        return vec3<f32>(0.0);
    }
    let turn = fract(atan2(wheel.x, wheel.y) / 6.28318530718 + 1.0);
    let hue = clamp(abs(fract(vec3<f32>(turn) + vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - vec3<f32>(3.0)) - vec3<f32>(1.0), vec3<f32>(0.0), vec3<f32>(1.0));
    let chroma = hue - vec3<f32>(luma(hue));
    return chroma / max(max(abs(chroma.r), abs(chroma.g)), abs(chroma.b)) * reach;
}

/// Lift, gamma and gain from three wheel knobs, on a display level: lift
/// moves black towards its colour and master and leaves white where it is,
/// gamma bends the midtones by its, gain scales every level by its. Between
/// black and white each is the classic three-way grade; past white, lift
/// and gamma carry a level on by as much as it is past, and gain scales it
/// like any other. At rest - pucks in the middle, masters at 0 - the
/// picture as it came.
fn grade_wheels(level: vec3<f32>, lift: vec3<f32>, gamma: vec3<f32>, gain: vec3<f32>) -> vec3<f32> {
    if (all(lift == vec3<f32>(0.0)) && all(gamma == vec3<f32>(0.0)) && all(gain == vec3<f32>(0.0))) {
        return level;
    }
    let black = wheel_hue(lift) * 0.25 + vec3<f32>(lift.z * 0.5);
    let bend = wheel_hue(gamma) * 0.5 + vec3<f32>(gamma.z);
    let scale = wheel_hue(gain) * 0.5 + vec3<f32>(gain.z);
    let below = min(level, vec3<f32>(1.0));
    var graded = below + black * (vec3<f32>(1.0) - below);
    if (any(bend != vec3<f32>(0.0))) {
        graded = sign(graded) * pow(abs(graded), exp2(-bend));
    }
    return (graded + (level - below)) * exp2(scale);
}

/// A curve knob at `level`: the curve through its points between black and
/// white, flat before its first point and after its last, and a level past
/// either end carried on past it by as much.
fn curve_at(curve: array<vec4<f32>, 8>, level: f32) -> f32 {
    var points = curve;
    let inside = clamp(level, 0.0, 1.0);
    let count = clamp(i32(points[0].w), 2, 8);
    var i = 0;
    for (var k = 1; k < 7; k++) {
        if (k < count - 1 && inside >= points[k].x) {
            i = k;
        }
    }
    let a = points[i];
    let b = points[i + 1];
    var y: f32;
    if (inside <= points[0].x) {
        y = points[0].y;
    } else if (inside >= points[count - 1].x) {
        y = points[count - 1].y;
    } else {
        let h = max(b.x - a.x, 1e-6);
        let s = (inside - a.x) / h;
        let s2 = s * s;
        let s3 = s2 * s;
        y = (2.0 * s3 - 3.0 * s2 + 1.0) * a.y + (s3 - 2.0 * s2 + s) * h * a.z
            + (3.0 * s2 - 2.0 * s3) * b.y + (s3 - s2) * h * b.z;
    }
    return y + (level - inside);
}

/// Whether a curve knob is the line from black to white, which leaves
/// every level where it was.
fn curve_is_straight(curve: array<vec4<f32>, 8>) -> bool {
    return curve[0].w < 2.5 && all(curve[0].xy == vec2<f32>(0.0)) && all(curve[1].xy == vec2<f32>(1.0));
}

/// Curves on a display level: the luma curve first - the level's luminance
/// moved along it and its colour scaled with it, so brightness changes and
/// hue and saturation do not - then each channel along its own.
fn grade_curves(level: vec3<f32>, bright: array<vec4<f32>, 8>, red: array<vec4<f32>, 8>, green: array<vec4<f32>, 8>, blue: array<vec4<f32>, 8>) -> vec3<f32> {
    if (curve_is_straight(bright) && curve_is_straight(red) && curve_is_straight(green) && curve_is_straight(blue)) {
        return level;
    }
    let y = luma(level);
    let moved = curve_at(bright, y);
    var c = select(level + vec3<f32>(moved - y), level * (moved / y), abs(y) > 1e-4);
    return vec3<f32>(curve_at(red, c.r), curve_at(green, c.g), curve_at(blue, c.b));
}

/// A colour held to what the working space's half floats store: a knob
/// pushed to its end makes the brightest light there is, never infinity,
/// which every pass after it would carry on as no number at all.
fn held(colour: vec4<f32>) -> vec4<f32> {
    return clamp(colour, vec4<f32>(-65504.0), vec4<f32>(65504.0));
}

/// The package's look-up table over a colour of the space its shader works
/// in - the display encoding, or log - whose table spans 0 to 1: a level
/// past either end is carried on past it by as much, where `lut` holds it
/// at the end, so a highlight past white keeps its place above the table's
/// white. The colour as it was when the package ships no table.
fn look(rgb: vec3<f32>) -> vec3<f32> {
    let inside = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return lut(inside) + (rgb - inside);
}
"#;

/// The format 2 library: helpers that hold for any level of light.
pub(super) const LINEAR_LIBRARY: &str = r#"
// ── the scene-linear library (format 2) ──
//
// A format 2 shader samples the working space as it is, and nothing here
// clips it. A multiply - exposure, a white balance, a gain - belongs in
// light, where it is what a lens or a lamp would do. A judgement of the
// eye - contrast, a curve, a look - belongs in log, where a stop is the
// same distance at every level, so one setting reads the same on an SDR
// timeline and an HDR one.

/// Middle grey: 18 % of SDR white, the level a contrast turns about.
const MID_GREY: f32 = 0.18;

/// Light scaled by `stops`: 1 is twice the light, -1 half, 0 as shot.
fn exposure(rgb: vec3<f32>, stops: f32) -> vec3<f32> {
    return rgb * exp2(stops);
}

/// Light into log, on ACEScct's curve (Academy S-2016-001): above its toe a
/// stop is 1/17.52 of the scale at every level, middle grey sits at 0.414
/// and SDR white at 0.555; below 2^-7 a straight toe carries black, and the
/// negative channel of a colour outside Rec. 709, through without a pole.
fn to_log(rgb: vec3<f32>) -> vec3<f32> {
    let toe = rgb * 10.5402377416545 + vec3<f32>(0.0729055341958355);
    let curve = (log2(max(rgb, vec3<f32>(0.0078125))) + vec3<f32>(9.72)) / 17.52;
    return select(curve, toe, rgb <= vec3<f32>(0.0078125));
}

/// Log back into light: `to_log` undone, held to the largest value the
/// compositor's half floats store.
fn from_log(log: vec3<f32>) -> vec3<f32> {
    let toe = (log - vec3<f32>(0.0729055341958355)) / 10.5402377416545;
    let curve = min(exp2(log * 17.52 - vec3<f32>(9.72)), vec3<f32>(65504.0));
    return select(curve, toe, log <= vec3<f32>(0.155251141552511));
}

/// Contrast about middle grey, in stops: 1 as shot, 0 flat grey, 2 every
/// level twice as many stops from grey. Grey stays where it is, a highlight
/// above white is pushed or pulled like any other level, and however hard
/// the push, a level of light never goes below black: a channel with none
/// is left as it was.
fn contrast(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    let pushed = MID_GREY * pow(max(rgb, vec3<f32>(1e-10)) / MID_GREY, vec3<f32>(amount));
    return select(rgb, min(pushed, vec3<f32>(65504.0)), rgb > vec3<f32>(0.0));
}

/// Saturation about luminance, in light: 1 as shot, 0 grey, above 1
/// richer. A colour pushed past Rec. 709's gamut goes negative in a
/// channel rather than clipping, so turning it back down restores it.
fn saturation(rgb: vec3<f32>, amount: f32) -> vec3<f32> {
    return mix(vec3<f32>(luma(rgb)), rgb, amount);
}

/// CIE XYZ into cone responses, by Bradford's matrix: where a white balance
/// is worked out, as the eye adapts to the light.
const BRADFORD: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.8951, -0.7502, 0.0389),
    vec3<f32>(0.2664, 1.7135, -0.0685),
    vec3<f32>(-0.1614, 0.0367, 1.0296),
);

/// Light on Rec. 709's primaries into Bradford's cone responses, and back.
const CONES: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(0.4227252927, 0.0556997770, 0.0213826437),
    vec3<f32>(0.4913453244, 0.9615340509, 0.0876418678),
    vec3<f32>(0.0273579445, 0.0231838105, 0.9805081326),
);
const FROM_CONES: mat3x3<f32> = mat3x3<f32>(
    vec3<f32>(2.5380445168, -0.1460040576, -0.0422985104),
    vec3<f32>(-1.2932769979, 1.1166483055, -0.0716072203),
    vec3<f32>(-0.0402368843, -0.0223290262, 1.0227526883),
);

/// Where a black body at `kelvin` sits in CIE 1960's (u, v): Kim et al.'s
/// cubic fit to the Planckian locus, 1667 K to 25000 K.
fn planckian(kelvin: f32) -> vec2<f32> {
    let t = clamp(kelvin, 1667.0, 25000.0);
    let k = 1000.0 / t;
    var x: f32;
    if (t <= 4000.0) {
        x = ((-0.2661239 * k - 0.2343589) * k + 0.8776956) * k + 0.179910;
    } else {
        x = ((-3.0258469 * k + 2.1070379) * k + 0.2226347) * k + 0.240390;
    }
    var y: f32;
    if (t <= 2222.0) {
        y = ((-1.1063814 * x - 1.34811020) * x + 2.18555832) * x - 0.20219683;
    } else if (t <= 4000.0) {
        y = ((-0.9549476 * x - 1.37418593) * x + 2.09137015) * x - 0.16748867;
    } else {
        y = ((3.0817580 * x - 5.87338670) * x + 3.75112997) * x - 0.37001483;
    }
    return vec2<f32>(4.0 * x, 6.0 * y) / (-2.0 * x + 12.0 * y + 3.0);
}

/// The white of light at `kelvin`, moved `tint` across the locus towards
/// magenta - 100 is 0.07 in (u, v), minus towards green - as cone
/// responses.
fn white_cones(kelvin: f32, tint: f32) -> vec3<f32> {
    let here = planckian(kelvin);
    let along = normalize(planckian(kelvin * 1.01) - here);
    let across = vec2<f32>(along.y, -along.x);
    let magenta = select(across, -across, across.y > 0.0);
    let uv = here + magenta * (tint * 0.0007);
    let d = 2.0 * uv.x - 8.0 * uv.y + 4.0;
    let x = 3.0 * uv.x / d;
    let y = 2.0 * uv.y / d;
    return BRADFORD * vec3<f32>(x / y, 1.0, (1.0 - x - y) / y);
}

/// White balance: the picture as if lit at `kelvin` - lower warmer, 6500
/// as shot - and `tint` towards magenta, minus towards green, 0 as shot.
/// The eye's own adaptation, a von Kries scaling of Bradford's cone
/// responses from the light at 6500 K to the light asked for, in light,
/// so a highlight is balanced like any other level; a grey keeps its
/// brightness.
fn white_balance(rgb: vec3<f32>, kelvin: f32, tint: f32) -> vec3<f32> {
    let gains = white_cones(kelvin, tint) / white_cones(6500.0, 0.0);
    let adapt = FROM_CONES * mat3x3<f32>(CONES[0] * gains, CONES[1] * gains, CONES[2] * gains);
    return adapt * rgb / luma(adapt * vec3<f32>(1.0));
}
"#;

/// The vertex stage every shader draws with: one triangle over the whole
/// target, the clip trimming it to the square.
pub(super) const VERTEX: &str = r#"
struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VsOut {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    var out: VsOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, 1.0 - (y + 1.0) * 0.5);
    return out;
}
"#;

/// An effect's fragment under the scene-linear contract: the package's
/// colour mixed over the untouched layer by intensity, in light, and held
/// to what the working space's half floats store (see `held`).
pub(super) const EFFECT_FRAGMENT_LINEAR: &str = r#"
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = sample(in.uv);
    let treated = effect(in.uv);
    return held(mix(base, treated, clamp(frame.intensity, 0.0, 1.0)));
}
"#;

/// An effect's fragment in the display space: the package's colour taken
/// back into light, then mixed over the untouched layer by intensity there.
pub(super) const EFFECT_FRAGMENT_DISPLAY: &str = r#"
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = textureSample(source, source_sampler, in.uv);
    let treated = effect(in.uv);
    let light = vec4<f32>(from_display(treated.rgb), treated.a);
    return held(mix(base, light, clamp(frame.intensity, 0.0, 1.0)));
}
"#;

/// An effect's fragment in log: the package's colour taken back into light,
/// then mixed over the untouched layer by intensity there.
pub(super) const EFFECT_FRAGMENT_LOG: &str = r#"
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let base = textureSample(source, source_sampler, in.uv);
    let treated = effect(in.uv);
    let light = vec4<f32>(from_log(treated.rgb), treated.a);
    return held(mix(base, light, clamp(frame.intensity, 0.0, 1.0)));
}
"#;

/// A transition's fragment under the scene-linear contract.
pub(super) const TRANSITION_FRAGMENT_LINEAR: &str = r#"
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return transition(in.uv, frame.progress);
}
"#;

