// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A package's shader: what it declares, checked and laid out at load.
//!
//! A WGSL package writes two things and nothing else: a `Params` struct
//! whose fields are its knobs, and `fn effect(uv: vec2<f32>) -> vec4<f32>`,
//! the colour it wants at a point of the layer. Everything around that -
//! the bindings, the frame's size and time, the vertex stage, the mixing of
//! the result back over the untouched layer by intensity - is the host's,
//! and is stitched on here so every package shares one contract and no
//! package can bind things differently.
//!
//! The contract comes in editions, chosen by the manifest's `format` and
//! its `[wgsl]` space ([`Contract`]). From format 2 a shader samples the
//! compositor's working space as it is - linear light, unclipped, 1.0 the
//! white of an SDR picture - and is given the scene-linear library:
//! exposure in stops, a log space for what the eye judges, contrast and
//! saturation that never clip. A format 2 look that asks for the display
//! space is handed the same picture in the display encoding, still
//! unclipped, with the grading helpers it was drawn with made safe past
//! white, and its result is taken back into light before it is mixed. A
//! picture package written for format 1, before the working space was
//! linear, is refused: the packages that shipped so were ported or retired
//! (step 5 of the HDR plan), and an old link to a retired one opens as its
//! stand-in where it has one (`[[replaces]]`).
//!
//! The stitched module is parsed and validated when the package loads, the
//! same way a chain template is, so a broken shader is a load error and not
//! a black frame. Its `Params` struct is read back through naga for the
//! offset of every field, which is how a clip's settings become the bytes
//! of a uniform buffer without a package having to say anything about
//! layout.
//!
//! From format 2 a package may draw in several passes: each
//! `[[wgsl.pass]]` names a picture, `fn <target>(uv)` draws it, and the
//! passes after it - `effect`, the last, among them - read it through
//! `<target>_at(uv)`. The host binds each picture beside the layer, gives
//! every pass an entry point of its own (`fs_<target>`, then `fs_main`),
//! and refuses at load a pass that reads a picture not yet drawn. The
//! pictures hold what the passes return, untouched: only the last pass's
//! colour is taken back into light and mixed by intensity.

mod source;
use source::*;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use concat_core::{Lut, RevealMap, ShaderPass, Stage, TransitionPass};

use crate::expr::{Expr, Value};
use crate::manifest::{MAX_CURVE_POINTS, MAX_SHRINK, Manifest, Param, ParamType, Pass, Space};

/// Which edition of the contract a package's shader is stitched into, by
/// the format its manifest declares; see the module doc.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Contract {
    /// Format 2 on: the working space as it is, and the scene-linear
    /// library.
    Linear,
    /// Format 2 on, `space = "display"`: the picture in the display
    /// encoding, unclipped, the display-space library, and the result
    /// taken back into light and mixed there.
    Display,
    /// Format 2 on, `space = "log"`: the picture in log (ACEScct), the
    /// scene-linear library, and the result taken back into light and mixed
    /// there - where a table made for ACEScct is read.
    Log,
}

impl Contract {
    /// The edition `manifest` asks for.
    pub fn of(manifest: &Manifest) -> Contract {
        let space = manifest
            .wgsl
            .as_ref()
            .map_or(Space::Linear, |wgsl| wgsl.space);
        match space {
            Space::Linear => Contract::Linear,
            Space::Display => Contract::Display,
            Space::Log => Contract::Log,
        }
    }

    /// Everything the host stitches after a package's body for `entry`:
    /// the head, the sampling, the basics, the library and the draw stages.
    fn host(self, entry: Entry) -> String {
        let (head, sampling, fragment) = match (entry, self) {
            (Entry::Effect, Contract::Linear) => {
                (EFFECT_HEAD, EFFECT_SAMPLE_LINEAR, EFFECT_FRAGMENT_LINEAR)
            }
            (Entry::Effect, Contract::Display) => {
                (EFFECT_HEAD, EFFECT_SAMPLE_DISPLAY, EFFECT_FRAGMENT_DISPLAY)
            }
            (Entry::Effect, Contract::Log) => (EFFECT_HEAD, EFFECT_SAMPLE_LOG, EFFECT_FRAGMENT_LOG),
            // A transition has no [wgsl] table to ask for another space.
            (Entry::Transition, _) => (
                TRANSITION_HEAD,
                TRANSITION_SAMPLE_LINEAR,
                TRANSITION_FRAGMENT_LINEAR,
            ),
        };
        let library: &[&str] = match (entry, self) {
            (Entry::Effect, Contract::Display) => &[FORMAT2_BASICS, DISPLAY_LIBRARY],
            _ => &[FORMAT2_BASICS, LINEAR_LIBRARY],
        };
        let reading: &[&str] = match (entry, self) {
            (Entry::Effect, _) => &[EFFECT_SAMPLE_PREMULTIPLIED],
            (Entry::Transition, _) => &[],
        };
        [
            &[head, sampling][..],
            reading,
            &[BASICS],
            library,
            &[VERTEX, fragment],
        ]
        .concat()
        .concat()
    }
}

/// Where one parameter lands in the uniform buffer.
#[derive(Clone, Debug, PartialEq)]
struct Slot {
    key: String,
    offset: usize,
    kind: ParamType,
}

/// A package's shader, stitched, checked and laid out.
#[derive(Clone, Debug)]
pub struct Shader {
    package: String,
    key: String,
    source: Arc<str>,
    slots: Vec<Slot>,
    span: usize,
    /// The passes before `effect`, for a package drawn in several.
    stages: Vec<StageRule>,
}

impl Shader {
    /// Stitches `body` into the host's contract - the edition the
    /// manifest's format asks for, with its passes - checks it, and reads
    /// the `Params` struct for where each of the manifest's parameters
    /// lands. Every declared parameter must be a field of the struct; a
    /// field the manifest does not declare is allowed and stays zero.
    pub fn compile(manifest: &Manifest, body: &str) -> Result<Shader, String> {
        let (source, slots, span) = stitch(manifest, body, Entry::Effect)?;
        let passes = manifest
            .wgsl
            .as_ref()
            .map_or(&[][..], |wgsl| wgsl.passes.as_slice());
        Ok(Shader {
            package: manifest.effect.id.clone(),
            key: pipeline_key(&manifest.effect.id, manifest.effect.version, &source),
            source,
            slots,
            span,
            stages: StageRule::of(manifest, passes)?,
        })
    }

    /// The stitched module.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The `Params` buffer for these resolved values, laid out to the
    /// struct. Every declared parameter is present in `values` by the time
    /// the catalogue calls this; anything missing reads as zero.
    pub fn params_bytes(&self, values: &BTreeMap<String, f64>, params: &[Param]) -> Vec<u8> {
        lay_params(&self.slots, self.span, values, params)
    }

    /// A pass over a layer with these values: the uniform buffer written
    /// from them, the values themselves for a renderer that reads by name,
    /// and the stages before the last, their pictures sized from them.
    pub fn pass(
        &self,
        values: &BTreeMap<String, f64>,
        params: &[Param],
        intensity: f32,
        lut: Option<Arc<Lut>>,
        reveal_map: Option<Arc<RevealMap>>,
    ) -> ShaderPass {
        ShaderPass {
            package: self.package.clone(),
            key: self.key.clone(),
            source: Arc::clone(&self.source),
            params: self.params_bytes(values, params),
            values: values.clone(),
            intensity,
            lut,
            reveal_map,
            stages: self.stages.iter().map(|rule| rule.stage(values)).collect(),
        }
    }
}

/// What the host binds at one slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    /// A 2D float texture: a layer, a transition's picture, a reveal map.
    Picture,
    /// The 3D float texture of a look-up table.
    Table,
    /// A plain (non-comparison) sampler.
    Sampler,
    /// A uniform block: the frame, the parameters.
    Uniform,
}

impl Bound {
    fn name(self) -> &'static str {
        match self {
            Bound::Picture => "a 2D texture",
            Bound::Table => "a 3D texture",
            Bound::Sampler => "a sampler",
            Bound::Uniform => "a uniform block",
        }
    }
}

/// Where the first pass's picture is bound in group 0, after the layer and
/// its sampler; the next pass's is bound after it, and so on.
const FIRST_PICTURE: u32 = 2;

/// What the host provides at `(group, binding)` for `entry`, and so the
/// only thing a package may declare there: an effect's layer at (0,0)-(0,1),
/// the pictures of its `pictures` passes after it, and its reveal map at
/// group 3; a transition's two pictures at (0,0)-(0,3) and nothing at group
/// 3; the frame block and parameters at group 1 and the look-up table at
/// group 2 for both. A slot outside this, or one declared as something
/// else, is a pipeline the device cannot build.
fn provided(entry: Entry, pictures: usize, group: u32, binding: u32) -> Option<Bound> {
    let passes = FIRST_PICTURE..FIRST_PICTURE + pictures as u32;
    match (entry, group, binding) {
        (_, 0, 0) => Some(Bound::Picture),
        (_, 0, 1) => Some(Bound::Sampler),
        (Entry::Effect, 0, binding) if passes.contains(&binding) => Some(Bound::Picture),
        (Entry::Transition, 0, 2) => Some(Bound::Picture),
        (Entry::Transition, 0, 3) => Some(Bound::Sampler),
        (_, 1, 0) | (_, 1, 1) => Some(Bound::Uniform),
        (_, 2, 0) => Some(Bound::Table),
        (_, 2, 1) => Some(Bound::Sampler),
        (Entry::Effect, 3, 0) => Some(Bound::Picture),
        (Entry::Effect, 3, 1) => Some(Bound::Sampler),
        _ => None,
    }
}

/// What a global variable is declared as, in the host's terms.
fn declared(module: &naga::Module, global: &naga::GlobalVariable) -> Option<Bound> {
    match &module.types[global.ty].inner {
        naga::TypeInner::Image {
            dim,
            arrayed: false,
            class:
                naga::ImageClass::Sampled {
                    kind: naga::ScalarKind::Float,
                    multi: false,
                },
        } => match dim {
            naga::ImageDimension::D2 => Some(Bound::Picture),
            naga::ImageDimension::D3 => Some(Bound::Table),
            _ => None,
        },
        naga::TypeInner::Sampler { comparison: false } => Some(Bound::Sampler),
        _ if global.space == naga::AddressSpace::Uniform => Some(Bound::Uniform),
        _ => None,
    }
}

/// What a package may not do, however well it parses: bind anything the
/// host did not declare, bind a slot as something other than what the
/// host puts there, or loop without an end. A community shader runs on
/// the person's GPU with the host's rights, and a loop with no bound
/// hangs the device for every process on the machine; a binding the host
/// does not know is one it cannot serve. Caught at load, where a broken
/// package is a load error and not a black frame.
fn budget(module: &naga::Module, entry: Entry, pictures: usize) -> Result<(), String> {
    for (_, global) in module.global_variables.iter() {
        let Some(binding) = &global.binding else {
            continue;
        };
        let Some(wanted) = provided(entry, pictures, binding.group, binding.binding) else {
            return Err(format!(
                "the shader binds @group({}) @binding({}), which the host does not provide",
                binding.group, binding.binding
            ));
        };
        if declared(module, global) != Some(wanted) {
            return Err(format!(
                "the shader binds @group({}) @binding({}) as something other than {}, which is what the host provides there",
                binding.group,
                binding.binding,
                wanted.name()
            ));
        }
    }
    for (_, function) in module.functions.iter() {
        bounded(&function.body)?;
    }
    for entry in &module.entry_points {
        bounded(&entry.function.body)?;
    }
    Ok(())
}

/// Every loop in `block` has a way out: a `break` in its body or a
/// `break if` in its continuing block.
fn bounded(block: &naga::Block) -> Result<(), String> {
    for statement in block.iter() {
        match statement {
            naga::Statement::Loop {
                body,
                continuing,
                break_if,
            } => {
                if break_if.is_none() && !breaks(body) {
                    return Err(
                        "the shader has a loop with no break: it would never end".to_owned()
                    );
                }
                bounded(body)?;
                bounded(continuing)?;
            }
            naga::Statement::Block(inner) => bounded(inner)?,
            naga::Statement::If { accept, reject, .. } => {
                bounded(accept)?;
                bounded(reject)?;
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    bounded(&case.body)?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether `block` breaks out of the loop it is the body of, at any
/// depth short of a nested loop, whose breaks are its own.
fn breaks(block: &naga::Block) -> bool {
    block.iter().any(|statement| match statement {
        naga::Statement::Break => true,
        naga::Statement::Block(inner) => breaks(inner),
        naga::Statement::If { accept, reject, .. } => breaks(accept) || breaks(reject),
        naga::Statement::Switch { cases, .. } => cases.iter().any(|case| breaks(&case.body)),
        _ => false,
    })
}

/// What the host stitches for a package's passes: each pass's picture bound
/// in group 0 after the layer, read through `<target>_at` and measured by
/// `<target>_texel`, and the entry point that draws it. Nothing for a
/// package drawn in one pass.
fn passes_host(passes: &[Pass]) -> String {
    use std::fmt::Write as _;
    let mut host = String::new();
    if passes.is_empty() {
        return host;
    }
    host.push_str("\n// ── the passes' pictures; see concat-effects/src/shader.rs ──\n");
    for (index, pass) in passes.iter().enumerate() {
        let target = &pass.target;
        let binding = FIRST_PICTURE + index as u32;
        write!(
            host,
            r#"
@group(0) @binding({binding}) var {target}_picture: texture_2d<f32>;

/// The picture the `{target}` pass drew, at `uv`: what its function
/// returned, straight, bilinearly filtered between its pixels.
fn {target}_at(uv: vec2<f32>) -> vec4<f32> {{
    return textureSampleLevel({target}_picture, source_sampler, uv, 0.0);
}}

/// One pixel of the `{target}` pass's picture, as a fraction of it.
fn {target}_texel() -> vec2<f32> {{
    return vec2<f32>(1.0) / vec2<f32>(textureDimensions({target}_picture));
}}

@fragment
fn fs_{target}(in: VsOut) -> @location(0) vec4<f32> {{
    return {target}(in.uv);
}}
"#
        )
        .expect("a String takes every write");
    }
    host
}

/// Every pass reads only pictures drawn before it, and every picture is
/// read by a pass after it. A pass reading its own picture, or one not
/// drawn yet, would read a blank the host binds in its place; a picture no
/// pass reads is work for nothing. What a pass reads is every picture its
/// function, or anything that calls, touches.
fn read_in_order(module: &naga::Module, passes: &[Pass]) -> Result<(), String> {
    if passes.is_empty() {
        return Ok(());
    }
    let pictures: HashMap<naga::Handle<naga::GlobalVariable>, usize> = module
        .global_variables
        .iter()
        .filter_map(|(handle, global)| {
            let binding = global.binding.as_ref()?;
            let index = binding.binding.checked_sub(FIRST_PICTURE)? as usize;
            (binding.group == 0 && index < passes.len()).then_some((handle, index))
        })
        .collect();
    let mut unread: BTreeSet<usize> = (0..passes.len()).collect();
    let drawers = passes
        .iter()
        .map(|pass| pass.target.as_str())
        .chain([Entry::Effect.name()]);
    for (index, name) in drawers.enumerate() {
        let Some((function, _)) = module
            .functions
            .iter()
            .find(|(_, function)| function.name.as_deref() == Some(name))
        else {
            return Err(format!(
                "the shader declares no `fn {name}(uv: vec2<f32>) -> vec4<f32>`"
            ));
        };
        let read = pictures_read(module, function, &pictures);
        if let Some(&later) = read.range(index..).next() {
            return Err(if later == index {
                format!("the pass drawing `{name}` reads its own picture")
            } else {
                format!(
                    "the pass drawing `{name}` reads `{}`, which is drawn after it",
                    passes[later].target
                )
            });
        }
        unread.retain(|picture| !read.contains(picture));
    }
    match unread.first() {
        Some(&picture) => Err(format!(
            "the pass `{}` draws a picture no pass after it reads",
            passes[picture].target
        )),
        None => Ok(()),
    }
}

/// The pass pictures `function` reads: every one whose texture it, or any
/// function it calls, names.
fn pictures_read(
    module: &naga::Module,
    function: naga::Handle<naga::Function>,
    pictures: &HashMap<naga::Handle<naga::GlobalVariable>, usize>,
) -> BTreeSet<usize> {
    let mut read = BTreeSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut waiting = vec![function];
    while let Some(handle) = waiting.pop() {
        if !seen.insert(handle) {
            continue;
        }
        let function = &module.functions[handle];
        for (_, expression) in function.expressions.iter() {
            if let naga::Expression::GlobalVariable(global) = expression
                && let Some(&picture) = pictures.get(global)
            {
                read.insert(picture);
            }
        }
        calls(&function.body, &mut waiting);
    }
    read
}

/// Every function `block` calls, at any depth, pushed onto `into`.
fn calls(block: &naga::Block, into: &mut Vec<naga::Handle<naga::Function>>) {
    for statement in block.iter() {
        match statement {
            naga::Statement::Call { function, .. } => into.push(*function),
            naga::Statement::Block(inner) => calls(inner, into),
            naga::Statement::If { accept, reject, .. } => {
                calls(accept, into);
                calls(reject, into);
            }
            naga::Statement::Switch { cases, .. } => {
                for case in cases {
                    calls(&case.body, into);
                }
            }
            naga::Statement::Loop {
                body, continuing, ..
            } => {
                calls(body, into);
                calls(continuing, into);
            }
            _ => {}
        }
    }
}

/// A pass before `effect`, as the shader keeps it: the entry point that
/// draws it, and the expressions over the knobs its shrink is worked out
/// from, across and down.
#[derive(Clone, Debug)]
struct StageRule {
    entry: String,
    shrink: [Expr; 2],
}

impl StageRule {
    /// The rules for `passes`, their shrinks parsed and read only for the
    /// knobs `manifest` declares, and worked out at every knob's default,
    /// minimum and maximum, so an expression that fails is a load error
    /// and never a silently full-sized picture.
    fn of(manifest: &Manifest, passes: &[Pass]) -> Result<Vec<StageRule>, String> {
        let knobs: Vec<&str> = manifest
            .params
            .iter()
            .filter(|param| param.kind != ParamType::Point)
            .map(|param| param.key.as_str())
            .collect();
        let rules = passes
            .iter()
            .map(|pass| {
                let parse = |text: &str| {
                    let expr = Expr::parse(text).map_err(|error| {
                        format!("pass `{}`: shrink `{text}`: {error}", pass.target)
                    })?;
                    let mut names = Vec::new();
                    expr.names(&mut names);
                    match names.iter().find(|name| !knobs.contains(&name.as_str())) {
                        Some(name) => Err(format!(
                            "pass `{}`: shrink `{text}` reads `{name}`, which is not a knob",
                            pass.target
                        )),
                        None => Ok(expr),
                    }
                };
                let [across, down] = match &pass.shrink {
                    Some([across, down]) => [across.as_str(), down.as_str()],
                    None => ["1", "1"],
                };
                Ok(StageRule {
                    entry: format!("fs_{}", pass.target),
                    shrink: [parse(across)?, parse(down)?],
                })
            })
            .collect::<Result<Vec<StageRule>, String>>()?;
        for (at, pick) in [
            (
                "default",
                (|param: &Param| param.default) as fn(&Param) -> f64,
            ),
            ("minimum", |param: &Param| param.min),
            ("maximum", |param: &Param| param.max),
        ] {
            let values: BTreeMap<String, f64> = manifest
                .params
                .iter()
                .map(|param| (param.key.clone(), pick(param)))
                .collect();
            for (rule, pass) in rules.iter().zip(passes) {
                for expr in &rule.shrink {
                    shrink_of(expr, &values).map_err(|error| {
                        format!(
                            "pass `{}`: shrink at every knob's {at}: {error}",
                            pass.target
                        )
                    })?;
                }
            }
        }
        Ok(rules)
    }

    /// The stage for these resolved knob values.
    fn stage(&self, values: &BTreeMap<String, f64>) -> Stage {
        Stage {
            entry: self.entry.clone(),
            shrink: self
                .shrink
                .each_ref()
                .map(|expr| shrink_of(expr, values).unwrap_or(1)),
        }
    }
}

/// A shrink worked out from the knobs, rounded down to a power of two from
/// 1 to [`MAX_SHRINK`]: a few sizes a layer's pictures can be, so a knob
/// that rides does not ask the pool for a new size every frame. Below 2, or
/// not a number at all, is the layer's own size.
fn shrink_of(expr: &Expr, values: &BTreeMap<String, f64>) -> Result<u32, String> {
    let env: BTreeMap<String, Value> = values
        .iter()
        .map(|(key, value)| (key.clone(), Value::Float(*value)))
        .collect();
    let shrink = match expr.eval(&env).map_err(|error| error.to_string())? {
        Value::Int(whole) => whole as f64,
        Value::Float(real) => real,
        Value::Text(_) => return Err("text where a number was needed".to_owned()),
    };
    if shrink.is_nan() || shrink < 2.0 {
        return Ok(1);
    }
    Ok(1 << shrink.min(f64::from(MAX_SHRINK)).log2().floor() as u32)
}

/// What a compiled pipeline is cached under: the package's id and version,
/// and a fingerprint of the stitched source, so a shader edited in place
/// without a version bump still gets a pipeline of its own rather than
/// the stale one a running compositor holds.
fn pipeline_key(id: &str, version: u32, source: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    format!("{id}@{version}#{:016x}", hasher.finish())
}

fn is_f32(scalar: &naga::Scalar) -> bool {
    scalar.kind == naga::ScalarKind::Float && scalar.width == 4
}

/// Which entry a stitched module declares: the two shaders share everything
/// but their entry function's name and signature.
#[derive(Clone, Copy)]
enum Entry {
    Effect,
    Transition,
}

impl Entry {
    /// The function name the body must declare.
    fn name(self) -> &'static str {
        match self {
            Entry::Effect => "effect",
            Entry::Transition => "transition",
        }
    }

    /// The signature named in the "no such function" error.
    fn signature(self) -> &'static str {
        match self {
            Entry::Effect => "fn effect(uv: vec2<f32>) -> vec4<f32>",
            Entry::Transition => "fn transition(uv: vec2<f32>, progress: f32) -> vec4<f32>",
        }
    }
}

/// Aligns `struct Params`' first field to 16, which makes the struct a
/// whole number of 16 bytes without moving a field: OpenGL ES binds
/// uniforms in whole 16s, and wgpu refused a one-knob effect's 4-byte
/// `Params` there, so every effect and transition failed on a phone with
/// no Vulkan. The buffer behind it is already padded to 16 (`stitch`'s
/// span). A field the package aligned itself is left as it is.
fn align_params(source: &mut String) {
    let Some(open) = source.match_indices("struct").find_map(|(at, _)| {
        // A declaration starts its line; a comment that names it does not.
        let line = &source[source[..at].rfind('\n').map_or(0, |n| n + 1)..at];
        if !line.trim().is_empty() {
            return None;
        }
        let rest = &source[at + "struct".len()..];
        let name = rest.trim_start();
        let after = name.strip_prefix("Params")?;
        if !after.starts_with(|c: char| c.is_whitespace() || c == '{') {
            return None;
        }
        Some(source.len() - after.len() + after.find('{')?)
    }) else {
        return;
    };
    let first = &source[open + 1..];
    let field = &first[..first.find(':').unwrap_or(first.len())];
    if !field.contains("@align") {
        source.insert_str(open + 1, " @align(16)");
    }
}

/// Stitches a package `body` into the host's contract for `entry`, in the
/// edition its manifest's format asks for, parses and validates the result
/// with naga, and reads its `Params` struct for where each declared
/// parameter lands. Shared by [`Shader`] and [`TransitionShader`], which
/// differ only in the host's half and the entry function. Returns the
/// finished module, the parameter slots in declaration order, and the
/// padded uniform span.
fn stitch(
    manifest: &Manifest,
    body: &str,
    entry: Entry,
) -> Result<(Arc<str>, Vec<Slot>, usize), String> {
    let passes: &[Pass] = match (entry, &manifest.wgsl) {
        (Entry::Effect, Some(wgsl)) => &wgsl.passes,
        _ => &[],
    };
    let declares_params = body
        .split("struct")
        .skip(1)
        .any(|rest| rest.trim_start().starts_with("Params"));
    if !body.contains(&format!("fn {}", entry.name())) {
        return Err(format!("the shader declares no `{}`", entry.signature()));
    }
    if let Some(pass) = passes
        .iter()
        .find(|pass| !body.contains(&format!("fn {}", pass.target)))
    {
        return Err(format!(
            "the shader declares no `fn {}(uv: vec2<f32>) -> vec4<f32>` to draw the pass `{}`",
            pass.target, pass.target
        ));
    }
    if !manifest.scene_linear() {
        return Err(
            "the package is written for format 1, whose pictures this Concat no longer draws: \
             a picture package needs `format = 2` (see the package guide)"
                .to_owned(),
        );
    }
    let host = Contract::of(manifest).host(entry) + &passes_host(passes);
    let mut source = String::with_capacity(host.len() + body.len() + 64);
    if !declares_params {
        // A package with no knobs still has to bind something.
        source.push_str("struct Params { _unused: f32 }\n");
    }
    source.push_str(body);
    source.push('\n');
    source.push_str(&host);
    align_params(&mut source);

    let module =
        naga::front::wgsl::parse_str(&source).map_err(|error| error.emit_to_string(&source))?;
    // The baseline capabilities and nothing more: a shader that needs an
    // extension is refused here, by name, rather than by whichever device
    // it first meets.
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    validator
        .validate(&module)
        .map_err(|error| error.emit_to_string(&source))?;
    if !module
        .functions
        .iter()
        .any(|(_, function)| function.name.as_deref() == Some(entry.name()))
    {
        return Err(format!("the shader declares no `{}`", entry.signature()));
    }
    budget(&module, entry, passes.len())?;
    read_in_order(&module, passes)?;

    let (members, span) = module
        .types
        .iter()
        .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
            (Some(name), naga::TypeInner::Struct { members, span }) if name == "Params" => {
                Some((members.clone(), *span as usize))
            }
            _ => None,
        })
        .ok_or_else(|| "the shader declares no `struct Params`".to_owned())?;

    let mut slots = Vec::new();
    for param in &manifest.params {
        let member = members
            .iter()
            .find(|member| member.name.as_deref() == Some(param.key.as_str()))
            .ok_or_else(|| format!("`Params` has no field `{}`", param.key))?;
        let inner = &module.types[member.ty].inner;
        // What the field holds: f32s a vector wide, or for a curve that
        // many vec4s.
        let (wanted, name) = match param.kind {
            ParamType::Point => (Width::Vector(2), "a vec2<f32>"),
            ParamType::Wheel => (Width::Vector(3), "a vec3<f32>"),
            ParamType::Color => (Width::Vector(4), "a vec4<f32>"),
            ParamType::Curve => (
                Width::Points(MAX_CURVE_POINTS as u32),
                "an array<vec4<f32>, 8>",
            ),
            _ => (Width::Vector(1), "an f32"),
        };
        let width = match inner {
            naga::TypeInner::Scalar(scalar) if is_f32(scalar) => Width::Vector(1),
            naga::TypeInner::Vector { size, scalar } if is_f32(scalar) => {
                Width::Vector(*size as u32)
            }
            naga::TypeInner::Array {
                base,
                size: naga::ArraySize::Constant(count),
                stride: 16,
            } if matches!(
                module.types[*base].inner,
                naga::TypeInner::Vector { size: naga::VectorSize::Quad, scalar } if is_f32(&scalar)
            ) =>
            {
                Width::Points(count.get())
            }
            _ => Width::Vector(0),
        };
        if width != wanted {
            return Err(format!("`Params.{}` must be {name}", param.key));
        }
        slots.push(Slot {
            key: param.key.clone(),
            offset: member.offset as usize,
            kind: param.kind,
        });
    }

    let span = span.max(ShaderPass::MIN_PARAMS).div_ceil(16) * 16;
    Ok((Arc::from(source), slots, span))
}

/// The `Params` uniform for `values`, laid out to `slots` over a buffer of
/// `span` bytes. Shared by both shaders, which store parameters identically.
fn lay_params(
    slots: &[Slot],
    span: usize,
    values: &BTreeMap<String, f64>,
    params: &[Param],
) -> Vec<u8> {
    let mut bytes = vec![0u8; span];
    let mut put = |offset: usize, value: f64| {
        let at = offset..offset + 4;
        if at.end <= bytes.len() {
            bytes[at].copy_from_slice(&(value as f32).to_le_bytes());
        }
    };
    let default_of = |key: &str| {
        params
            .iter()
            .find(|param| param.key == key)
            .map_or(0.0, |param| param.default)
    };
    for slot in slots {
        match slot.kind {
            ParamType::Wheel => {
                let sub = |axis: &str| values.get(&format!("{}.{axis}", slot.key)).copied();
                put(slot.offset, sub("x").unwrap_or(0.0));
                put(slot.offset + 4, sub("y").unwrap_or(0.0));
                put(
                    slot.offset + 8,
                    sub("m").unwrap_or_else(|| default_of(&slot.key)),
                );
            }
            ParamType::Curve => {
                let points = curve_points(values, &slot.key);
                let slopes = monotone_slopes(&points);
                for (index, (&(x, y), slope)) in points.iter().zip(slopes).enumerate() {
                    let at = slot.offset + index * 16;
                    put(at, x);
                    put(at + 4, y);
                    put(at + 8, slope);
                    put(at + 12, points.len() as f64);
                }
            }
            ParamType::Point => {
                put(
                    slot.offset,
                    values
                        .get(&format!("{}.x", slot.key))
                        .copied()
                        .unwrap_or(0.5),
                );
                put(
                    slot.offset + 4,
                    values
                        .get(&format!("{}.y", slot.key))
                        .copied()
                        .unwrap_or(0.5),
                );
            }
            ParamType::Color => {
                // Packed RGBA in one number, as the document stores it.
                let packed = values.get(&slot.key).copied().unwrap_or(0.0).max(0.0) as u32;
                for (index, shift) in [24u32, 16, 8, 0].into_iter().enumerate() {
                    put(
                        slot.offset + index * 4,
                        f64::from((packed >> shift) & 0xff) / 255.0,
                    );
                }
            }
            _ => {
                let fallback = params
                    .iter()
                    .find(|param| param.key == slot.key)
                    .map(|param| param.default)
                    .unwrap_or(0.0);
                put(
                    slot.offset,
                    values.get(&slot.key).copied().unwrap_or(fallback),
                );
            }
        }
    }
    bytes
}

/// How many f32s a `Params` field holds: a scalar or vector's width, or a
/// curve's points.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Width {
    Vector(u32),
    Points(u32),
}

/// A curve's points as the document stores them under `key`, in the unit
/// square and in order along it, at most [`MAX_CURVE_POINTS`]; a curve with
/// fewer than two is the straight line from black to white. Two points at
/// one place along the curve are one, the later.
pub fn curve_points(values: &BTreeMap<String, f64>, key: &str) -> Vec<(f64, f64)> {
    let mut points: Vec<(f64, f64)> = (0..MAX_CURVE_POINTS)
        .filter_map(|n| {
            let x = values.get(&format!("{key}.{n}.x"))?;
            let y = values.get(&format!("{key}.{n}.y"))?;
            (x.is_finite() && y.is_finite()).then(|| (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)))
        })
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    points.dedup_by(|later, earlier| {
        let same = (later.0 - earlier.0).abs() < 1e-6;
        if same {
            *earlier = *later;
        }
        same
    });
    if points.len() < 2 {
        return vec![(0.0, 0.0), (1.0, 1.0)];
    }
    points
}

/// The slope a curve leaves each of its points at: Fritsch and Carlson's
/// (1980), so a curve through points that climb climbs everywhere between
/// them, and one that turns never overshoots its points.
pub fn monotone_slopes(points: &[(f64, f64)]) -> Vec<f64> {
    let n = points.len();
    if n < 2 {
        return vec![1.0; n];
    }
    let secants: Vec<f64> = points
        .windows(2)
        .map(|pair| (pair[1].1 - pair[0].1) / (pair[1].0 - pair[0].0).max(1e-9))
        .collect();
    let mut slopes = vec![0.0; n];
    slopes[0] = secants[0];
    slopes[n - 1] = secants[n - 2];
    for k in 1..n - 1 {
        slopes[k] = if secants[k - 1] * secants[k] > 0.0 {
            (secants[k - 1] + secants[k]) / 2.0
        } else {
            0.0
        };
    }
    for k in 0..n - 1 {
        if secants[k] == 0.0 {
            slopes[k] = 0.0;
            slopes[k + 1] = 0.0;
            continue;
        }
        let a = slopes[k] / secants[k];
        let b = slopes[k + 1] / secants[k];
        let length = (a * a + b * b).sqrt();
        if length > 3.0 {
            slopes[k] = 3.0 / length * a * secants[k];
            slopes[k + 1] = 3.0 / length * b * secants[k];
        }
    }
    slopes
}

/// A curve through `points` (in order, as [`curve_points`] gives them) at
/// `level`, with the slopes [`monotone_slopes`] gives: what the shader's
/// `curve_at` works out on the GPU, for a window that draws the curve.
pub fn curve_value(points: &[(f64, f64)], slopes: &[f64], level: f64) -> f64 {
    let inside = level.clamp(0.0, 1.0);
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return level;
    };
    let y = if inside <= first.0 {
        first.1
    } else if inside >= last.0 {
        last.1
    } else {
        let i = points
            .windows(2)
            .position(|pair| inside < pair[1].0)
            .unwrap_or(points.len() - 2);
        let ((ax, ay), (bx, by)) = (points[i], points[i + 1]);
        let h = (bx - ax).max(1e-6);
        let s = (inside - ax) / h;
        let (s2, s3) = (s * s, s * s * s);
        (2.0 * s3 - 3.0 * s2 + 1.0) * ay
            + (s3 - 2.0 * s2 + s) * h * slopes[i]
            + (3.0 * s2 - 2.0 * s3) * by
            + (s3 - s2) * h * slopes[i + 1]
    };
    y + (level - inside)
}

/// A transition package's shader, stitched, checked and laid out.
#[derive(Clone, Debug)]
pub struct TransitionShader {
    key: String,
    source: Arc<str>,
    slots: Vec<Slot>,
    span: usize,
}

impl TransitionShader {
    /// Stitches `body` into the transition contract - two bound pictures and a
    /// progress, in the edition the manifest's format asks for - checks it,
    /// and reads the `Params` struct for its parameters' layout. Every
    /// declared parameter must be a field of the struct.
    pub fn compile(manifest: &Manifest, body: &str) -> Result<TransitionShader, String> {
        let (source, slots, span) = stitch(manifest, body, Entry::Transition)?;
        Ok(TransitionShader {
            key: pipeline_key(&manifest.effect.id, manifest.effect.version, &source),
            source,
            slots,
            span,
        })
    }

    /// The stitched module.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The `Params` buffer for these resolved values, laid out to the struct.
    pub fn params_bytes(&self, values: &BTreeMap<String, f64>, params: &[Param]) -> Vec<u8> {
        lay_params(&self.slots, self.span, values, params)
    }

    /// A combine of two layers at `progress` with these values.
    pub fn pass(
        &self,
        values: &BTreeMap<String, f64>,
        params: &[Param],
        progress: f32,
        lut: Option<Arc<Lut>>,
    ) -> TransitionPass {
        TransitionPass {
            key: self.key.clone(),
            source: Arc::clone(&self.source),
            params: self.params_bytes(values, params),
            progress,
            lut,
            xfade: None,
        }
    }
}

#[cfg(test)]
mod tests;
